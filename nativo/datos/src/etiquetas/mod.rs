//! Lector de etiquetas propio. Da lo mismo que TagLibSharp (el de la versión C#), con sus manías: el formato se decide por la
//! extensión, qué bloque manda si hay varios, cómo se parten los artistas… Si no, la biblioteca cambiaría de una versión a otra.
//!
//! Lee de cualquier origen con `Read + Seek` y pide solo lo que mira: las carátulas se saltan sin leerlas (en C# se cargaban
//! enteras para leer el título), que en un disco duro o por internet es casi todo lo que ocupan las etiquetas.

mod ape;
mod asf;
mod flac;
mod id3v1;
mod id3v2;
mod lector;
mod mp4;
mod mpeg;
mod ogg;
mod riff;
mod valores;
mod xiph;

use crate::en_linea::{EnLinea, Origen};
use crate::meta::{Meta, VERSION};
use crate::rutas::{del_disco, extension};
use lector::Lector;
use std::io;
use std::path::Path;

/// Por qué no se pudo leer.
#[derive(Debug)]
pub enum Fallo {
    /// Ahora no (sin red, cogido por otro programa, disco desconectado): hay que volver a intentarlo.
    Io(io::Error),
    /// Dañado o de un formato que no se entiende: no va a cambiar.
    Danado,
}

impl From<io::Error> for Fallo {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::UnexpectedEof { Self::Danado } else { Self::Io(e) }
    }
}

type Sale<T> = Result<T, Fallo>;

/// Cómo es el sonido del archivo. Lo que no se sepa, a cero.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tecnica {
    pub kbps: u32,
    pub hz: u32,
    pub bits: u32,
    pub canales: u32,
}

/// `bytes` de audio en `ms`, en kbps.
fn kbps(bytes: u64, ms: i64) -> u32 {
    if ms > 0 { (bytes as f64 * 8.0 / ms as f64) as u32 } else { 0 }
}

/// Bitrate, frecuencia, profundidad y canales de una canción. Lee el archivo (o la nube): nunca desde la interfaz.
pub fn tecnica(ruta: &str, linea: &dyn EnLinea) -> Option<Tecnica> {
    let mut o = abrir(ruta, linea).ok()?;
    let mut l = Lector::nuevo(&mut *o).ok()?;
    leer(&mut l, ruta, Que::Textos).ok()?;
    Some(l.tecnica)
}

/// Una carátula incrustada.
struct Imagen {
    /// 3 = portada delantera
    tipo: u32,
    datos: Vec<u8>,
}

/// Lo que dice un bloque de etiquetas. Con varios en el archivo, cada dato sale del primero que lo tenga.
#[derive(Default)]
struct Bloque {
    titulo: Option<String>,
    artistas: Vec<String>,
    artistas_album: Vec<String>,
    album: Option<String>,
    generos: Vec<String>,
    ano: u32,
    pista: u32,
    disco: u32,
    bpm: u32,
    letra: Option<String>,
    /// ReplayGain: ganancia de la canción y del álbum, y sus picos.
    volumen: [Option<f64>; 4],
    imagenes: Vec<Imagen>,
}

impl Bloque {
    fn completar(&mut self, o: Bloque) {
        fn si<T: Default + PartialEq>(a: &mut T, b: T) {
            if *a == T::default() {
                *a = b;
            }
        }
        si(&mut self.titulo, o.titulo);
        si(&mut self.artistas, o.artistas);
        si(&mut self.artistas_album, o.artistas_album);
        si(&mut self.album, o.album);
        si(&mut self.generos, o.generos);
        si(&mut self.ano, o.ano);
        si(&mut self.pista, o.pista);
        si(&mut self.disco, o.disco);
        si(&mut self.bpm, o.bpm);
        si(&mut self.letra, o.letra);
        for (a, b) in self.volumen.iter_mut().zip(o.volumen) {
            si(a, b);
        }
        if self.imagenes.is_empty() {
            self.imagenes = o.imagenes;
        }
    }

    fn juntar(bloques: impl IntoIterator<Item = Bloque>) -> Bloque {
        let mut todo = Bloque::default();
        bloques.into_iter().for_each(|b| todo.completar(b));
        todo
    }
}

/// Qué interesa: sin carátulas no se leen.
#[derive(Clone, Copy, PartialEq)]
enum Que {
    Textos,
    Todo,
}

