//! Favoritas, playlists, historial y estadísticas de escucha (userdata.json). Cada ruta se guarda una sola vez aunque salga en
//! todas partes: con años de uso es lo que más ocuparía.

use crate::fechas::{Fecha, SEGUNDO};
use crate::json::{Leido, Otros, a_bytes, apartar, escribir, leer, o_nada};
use crate::listas::Reglas;
use crate::rutas::{del_disco, unir};
use crate::texto::{IdTexto, Textos, clave};
use serde::{Deserialize, Serialize, Serializer};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io;
use std::sync::{Arc, Mutex, PoisonError, atomic::{AtomicBool, Ordering::Relaxed}};

const MAX_HISTORIAL: usize = 3000;
/// Copias diarias que se guardan en backups\ (una por día, la del primer guardado).
const COPIAS: usize = 14;

// ---------- como están en el archivo ----------

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Archivo {
    #[serde(deserialize_with = "o_nada")]
    favorites: Vec<String>,
    #[serde(deserialize_with = "o_nada")]
    playlists: Vec<PlaylistArchivo>,
    #[serde(deserialize_with = "o_nada")]
    history: Vec<EntradaArchivo>,
    #[serde(deserialize_with = "o_nada")]
    stats: EnOrden<Escucha>,
    #[serde(deserialize_with = "o_nada")]
    daily: EnOrden<f64>,
    #[serde(flatten, with = "crate::json::otros")]
    otros: Otros,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct PlaylistArchivo {
    #[serde(deserialize_with = "o_nada")]
    id: String,
    #[serde(deserialize_with = "o_nada")]
    name: String,
    #[serde(deserialize_with = "o_nada")]
    songs: Vec<String>,
    created: Fecha,
    smart: Option<Reglas>,
    #[serde(flatten, with = "crate::json::otros")]
    otros: Otros,
}

impl Default for PlaylistArchivo {
    fn default() -> Self {
        Self { id: String::new(), name: String::new(), songs: Vec::new(), created: Fecha::ahora(), smart: None, otros: None }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct EntradaArchivo {
    #[serde(deserialize_with = "o_nada")]
    p: String,
    at: Fecha,
    #[serde(flatten, with = "crate::json::otros")]
    otros: Otros,
}

/// Cuánto se ha escuchado una canción.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Escucha {
    #[serde(rename = "Count")]
    pub veces: i32,
    #[serde(rename = "Seconds")]
    pub segundos: f64,
    #[serde(rename = "Last")]
    pub ultima: Fecha,
    #[serde(flatten, with = "crate::json::otros")]
    pub otros: Otros,
}

/// Un objeto JSON en el orden en que viene.
struct EnOrden<T>(Vec<(String, T)>);

impl<T> Default for EnOrden<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for EnOrden<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for V<T> {
            type Value = EnOrden<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("un objeto")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut m: A) -> Result<Self::Value, A::Error> {
                let mut v = Vec::with_capacity(m.size_hint().unwrap_or(0));
                while let Some(e) = m.next_entry()? {
                    v.push(e);
                }
                Ok(EnOrden(v))
            }
        }
        d.deserialize_map(V(std::marker::PhantomData))
    }
}

struct Mapa<F>(F);
impl<K: Serialize, V: Serialize, I: Iterator<Item = (K, V)>, F: Fn() -> I> Serialize for Mapa<F> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map((self.0)())
    }
}
struct Varios<F>(F);
impl<T: Serialize, I: Iterator<Item = T>, F: Fn() -> I> Serialize for Varios<F> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq((self.0)())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaylistSale<'a, C: Serialize> {
    id: &'a str,
    name: &'a str,
    songs: C,
    created: Fecha,
    #[serde(skip_serializing_if = "Option::is_none")]
    smart: &'a Option<Reglas>,
    #[serde(flatten, with = "crate::json::otros")]
    otros: Otros,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct EntradaSale<'a> {
    p: &'a str,
    at: Fecha,
    #[serde(flatten, with = "crate::json::otros")]
    otros: Otros,
}

// ---------- como están en memoria ----------

#[derive(Clone, Debug)]
pub struct Playlist {
    pub id: String,
    pub nombre: String,
    pub creada: Fecha,
    /// Reglas si es inteligente (sus canciones se rehacen solas).
    pub reglas: Option<Reglas>,
    canciones: Vec<IdTexto>,
    otros: Otros,
}

