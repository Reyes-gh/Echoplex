//! Las etiquetas ya leídas (`metadata.json`), para no abrir miles de archivos en cada arranque.
//!
//! En C# estaba entero en memoria, y repetía lo que ya tienen las canciones. Aquí se recorre al cargar la biblioteca, apuntando
//! en cada canción lo suyo, y solo se guarda en memoria lo leído desde entonces; al guardar, se mezcla con lo que hay en el disco.

use crate::json::{a_bytes, escribir, lector};
use crate::texto::clave;
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::io::{self, Write};
use std::sync::Mutex;

/// Versión de la lectura de etiquetas (3: con el BPM). Las guardadas con una anterior se usan ya, pero se vuelven a leer en
/// segundo plano para completar lo que no guardaban.
pub const VERSION: i32 = 3;

fn es_cero<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// Lo que dicen las etiquetas de un archivo, con los nombres que lleva en `metadata.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    #[serde(rename = "T")]
    pub titulo: Option<String>,
    #[serde(rename = "A")]
    pub artista: Option<String>,
    #[serde(rename = "B")]
    pub album: Option<String>,
    #[serde(rename = "N")]
    pub pista: u32,
    #[serde(rename = "Ms")]
    pub ms: i64,
    #[serde(rename = "AA")]
    pub artista_album: Option<String>,
    #[serde(rename = "D")]
    pub disco: u32,
    #[serde(rename = "Y")]
    pub ano: u32,
    #[serde(rename = "G")]
    pub genero: Option<String>,
    #[serde(rename = "RT", skip_serializing_if = "Option::is_none")]
    pub ganancia: Option<f64>,
    #[serde(rename = "RA", skip_serializing_if = "Option::is_none")]
    pub ganancia_album: Option<f64>,
    #[serde(rename = "PT", skip_serializing_if = "Option::is_none")]
    pub pico: Option<f64>,
    #[serde(rename = "PA", skip_serializing_if = "Option::is_none")]
    pub pico_album: Option<f64>,
    #[serde(rename = "Bpm", skip_serializing_if = "es_cero")]
    pub bpm: u32,
    #[serde(rename = "V")]
    pub version: i32,
    /// Dañada o de un formato desconocido: vacía a propósito, y no hay que volver a leerla.
    #[serde(rename = "Unreadable", skip_serializing_if = "es_cero")]
    pub ilegible: bool,
    /// Tamaño y fecha del archivo cuando se leyó: si cambian, ya no vale.
    #[serde(rename = "Len")]
    pub tam: i64,
    #[serde(rename = "Ticks")]
    pub modificada: i64,
}

impl Meta {
    /// No dice nada, ni siquiera la duración (que se sabe de cualquier archivo que se haya podido leer).
    pub fn vacia(&self) -> bool {
        self.titulo.is_none() && self.artista.is_none() && self.album.is_none() && self.ms == 0
    }

    pub fn leida_del_todo(&self) -> bool {
        self.version >= VERSION && (!self.vacia() || self.ilegible)
    }
}

/// Ruta exacta y etiquetas; por la ruta sin mirar mayúsculas.
type Nuevas = HashMap<String, (String, Meta)>;

/// `metadata.json` y lo que falta por guardar en él. Se puede usar desde varios hilos.
pub struct CacheEtiquetas {
    archivo: String,
    nuevas: Mutex<Nuevas>,
    guardando: Mutex<()>,
}

