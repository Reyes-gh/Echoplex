//! Leer y escribir los JSON del usuario sin confundir «no se pudo leer» con «no hay nada»: un antivirus con el archivo cogido un
//! instante, o un archivo a medias tras un apagón, no pueden acabar en un guardado vacío encima.

use crate::rutas::del_disco;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::ser::{CompactFormatter, Formatter, PrettyFormatter};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, ErrorKind, Read, Write};
use std::time::Duration;

/// Los campos que no conoce esta versión: se guardan tal cual vienen. En una caja aparte, porque casi nunca hay.
pub type Otros = Option<Box<serde_json::Map<String, serde_json::Value>>>;

#[derive(Debug)]
pub enum Leido<T> {
    Bien(T),
    Falta,
    /// No es JSON, o no es lo que se esperaba.
    Danado,
    /// Otro programa lo tiene cogido (tras 3 segundos esperando).
    Cogido,
}

impl<T> Leido<T> {
    /// Lo leído, si además `f` lo entiende; si no, está dañado.
    pub fn y_luego<U>(self, f: impl FnOnce(T) -> Option<U>) -> Leido<U> {
        match self {
            Self::Bien(v) => f(v).map_or(Leido::Danado, Leido::Bien),
            Self::Falta => Leido::Falta,
            Self::Danado => Leido::Danado,
            Self::Cogido => Leido::Cogido,
        }
    }

    pub fn bien(self) -> Option<T> {
        if let Self::Bien(v) = self { Some(v) } else { None }
    }
}

/// Lee un archivo pequeño entero, esperando un poco si está cogido.
pub fn leer<T: DeserializeOwned>(ruta: &str) -> Leido<T> {
    let camino = del_disco(ruta);
    for intento in 0.. {
        let mut b = Vec::new();
        match File::open(&camino).and_then(|mut f| f.read_to_end(&mut b)) {
            Ok(_) => {
                let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b);
                return serde_json::from_slice(b).map_or(Leido::Danado, Leido::Bien);
            }
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => return Leido::Falta,
            Err(_) if camino.is_dir() => return Leido::Falta,
            Err(_) if intento >= 30 => break,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    Leido::Cogido
}

/// Aparta un archivo dañado (al lado, con «.danado») para que el siguiente guardado no lo borre.
pub fn apartar(ruta: &str) {
    let _ = std::fs::copy(del_disco(ruta), del_disco(&format!("{ruta}.danado")));
}

/// Escribe a un temporal y luego lo pone en su sitio: un cierre a medias nunca deja el archivo roto.
/// `seguro`: además espera a que esté en el disco de verdad (aguanta un apagón).
pub fn escribir(ruta: &str, seguro: bool, con: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    if let Some(p) = crate::rutas::padre(ruta) {
        std::fs::create_dir_all(del_disco(p))?;
    }
    let tmp = del_disco(&format!("{ruta}.tmp"));
    let mut f = BufWriter::with_capacity(64 * 1024, File::create(&tmp)?);
    con(&mut f)?;
    let f = f.into_inner().map_err(|e| e.into_error())?;
    if seguro {
        f.sync_all()?;
    }
    drop(f);
    std::fs::rename(tmp, del_disco(ruta))
}

pub(crate) fn lector(ruta: &str) -> io::Result<BufReader<File>> {
    Ok(BufReader::with_capacity(64 * 1024, File::open(del_disco(ruta))?))
}

/// Los números sin parte decimal, sin «.0»: así los escribe C#, y el archivo no cambia al pasar de una versión a otra.
struct ComoNet<F>(F);

macro_rules! igual {
    ($($n:ident($($a:ident: $t:ty),*)),* $(,)?) => {$(
        fn $n<W: ?Sized + Write>(&mut self, w: &mut W $(, $a: $t)*) -> io::Result<()> { self.0.$n(w $(, $a)*) }
    )*};
}

impl<F: Formatter> Formatter for ComoNet<F> {
    fn write_f64<W: ?Sized + Write>(&mut self, w: &mut W, v: f64) -> io::Result<()> {
        if v.fract() == 0.0 && v.abs() < 1e15 { write!(w, "{}", v as i64) } else { self.0.write_f64(w, v) }
    }
    igual! {
        begin_array(), end_array(), begin_array_value(primero: bool), end_array_value(),
        begin_object(), end_object(), begin_object_key(primero: bool), end_object_key(),
        begin_object_value(), end_object_value(),
    }
}

pub fn a_bytes<T: Serialize>(v: &T, con_sangria: bool) -> serde_json::Result<Vec<u8>> {
    let mut b = Vec::new();
    if con_sangria {
        v.serialize(&mut serde_json::Serializer::with_formatter(&mut b, ComoNet(PrettyFormatter::new())))?;
    } else {
        v.serialize(&mut serde_json::Serializer::with_formatter(&mut b, ComoNet(CompactFormatter)))?;
    }
    Ok(b)
}

/// Para `#[serde(flatten, with = "crate::json::otros")]`: sin campos desconocidos no se guarda ni la caja.
pub(crate) mod otros {
    use super::Otros;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use serde_json::{Map, Value};

    pub fn serialize<S: Serializer>(v: &Otros, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(m) => m.serialize(s),
            None => Map::new().serialize(s),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Otros, D::Error> {
        let m = Map::<String, Value>::deserialize(d)?;
        Ok((!m.is_empty()).then(|| Box::new(m)))
    }
}

/// Para `#[serde(deserialize_with = "crate::json::o_nada")]`: un `null` vale lo de fábrica.
pub(crate) fn o_nada<'de, D: serde::Deserializer<'de>, T: serde::Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    use serde::Deserialize;
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}