impl Playlist {
    pub fn len(&self) -> usize {
        self.canciones.len()
    }

    pub fn is_empty(&self) -> bool {
        self.canciones.is_empty()
    }

    /// «1 canción», «25 canciones».
    pub fn cuantas(&self) -> String {
        if self.len() == 1 { "1 canción".into() } else { format!("{} canciones", self.len()) }
    }

    /// Cómo se llama en los contextos.
    pub fn contexto(&self) -> String {
        format!("playlist:{}", self.id)
    }
}

/// Rutas guardadas una vez, y a cuál equivale cada una sin mirar mayúsculas.
#[derive(Default)]
struct Rutas {
    textos: Textos,
    igual: Vec<u32>,
    /// Resumen de la ruta en mayúsculas → la primera que se vio así. Dos distintas con el mismo resumen: la segunda va por
    /// `choques`.
    por_resumen: HashMap<u64, u32>,
    choques: HashMap<String, u32>,
}

impl Rutas {
    fn poner(&mut self, ruta: &str) -> IdTexto {
        let id = self.textos.poner(ruta);
        while self.igual.len() < self.textos.len() {
            let i = self.igual.len() as u32;
            let suya = self.buscar(self.textos.ver(i));
            self.igual.push(suya.unwrap_or(i));
            if suya.is_none() {
                let r = resumen(self.textos.ver(i));
                if self.por_resumen.contains_key(&r) {
                    self.choques.insert(clave(self.textos.ver(i)), i);
                } else {
                    self.por_resumen.insert(r, i);
                }
            }
        }
        id
    }

    /// Su equivalente, si se conoce.
    fn buscar(&self, ruta: &str) -> Option<u32> {
        let id = *self.por_resumen.get(&resumen(ruta))?;
        if crate::texto::iguales(self.textos.ver(id), ruta) { Some(id) } else { self.choques.get(&clave(ruta)).copied() }
    }

    fn de(&self, id: IdTexto) -> u32 {
        self.igual.get(id as usize).copied().unwrap_or(id)
    }
}

fn resumen(ruta: &str) -> u64 {
    let c;
    let ruta = if ruta.is_ascii() { ruta } else { c = clave(ruta); &c };
    ruta.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b.to_ascii_uppercase() as u64).wrapping_mul(0x100_0000_01b3))
}

pub struct DatosUsuario {
    rutas: Rutas,
    favoritas: Vec<IdTexto>,
    es_favorita: HashSet<u32>,
    playlists: Vec<Playlist>,
    historial: VecDeque<(IdTexto, Fecha, Otros)>,
    escuchas: Vec<(IdTexto, Escucha)>,
    de_ruta: HashMap<u32, u32>,
    dias: Vec<(String, f64)>,
    otros: Otros,
    sucio: bool,
    /// No se pudo leer porque otro programa lo tenía cogido: esta vez va vacío, y no se guarda.
    pub ilegible: bool,
    fotos: u64,
    escritor: Arc<Escritor>,
}

struct Escritor {
    dir: String,
    ruta: String,
    /// Número de la última guardada y día de la última copia.
    ya: Mutex<(u64, String)>,
    fallo: AtomicBool,
}

/// Los datos en un momento dado, listos para escribirse en otro hilo. Van numerados: si dos guardados llegan cambiados de orden,
/// el viejo no pisa al nuevo.
pub struct Foto {
    numero: u64,
    bytes: Vec<u8>,
    escritor: Arc<Escritor>,
}

fn copias(dir: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(del_disco(dir))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("userdata-") && n.ends_with(".json"))
        .collect();
    v.sort_unstable_by(|a, b| b.cmp(a));
    v
}

impl Foto {
    /// Copia de seguridad del día, si toca, y el archivo entero de una vez (espera a que esté en el disco).
    pub fn escribir(self) -> io::Result<()> {
        let e = &self.escritor;
        // de uno en uno: el de cierre espera al que esté en marcha
        let mut ya = e.ya.lock().unwrap_or_else(PoisonError::into_inner);
        if self.numero < ya.0 {
            return Ok(());
        }
        e.copia_del_dia(&mut ya.1);
        let r = escribir(&e.ruta, true, |w| w.write_all(&self.bytes));
        match &r {
            Ok(()) => ya.0 = self.numero,
            Err(_) => e.fallo.store(true, Relaxed), // se reintenta en el siguiente guardado
        }
        r
    }
}