/// Lo que hay dentro de un cerrojo, aunque otro hilo se cayera con él cogido: son solo etiquetas.
fn abrir<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl CacheEtiquetas {
    pub fn nueva(archivo: &str) -> Self {
        Self { archivo: archivo.to_string(), nuevas: Default::default(), guardando: Default::default() }
    }

    /// Apunta lo recién leído de una canción.
    pub fn poner(&self, ruta: &str, tam: u64, modificada: i64, mut m: Meta) {
        m.tam = tam as i64;
        m.modificada = modificada;
        abrir(&self.nuevas).insert(clave(ruta), (ruta.to_string(), m));
    }

    pub fn por_guardar(&self) -> usize {
        abrir(&self.nuevas).len()
    }

    /// Pasa por todas las etiquetas guardadas. `quiere` dice, con la ruta, si interesan (para no leer las demás).
    /// Un archivo dañado da lo que se entienda hasta el error.
    pub fn recorrer<K>(&self, mut quiere: impl FnMut(&str) -> Option<K>, mut toma: impl FnMut(K, &Meta)) {
        if let Ok(f) = lector(&self.archivo) {
            let mut d = serde_json::Deserializer::from_reader(f);
            let _ = d.deserialize_map(PorEntradas(|ruta: &str, valor: Valor<'_>| match quiere(ruta) {
                Some(k) => {
                    if let Some(m) = valor.leer() {
                        toma(k, &m);
                    }
                }
                None => valor.saltar(),
            }));
        }
        // lo leído en esta sesión, encima de lo del disco
        for (ruta, m) in abrir(&self.nuevas).values() {
            if let Some(k) = quiere(ruta) {
                toma(k, m);
            }
        }
    }

    /// Guarda lo nuevo, si lo hay. Lo que ya había en el archivo se copia tal cual, también lo que no conozca esta versión.
    pub fn guardar(&self) -> io::Result<()> {
        // de uno en uno: el guardado al cerrar espera al periódico si está en marcha
        let _uno = abrir(&self.guardando);
        let nuevas = std::mem::take(&mut *abrir(&self.nuevas));
        if nuevas.is_empty() {
            return Ok(());
        }
        let r = escribir(&self.archivo, false, |w| self.mezclar(&nuevas, w));
        if r.is_err() {
            // otra vez será: vuelven a estar por guardar, menos las que se hayan releído mientras
            let mut m = abrir(&self.nuevas);
            for (k, v) in nuevas {
                m.entry(k).or_insert(v);
            }
        }
        r
    }

    fn mezclar(&self, nuevas: &Nuevas, w: &mut dyn Write) -> io::Result<()> {
        let mut puestas = std::collections::HashSet::new();
        let mut fallo = Ok(());
        let mut primera = true;
        w.write_all(b"{")?;
        let mut una = |ruta: &str, valor: &[u8]| -> io::Result<()> {
            if !std::mem::take(&mut primera) {
                w.write_all(b",")?;
            }
            serde_json::to_writer(&mut *w, ruta)?;
            w.write_all(b":")?;
            w.write_all(valor)
        };
        let viejo = match lector(&self.archivo) {
            Ok(f) => Some(f),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            // cogido por otro programa: escribir ahora perdería lo que hay dentro
            Err(e) => return Err(e),
        };
        if let Some(f) = viejo {
            let mut d = serde_json::Deserializer::from_reader(f);
            let _ = d.deserialize_map(PorEntradas(|ruta: &str, valor: Valor<'_>| {
                if fallo.is_err() {
                    return valor.saltar();
                }
                let k = clave(ruta);
                match nuevas.get(&k) {
                    Some((exacta, m)) => {
                        valor.saltar();
                        if puestas.insert(k) {
                            fallo = a_bytes(m, false).map_err(Into::into).and_then(|b| una(exacta, &b));
                        }
                    }
                    None => {
                        if let Some(c) = valor.crudo() {
                            fallo = una(ruta, c.get().as_bytes());
                        }
                    }
                }
            }));
        }
        fallo?;
        for (k, (ruta, m)) in nuevas {
            if !puestas.contains(k) {
                una(ruta, &a_bytes(m, false)?)?;
            }
        }
        w.write_all(b"}")
    }
}

// ---------- recorrer un objeto JSON enorme sin tenerlo en memoria ----------

trait Lee {
    fn leer(&mut self) -> Option<Meta>;
    fn saltar(&mut self);
    fn crudo(&mut self) -> Option<Box<RawValue>>;
}

struct DelMapa<'m, A: 'm> {
    mapa: &'m mut A,
    error: &'m mut Option<String>,
}

impl<'de, A: MapAccess<'de>> DelMapa<'_, A> {
    fn valor<T: Deserialize<'de>>(&mut self) -> Option<T> {
        self.mapa.next_value().map_err(|e| *self.error = Some(e.to_string())).ok()
    }
}

impl<'de, A: MapAccess<'de>> Lee for DelMapa<'_, A> {
    fn leer(&mut self) -> Option<Meta> {
        self.valor()
    }
    fn saltar(&mut self) {
        self.valor::<IgnoredAny>();
    }
    fn crudo(&mut self) -> Option<Box<RawValue>> {
        self.valor()
    }
}

/// El valor de una entrada: hay que leerlo o saltarlo.
struct Valor<'v>(&'v mut dyn Lee);

impl Valor<'_> {
    fn leer(self) -> Option<Meta> {
        self.0.leer()
    }
    fn saltar(self) {
        self.0.saltar()
    }
    fn crudo(self) -> Option<Box<RawValue>> {
        self.0.crudo()
    }
}

struct PorEntradas<F>(F);

impl<'de, F: FnMut(&str, Valor<'_>)> Visitor<'de> for PorEntradas<F> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("un objeto")
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut mapa: A) -> Result<(), A::Error> {
        // la misma cadena para todas las rutas
        let mut ruta = String::new();
        while mapa.next_key_seed(EnEsta(&mut ruta))?.is_some() {
            let mut error = None;
            (self.0)(&ruta, Valor(&mut DelMapa { mapa: &mut mapa, error: &mut error }));
            if let Some(e) = error {
                return Err(serde::de::Error::custom(e));
            }
        }
        Ok(())
    }
}

struct EnEsta<'s>(&'s mut String);

impl<'de> DeserializeSeed<'de> for EnEsta<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_str(self)
    }
}

impl Visitor<'_> for EnEsta<'_> {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("un texto")
    }
    fn visit_str<E>(self, v: &str) -> Result<(), E> {
        self.0.clear();
        self.0.push_str(v);
        Ok(())
    }
}
