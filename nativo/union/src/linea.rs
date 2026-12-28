//! Las carpetas en línea de `red`, como las quieren los datos y el reproductor.

use audio::origen::{Abridor, Corte, Flujo};
use datos::en_linea::{EnLinea, Origen};
use red::{Cancel, OnlineLibrary, RemoteStream, StreamControl};
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;

#[derive(Clone)]
pub struct Linea(pub Arc<OnlineLibrary>);

impl EnLinea for Linea {
    fn es(&self, ruta: &str) -> bool {
        self.0.is_online(ruta)
    }
    fn es_raiz(&self, ruta: &str) -> bool {
        self.0.is_online_root(ruta)
    }
    fn nombre_raiz(&self, raiz: &str) -> Option<String> {
        self.0.root_name(raiz)
    }
    fn conectada(&self, ruta: &str) -> bool {
        self.0.is_connected(ruta)
    }
    fn audios(&self, raiz: &str) -> Vec<String> {
        self.0.audio_files(raiz)
    }
    fn imagenes(&self, carpeta: &str) -> Vec<String> {
        self.0.images_in(carpeta)
    }
    fn subcarpetas(&self, carpeta: &str) -> Vec<String> {
        self.0.subfolders_of(carpeta)
    }
    fn letra(&self, cancion: &str) -> Option<String> {
        self.0.lrc_for(cancion)
    }
    fn leer_todo(&self, ruta: &str) -> Option<Vec<u8>> {
        self.0.read_all_bytes(ruta, &Cancel::new()).map(Arc::unwrap_or_clone)
    }
    fn abrir(&self, ruta: &str) -> io::Result<Box<dyn Origen>> {
        Ok(Box::new(self.0.open_tags(ruta, &Cancel::new())?))
    }
    fn url(&self, ruta: &str) -> Option<String> {
        self.0.web_url(ruta)
    }
}

impl Linea {
    /// La carátula de dentro de una canción en línea (se guarda en el disco la primera vez).
    pub fn incrustada(&self, ruta: &str) -> Option<Vec<u8>> {
        let leer = |mut f: RemoteStream| datos::etiquetas::imagen(&mut f, ruta).map_err(|_| ());
        self.0.embedded_cover(ruta, &leer, &Cancel::new())
    }
}

/// Una canción en línea para que suene: se descarga según se lee.
pub struct AbridorRed {
    pub linea: Arc<OnlineLibrary>,
    pub ruta: String,
}

impl Abridor for AbridorRed {
    fn abrir(&self) -> io::Result<Box<dyn Flujo>> {
        Ok(Box::new(FlujoRed(self.linea.open_stream(&self.ruta, &Cancel::new())?)))
    }
    fn nombre(&self) -> &str {
        datos::rutas::nombre(&self.ruta)
    }
    fn enfocar(&self) {
        self.linea.focus(&self.ruta);
    }
}

struct FlujoRed(RemoteStream);

impl Read for FlujoRed {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.0.read(b)
    }
}
impl Seek for FlujoRed {
    fn seek(&mut self, a: SeekFrom) -> io::Result<u64> {
        self.0.seek(a)
    }
}
impl Flujo for FlujoRed {
    fn largo(&self) -> u64 {
        self.0.len()
    }
    fn corte(&self) -> Option<Arc<dyn Corte>> {
        Some(Arc::new(CorteRed(self.0.control())))
    }
}

struct CorteRed(StreamControl);
impl Corte for CorteRed {
    fn interrumpir(&self) {
        self.0.interrupt();
    }
    fn cancelar(&self) {
        self.0.cancel();
    }
    fn roto(&self) -> bool {
        self.0.broken()
    }
}