impl Escritor {
    /// Antes del primer guardado de cada día, copia lo que había: si algo se pierde, se puede volver al día anterior.
    fn copia_del_dia(&self, ultimo: &mut String) {
        let hoy = Fecha::ahora().clave_dia();
        if *ultimo == hoy {
            return;
        }
        let hacer = || -> io::Result<()> {
            if !del_disco(&self.ruta).exists() {
                return Ok(());
            }
            let dir = unir(&self.dir, "backups");
            std::fs::create_dir_all(del_disco(&dir))?;
            let copia = del_disco(&unir(&dir, &format!("userdata-{hoy}.json")));
            if !copia.exists() {
                std::fs::copy(del_disco(&self.ruta), copia)?;
            }
            copias(&dir).iter().skip(COPIAS).try_for_each(|v| std::fs::remove_file(del_disco(&unir(&dir, v))))
        };
        if hacer().is_ok() {
            *ultimo = hoy;
        }
    }
}

/// Identificador nuevo, como los de `Guid.ToString("N")`.
fn id_nuevo() -> String {
    let mitad = |n: u64| {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(crate::fechas::ahora_utc() as u64 ^ n);
        h.finish()
    };
    let n = (mitad(1) as u128) << 64 | mitad(2) as u128;
    format!("{:032x}", n & !(0xf000 << 64) & !(0xc000 << 48) | 0x4000 << 64 | 0x8000 << 48)
}

impl DatosUsuario {
    /// Lee userdata.json de esa carpeta. Si está dañado, lo aparta y vuelve a la copia diaria más reciente que se lea bien.
    pub fn cargar(dir: &str) -> Self {
        let ruta = unir(dir, "userdata.json");
        let mut ilegible = false;
        let a = match leer::<Archivo>(&ruta) {
            Leido::Bien(a) => a,
            Leido::Danado => {
                apartar(&ruta);
                let d = unir(dir, "backups");
                copias(&d).iter().find_map(|c| leer::<Archivo>(&unir(&d, c)).bien()).unwrap_or_default()
            }
            Leido::Falta => Archivo::default(),
            Leido::Cogido => {
                ilegible = true;
                Archivo::default()
            }
        };
        let mut r = Rutas::default();
        let mut varias = |v: Vec<String>| {
            let mut ids: Vec<u32> = v.iter().map(|s| r.poner(s)).collect();
            ids.shrink_to_fit();
            ids
        };
        let favoritas = varias(a.favorites);
        let playlists = a
            .playlists
            .into_iter()
            .map(|p| Playlist {
                id: if p.id.is_empty() { id_nuevo() } else { p.id },
                nombre: p.name,
                creada: p.created,
                reglas: p.smart,
                canciones: varias(p.songs),
                otros: p.otros,
            })
            .collect();
        let historial = a.history.into_iter().map(|h| (r.poner(&h.p), h.at, h.otros)).collect();
        let mut escuchas: Vec<(u32, Escucha)> = Vec::with_capacity(a.stats.0.len());
        let mut de_ruta = HashMap::with_capacity(a.stats.0.len());
        for (k, e) in a.stats.0 {
            let id = r.poner(&k);
            match de_ruta.entry(r.de(id)) {
                std::collections::hash_map::Entry::Vacant(h) => {
                    h.insert(escuchas.len() as u32);
                    escuchas.push((id, e));
                }
                // dos veces la misma: manda la última, como al leer cualquier JSON
                std::collections::hash_map::Entry::Occupied(h) => escuchas[*h.get() as usize].1 = e,
            }
        }
        r.textos.ajustar();
        r.igual.shrink_to_fit();
        Self {
            es_favorita: favoritas.iter().map(|f| r.de(*f)).collect(),
            favoritas,
            playlists,
            historial,
            escuchas,
            de_ruta,
            dias: a.daily.0,
            otros: a.otros,
            sucio: false,
            ilegible,
            fotos: 0,
            escritor: Arc::new(Escritor { dir: dir.to_owned(), ruta, ya: Mutex::default(), fallo: AtomicBool::new(false) }),
            rutas: r,
        }
    }

    /// Hay cambios sin guardar.
    pub fn sucio(&self) -> bool {
        self.sucio || self.escritor.fallo.load(Relaxed)
    }

