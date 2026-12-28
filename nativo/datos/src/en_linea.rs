//! Las carpetas en línea (Drive, OneDrive, una web), vistas desde los datos: aquí no hay red, solo lo que hay que preguntarle a
//! quien la tiene. Sus canciones llevan una ruta que no existe en el disco (`…\online\<id>\…`).

use std::io::{self, Read, Seek};

/// De donde se leen las etiquetas: un archivo o algo que va llegando de la nube.
pub trait Origen: Read + Seek + Send {}
impl<T: Read + Seek + Send> Origen for T {}

pub trait EnLinea: Send + Sync {
    /// ¿Es de una carpeta en línea? (canción, carpeta o la propia raíz)
    fn es(&self, ruta: &str) -> bool;
    fn es_raiz(&self, ruta: &str) -> bool;
    /// El nombre que le puso el usuario.
    fn nombre_raiz(&self, raiz: &str) -> Option<String>;
    /// Desconectada sigue en el árbol, pero sin canciones.
    fn conectada(&self, ruta: &str) -> bool;
    /// Rutas de sus canciones (de su índice, sin red); ninguna si está desconectada.
    fn audios(&self, raiz: &str) -> Vec<String>;
    /// Imágenes de una carpeta en línea.
    fn imagenes(&self, carpeta: &str) -> Vec<String>;
    fn subcarpetas(&self, carpeta: &str) -> Vec<String>;
    /// El `.lrc` con el mismo nombre que la canción.
    fn letra(&self, cancion: &str) -> Option<String>;
    /// Un archivo pequeño entero (carátula, letra).
    fn leer_todo(&self, ruta: &str) -> Option<Vec<u8>>;
    /// Para leer sus etiquetas pidiendo solo los trozos que hagan falta.
    fn abrir(&self, ruta: &str) -> io::Result<Box<dyn Origen>>;
    /// Dirección web de la canción (para exportar playlists).
    fn url(&self, ruta: &str) -> Option<String>;
}

/// Sin carpetas en línea.
pub struct SinLinea;

impl EnLinea for SinLinea {
    fn es(&self, _: &str) -> bool {
        false
    }
    fn es_raiz(&self, _: &str) -> bool {
        false
    }
    fn nombre_raiz(&self, _: &str) -> Option<String> {
        None
    }
    fn conectada(&self, _: &str) -> bool {
        true
    }
    fn audios(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn imagenes(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn subcarpetas(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn letra(&self, _: &str) -> Option<String> {
        None
    }
    fn leer_todo(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
    fn abrir(&self, _: &str) -> io::Result<Box<dyn Origen>> {
        Err(io::ErrorKind::NotFound.into())
    }
    fn url(&self, _: &str) -> Option<String> {
        None
    }
}