/// Etiquetas y duración en milisegundos.
fn leer(l: &mut Lector, nombre: &str, que: Que) -> Sale<(Bloque, i64)> {
    match extension(nombre).to_ascii_lowercase().as_str() {
        ".mp3" => mpeg::mp3(l, que),
        ".aac" => mpeg::aac(l, que),
        ".flac" => flac::leer(l, que),
        ".ogg" | ".opus" => ogg::leer(l, que),
        ".m4a" => mp4::leer(l, que),
        ".wma" => asf::leer(l, que),
        ".wav" => riff::wav(l, que),
        ".aiff" | ".aif" => riff::aiff(l, que),
        ".ape" => ape::leer(l, que),
        _ => Err(Fallo::Danado),
    }
}

/// `Math.Round(v, 4)`, o nada si no es un número.
fn redondo(v: Option<f64>) -> Option<f64> {
    v.filter(|v| v.is_finite()).map(|v| if v.abs() < 1e16 { (v * 1e4).round_ties_even() / 1e4 } else { v })
}

/// Las etiquetas de un archivo ya abierto. El formato se decide por la extensión de `nombre`.
/// `None` si ahora no se pudo leer: eso no se apunta, se vuelve a intentar. Un archivo dañado sí se apunta, vacío.
pub fn de_origen(origen: &mut dyn Origen, nombre: &str) -> Option<Meta> {
    let ilegible = Meta { version: VERSION, ilegible: true, ..Default::default() };
    match Lector::nuevo(origen).map_err(Fallo::from).and_then(|mut l| leer(&mut l, nombre, Que::Textos)) {
        Ok((b, ms)) => {
            let artista_album = b.artistas_album.into_iter().next();
            let mut m = Meta {
                titulo: b.titulo,
                artista: b.artistas.into_iter().next().or_else(|| artista_album.clone()),
                album: b.album,
                pista: b.pista,
                ms,
                artista_album,
                disco: b.disco,
                ano: b.ano,
                genero: b.generos.into_iter().next(),
                ganancia: redondo(b.volumen[0]),
                ganancia_album: redondo(b.volumen[1]),
                pico: redondo(b.volumen[2]),
                pico_album: redondo(b.volumen[3]),
                bpm: b.bpm,
                version: VERSION,
                ..Default::default()
            };
            m.ilegible = m.vacia();
            Some(m)
        }
        Err(Fallo::Danado) => Some(ilegible),
        Err(Fallo::Io(_)) => None,
    }
}

/// Abre la canción: del disco o, si es de una carpeta en línea, de la nube.
pub fn abrir(ruta: &str, linea: &dyn EnLinea) -> io::Result<Box<dyn Origen>> {
    if linea.es(ruta) { linea.abrir(ruta) } else { Ok(Box::new(std::fs::File::open(del_disco(ruta))?)) }
}

/// Las etiquetas de una canción por su ruta. `None`: ahora no se pudo leer.
pub fn de_ruta(ruta: &str, linea: &dyn EnLinea) -> Option<Meta> {
    de_origen(&mut *abrir(ruta, linea).ok()?, ruta)
}

/// Como [`de_ruta`], con el camino ya montado (vale para nombres que no son Unicode válido).
pub fn de_camino(camino: &Path) -> Option<Meta> {
    de_origen(&mut std::fs::File::open(camino).ok()?, &camino.to_string_lossy())
}

/// La carátula incrustada: la portada o, si no hay, la primera. `Ok(None)` es que no trae (o que el archivo está dañado, que
/// tampoco va a cambiar); `Err`, que ahora no se pudo leer.
pub fn imagen(origen: &mut dyn Origen, nombre: &str) -> io::Result<Option<Vec<u8>>> {
    match Lector::nuevo(origen).map_err(Fallo::from).and_then(|mut l| leer(&mut l, nombre, Que::Todo)) {
        Ok((mut b, _)) => {
            let i = b.imagenes.iter().position(|i| i.tipo == 3).unwrap_or(0);
            Ok((i < b.imagenes.len()).then(|| b.imagenes.swap_remove(i).datos))
        }
        Err(Fallo::Danado) => Ok(None),
        Err(Fallo::Io(e)) => Err(e),
    }
}

/// La carátula incrustada de una canción por su ruta.
pub fn imagen_de(ruta: &str, linea: &dyn EnLinea) -> io::Result<Option<Vec<u8>>> {
    imagen(&mut *abrir(ruta, linea)?, ruta)
}

/// La letra que traen las etiquetas.
pub fn letra(origen: &mut dyn Origen, nombre: &str) -> Option<String> {
    leer(&mut Lector::nuevo(origen).ok()?, nombre, Que::Textos).ok()?.0.letra
}