    /// Los datos de ahora, para escribirlos en otro hilo con [`Foto::escribir`]. `None` si no hay nada que guardar.
    /// Favoritas y playlists conviene guardarlas en cuanto cambian: son lo que más duele perder.
    pub fn foto(&mut self, aunque_no_cambie: bool) -> Option<Foto> {
        if self.ilegible || !self.sucio() && !aunque_no_cambie {
            return None;
        }
        let bytes = a_bytes(self, false).ok()?;
        self.sucio = false;
        self.escritor.fallo.store(false, Relaxed);
        self.fotos += 1;
        Some(Foto { numero: self.fotos, bytes, escritor: self.escritor.clone() })
    }

    /// Memoria aproximada, en bytes.
    pub fn bytes(&self) -> usize {
        self.rutas.textos.bytes()
            + self.rutas.igual.capacity() * 4
            + self.rutas.por_resumen.capacity() * 17
            + self.escuchas.capacity() * size_of::<(u32, Escucha)>()
            + self.de_ruta.capacity() * 9
            + self.historial.capacity() * size_of::<(IdTexto, Fecha, Otros)>()
            + (self.favoritas.capacity() + self.playlists.iter().map(|p| p.canciones.capacity()).sum::<usize>()) * 4
    }

    // ---------- favoritas ----------

    /// La última que se marcó, la primera.
    pub fn favoritas(&self) -> impl ExactSizeIterator<Item = &str> {
        self.favoritas.iter().map(|f| self.rutas.textos.ver(*f))
    }

    pub fn es_favorita(&self, ruta: &str) -> bool {
        self.rutas.buscar(ruta).is_some_and(|r| self.es_favorita.contains(&r))
    }

    /// Da si cambió algo. La marca de la canción la pone quien llama.
    pub fn poner_favorita(&mut self, ruta: &str, si: bool) -> bool {
        if si == self.es_favorita(ruta) {
            return false;
        }
        let id = self.rutas.poner(ruta);
        let r = self.rutas.de(id);
        if si {
            self.es_favorita.insert(r);
            self.favoritas.insert(0, id);
        } else {
            self.es_favorita.remove(&r);
            self.favoritas.retain(|f| self.rutas.de(*f) != r);
        }
        self.sucio = true;
        true
    }

    // ---------- playlists ----------

    pub fn playlists(&self) -> &[Playlist] {
        &self.playlists
    }

    pub fn playlist(&self, id: &str) -> Option<&Playlist> {
        self.playlists.iter().find(|p| p.id == id)
    }

    fn una(&mut self, id: &str) -> Option<&mut Playlist> {
        self.playlists.iter_mut().find(|p| p.id == id)
    }

    pub fn canciones_de(&self, p: &Playlist) -> impl ExactSizeIterator<Item = &str> {
        p.canciones.iter().map(|c| self.rutas.textos.ver(*c))
    }

    /// Da su identificador. Con `reglas`, inteligente: sus canciones se ponen con [`Self::poner_canciones`].
    pub fn crear_playlist<'a>(&mut self, nombre: &str, canciones: impl IntoIterator<Item = &'a str>, reglas: Option<Reglas>) -> String {
        let canciones = canciones.into_iter().map(|c| self.rutas.poner(c)).collect();
        let id = id_nuevo();
        self.playlists.push(Playlist { id: id.clone(), nombre: nombre.to_owned(), creada: Fecha::ahora(), reglas, canciones, otros: None });
        self.sucio = true;
        id
    }

    pub fn poner_reglas(&mut self, id: &str, reglas: Reglas) {
        if let Some(p) = self.una(id) {
            p.reglas = Some(reglas);
            self.sucio = true;
        }
    }

    /// Las canciones que dan ahora sus reglas (solo se guarda si cambió algo). Da si cambió.
    pub fn poner_canciones<'a>(&mut self, id: &str, rutas: impl IntoIterator<Item = &'a str>) -> bool {
        let Some(i) = self.playlists.iter().position(|p| p.id == id) else { return false };
        let nuevas: Vec<u32> = rutas.into_iter().map(|c| self.rutas.poner(c)).collect();
        let de = |v: &[u32]| v.iter().map(|c| self.rutas.de(*c)).collect::<Vec<_>>();
        if de(&nuevas) == de(&self.playlists[i].canciones) {
            return false;
        }
        self.playlists[i].canciones = nuevas;
        self.sucio = true;
        true
    }

    pub fn renombrar_playlist(&mut self, id: &str, nombre: &str) {
        if let Some(p) = self.una(id) {
            p.nombre = nombre.to_owned();
            self.sucio = true;
        }
    }

    pub fn borrar_playlist(&mut self, id: &str) {
        self.playlists.retain(|p| p.id != id);
        self.sucio = true;
    }

    /// Las que no estén ya; da cuántas entraron. En las inteligentes, ninguna: se rellenan solas.
    pub fn anadir_a_playlist<'a>(&mut self, id: &str, rutas: impl IntoIterator<Item = &'a str>) -> usize {
        let Some(i) = self.playlists.iter().position(|p| p.id == id && p.reglas.is_none()) else { return 0 };
        let mut dentro: HashSet<u32> = self.playlists[i].canciones.iter().map(|c| self.rutas.de(*c)).collect();
        let antes = self.playlists[i].canciones.len();
        for r in rutas {
            let c = self.rutas.poner(r);
            if dentro.insert(self.rutas.de(c)) {
                self.playlists[i].canciones.push(c);
            }
        }
        self.sucio = true;
        self.playlists[i].canciones.len() - antes
    }

    pub fn quitar_de_playlist<'a>(&mut self, id: &str, rutas: impl IntoIterator<Item = &'a str>) {
        let fuera: HashSet<u32> = rutas.into_iter().filter_map(|r| self.rutas.buscar(r)).collect();
        let r = &self.rutas;
        if let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) {
            p.canciones.retain(|c| !fuera.contains(&r.de(*c)));
            self.sucio = true;
        }
    }

    /// Sube (-1) o baja (+1) una canción.
    pub fn mover_en_playlist(&mut self, id: &str, ruta: &str, cuanto: isize) {
        let Some(suya) = self.rutas.buscar(ruta) else { return };
        let r = &self.rutas;
        let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) else { return };
        let Some(i) = p.canciones.iter().position(|c| r.de(*c) == suya) else { return };
        if let Some(j) = i.checked_add_signed(cuanto).filter(|j| *j < p.canciones.len()) {
            p.canciones.swap(i, j);
            self.sucio = true;
        }
    }

    // ---------- escucha ----------

    fn escucha_de(&mut self, ruta: &str) -> &mut Escucha {
        let id = self.rutas.poner(ruta);
        let i = *self.de_ruta.entry(self.rutas.de(id)).or_insert(self.escuchas.len() as u32) as usize;
        if i == self.escuchas.len() {
            self.escuchas.push((id, Escucha::default()));
        }
        &mut self.escuchas[i].1
    }

    /// Han sonado `segundos` más de esta canción.
    pub fn apuntar_segundos(&mut self, ruta: &str, segundos: f64) {
        if segundos <= 0.0 {
            return;
        }
        self.escucha_de(ruta).segundos += segundos;
        let hoy = Fecha::ahora().clave_dia();
        match self.dias.iter_mut().rev().find(|d| d.0 == hoy) {
            Some(d) => d.1 += segundos,
            None => self.dias.push((hoy, segundos)),
        }
        self.sucio = true;
    }

    /// Cuenta como una reproducción.
    pub fn apuntar_reproduccion(&mut self, ruta: &str) {
        let ahora = Fecha::ahora();
        let e = self.escucha_de(ruta);
        e.veces += 1;
        e.ultima = ahora;
        let id = self.rutas.poner(ruta);
        self.historial.push_front((id, ahora, None));
        self.historial.truncate(MAX_HISTORIAL);
        self.sucio = true;
    }

    pub fn escucha(&self, ruta: &str) -> Option<&Escucha> {
        let i = self.de_ruta.get(&self.rutas.buscar(ruta)?)?;
        self.escuchas.get(*i as usize).map(|e| &e.1)
    }

    pub fn escuchas(&self) -> impl ExactSizeIterator<Item = (&str, &Escucha)> {
        self.escuchas.iter().map(|(r, e)| (self.rutas.textos.ver(*r), e))
    }

    /// Lo último, primero.
    pub fn historial(&self) -> impl ExactSizeIterator<Item = (&str, Fecha)> {
        self.historial.iter().map(|(r, f, _)| (self.rutas.textos.ver(*r), *f))
    }

    /// Segundos escuchados cada día (aaaa-mm-dd).
    pub fn dias(&self) -> &[(String, f64)] {
        &self.dias
    }

    /// Lo escuchado de cada canción de la biblioteca (0 y [`Fecha::NUNCA`] si nada), para ordenar sin buscar cada ruta.
    pub fn por_cancion(&self, b: &crate::Biblioteca) -> HashMap<u32, &Escucha> {
        self.escuchas().filter_map(|(r, e)| Some((b.buscar(r)?, e))).collect()
    }

    /// Los segundos escuchados de los últimos `n` días, con hoy.
    pub fn segundos_de(&self, n: i64) -> f64 {
        let desde = Fecha::ahora().dia().ticks() - (n - 1) * 86_400 * SEGUNDO;
        self.dias.iter().filter(|(d, _)| Fecha::de_iso(d).is_some_and(|f| f.ticks() >= desde)).map(|x| x.1).sum()
    }
}

impl Serialize for DatosUsuario {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let ver = |i: &IdTexto| self.rutas.textos.ver(*i);
        let mut m = s.serialize_map(None)?;
        m.serialize_entry("Favorites", &Varios(|| self.favoritas()))?;
        m.serialize_entry("Playlists", &Varios(|| {
            self.playlists.iter().map(|p| PlaylistSale {
                id: &p.id, name: &p.nombre, songs: Varios(|| self.canciones_de(p)), created: p.creada, smart: &p.reglas, otros: p.otros.clone(),
            })
        }))?;
        m.serialize_entry("History", &Varios(|| self.historial.iter().map(|(r, f, o)| EntradaSale { p: ver(r), at: *f, otros: o.clone() })))?;
        m.serialize_entry("Stats", &Mapa(|| self.escuchas()))?;
        m.serialize_entry("Daily", &Mapa(|| self.dias.iter().map(|(d, s)| (d, s))))?;
        for (k, v) in self.otros.iter().flat_map(|o| o.iter()) {
            m.serialize_entry(k, v)?;
        }
        m.end()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn ida_y_vuelta() {
        let d = std::env::temp_dir().join(format!("datos-usuario-{}", std::process::id()));
        let dir = d.to_string_lossy().into_owned();
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).ok();
        let original = r#"{"Favorites":["C:\\m\\Ñu.mp3"],"Playlists":[{"Id":"x","Name":"Mía","Songs":["C:\\m\\a.mp3"],"Created":"2024-01-02T03:04:05.1234567+01:00","Nuevo":[1]}],"History":[{"P":"C:\\m\\a.mp3","At":"2024-05-06T07:08:09"}],"Stats":{"C:\\m\\a.mp3":{"Count":2,"Seconds":30.5,"Last":"2024-05-06T07:08:09","X":true}},"Daily":{"2024-05-06":12},"Futuro":{"a":null}}"#;
        std::fs::write(d.join("userdata.json"), original).ok();
        let mut u = DatosUsuario::cargar(&dir);
        let v = |t: &[u8]| serde_json::from_slice::<serde_json::Value>(t).unwrap_or_default();
        assert_eq!(v(&a_bytes(&u, false).unwrap_or_default()), v(original.as_bytes()));
        assert!(u.es_favorita("c:\\M\\ñU.MP3") && !u.sucio() && u.foto(false).is_none());
        assert_eq!(u.escucha("C:\\M\\A.mp3").map(|e| e.veces), Some(2));
        u.apuntar_reproduccion("C:\\M\\A.mp3");
        assert_eq!((u.escuchas().len(), u.historial().len()), (1, 2));
        assert_eq!(u.anadir_a_playlist("x", ["c:\\m\\A.mp3", "C:\\m\\b.mp3"]), 1);
        assert!(u.poner_favorita("c:\\m\\ñu.mp3", false) && u.favoritas().len() == 0);
        let vieja = u.foto(true);
        let nueva = u.foto(true);
        assert!(nueva.is_some_and(|f| f.escribir().is_ok()) && vieja.is_some_and(|f| f.escribir().is_ok()));
        assert_eq!(copias(&unir(&dir, "backups")).len(), 1);
        assert_eq!(DatosUsuario::cargar(&dir).playlists()[0].len(), 2);
        // dañado: vuelve la copia
        std::fs::write(d.join("userdata.json"), "{\"Favorites\":[").ok();
        assert_eq!(DatosUsuario::cargar(&dir).favoritas().len(), 1);
        assert!(d.join("userdata.json.danado").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
