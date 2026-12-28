//! Lo que el servidor necesita de Echoplex. Las fechas en «ticks» de .NET (100 ns desde el año 1).

use std::borrow::Cow;
use std::io::{self, Read, Seek};
use std::net::IpAddr;

/// Una canción, prestada: sin copiar nada (las rutas se piden aparte, solo cuando hacen falta).
#[derive(Default, Clone, Copy)]
pub struct Ficha<'a> {
    /// El que se enseña.
    pub titulo: &'a str,
    /// El de las etiquetas.
    pub titulo_meta: &'a str,
    pub artista: &'a str,
    /// El del álbum o, si no lo dice (o es «varios»), el principal.
    pub de_artista: &'a str,
    /// Sin colaboraciones.
    pub principal: &'a str,
    pub album: &'a str,
    pub genero: &'a str,
    pub recopilatorio: bool,
    /// Su carpeta enseña nombres de archivo en vez de etiquetas.
    pub por_nombre: bool,
    pub pista: u32,
    pub disco: u32,
    pub ano: u32,
    pub ms: Option<u32>,
    pub tam: u64,
    /// Creación del archivo, tal cual la guarda la biblioteca (0 = no se sabe).
    pub creada: i64,
    /// ReplayGain de las etiquetas o, si no las hay, lo medido (dB y picos lineales).
    pub ganancia: Option<f64>,
    pub pico: Option<f64>,
    pub ganancia_album: Option<f64>,
    pub pico_album: Option<f64>,
}

/// Puntúa los campos plegados de algo, cada uno con su peso (0 = no encaja).
pub type Puntuar<'a> = Box<dyn Fn(&[(&str, f64)]) -> f64 + 'a>;

/// La biblioteca. Las canciones van de 0 a `canciones()-1`, en su orden; las carpetas, por su ruta completa.
pub trait Biblioteca {
    /// Cambia cuando cambian las canciones (sus números ya no valen).
    fn version(&self) -> u64;
    fn canciones(&self) -> u32;
    fn cancion(&self, n: u32) -> Ficha<'_>;
    fn ruta(&self, n: u32) -> Cow<'_, str>;
    /// Lo que queda de la ruta dentro de su carpeta de música.
    fn relativa(&self, n: u32) -> Cow<'_, str>;
    /// La carpeta de su álbum: la suya o, si es de un disco («CD 1»), la de encima.
    fn carpeta_album(&self, n: u32) -> Cow<'_, str>;
    /// La de esa ruta, sin mirar mayúsculas.
    fn buscar(&self, ruta: &str) -> Option<u32>;
    /// Las carpetas de música que existen ahora.
    fn raices(&self) -> Vec<Cow<'_, str>>;
    fn nombre_raiz(&self, ruta: &str) -> Cow<'_, str>;
    /// Las subcarpetas, en orden natural.
    fn hijas(&self, carpeta: &str) -> Vec<Cow<'_, str>>;
    /// Las canciones que están justo en la carpeta.
    fn canciones_en(&self, carpeta: &str) -> Cow<'_, [u32]>;
    /// Sin acentos, mayúsculas ni signos (`datos::texto::plegar`).
    fn plegar(&self, texto: &str) -> String;
    /// Cuánto encaja lo buscado en unos textos ya plegados, cada uno con su peso (`datos::busqueda::Consulta`).
    fn consulta(&self, texto: &str) -> Puntuar<'_>;
    /// Sonoridad conjunta (ganancia, pico) de un álbum, si están medidas todas sus canciones.
    fn medida_album(&self, _canciones: &[u32]) -> Option<(f64, f64)> {
        None
    }
}

pub struct Lista<'a> {
    pub id: &'a str,
    pub nombre: &'a str,
    /// En UTC.
    pub creada: i64,
    /// Se rellena sola: desde el móvil no se cambian sus canciones.
    pub inteligente: bool,
}

#[derive(Clone, Copy)]
pub struct Escucha {
    pub veces: i32,
    /// En UTC.
    pub ultima: i64,
}

/// Lo que suena (o sonó) en el PC.
pub struct ColaPc {
    pub actual: String,
    /// En segundos.
    pub posicion: f64,
    pub siguientes: Vec<String>,
    /// En UTC.
    pub cambiada: i64,
}

/// Listas, favoritas y escuchas; todo por la ruta de la canción.
pub trait Usuario {
    /// La última marcada, la primera.
    fn favoritas(&self) -> Box<dyn Iterator<Item = &str> + '_>;
    fn es_favorita(&self, ruta: &str) -> bool;
    fn poner_favorita(&mut self, ruta: &str, si: bool);
    fn listas(&self) -> Box<dyn Iterator<Item = Lista<'_>> + '_>;
    fn canciones_de(&self, lista: &str) -> Box<dyn Iterator<Item = &str> + '_>;
    /// Da su identificador.
    fn crear_lista(&mut self, nombre: &str, rutas: &[String]) -> String;
    fn poner_canciones(&mut self, lista: &str, rutas: &[String]);
    /// Las que no estén ya.
    fn anadir(&mut self, lista: &str, rutas: &[String]);
    fn renombrar(&mut self, lista: &str, nombre: &str);
    fn borrar(&mut self, lista: &str);
    fn escucha(&self, ruta: &str) -> Option<Escucha>;
    /// Se escuchó en el móvil: cuenta (resumen, historial) y va a Last.fm / ListenBrainz. `ms`: cuándo empezó (Unix).
    fn escuchada(&mut self, b: &dyn Biblioteca, ruta: &str, ms: i64);
    /// Está sonando en el móvil.
    fn sonando(&mut self, b: &dyn Biblioteca, ruta: &str, ms: i64);
    fn cola_pc(&self) -> Option<ColaPc>;
    /// Canciones parecidas (la radio).
    fn radio(&mut self, b: &dyn Biblioteca, semilla: &str, cuantas: usize) -> Vec<String>;
}

/// De qué se quiere la carátula.
#[derive(Debug, PartialEq)]
pub enum Portada {
    Cancion(String),
    Carpeta(String),
    Lista(String),
}

pub trait Portadas {
    /// El JPEG (calidad 88) de como mucho `px` de lado, o nada.
    fn portada(&self, de: &Portada, px: u32) -> Option<Vec<u8>>;
}

/// Una canción abierta para pasarla a MP3.
pub trait Conversion: Send {
    /// Lo que dura según el decodificador.
    fn segundos(&self) -> f64;
    /// Desde ese segundo, a MP3 de esos kbps: cada trozo va a `salida` hasta que se acabe o esta diga que no quiere más.
    fn convertir(self: Box<Self>, desde: f64, kbps: u32, salida: &mut dyn FnMut(&[u8]) -> io::Result<bool>) -> io::Result<()>;
}

pub trait Conversor {
    fn abrir_conversion(&self, ruta: &str) -> io::Result<Box<dyn Conversion>>;
}

pub trait Flujo: Read + Seek + Send {}
impl<T: Read + Seek + Send> Flujo for T {}

/// Una línea de letra; `ms` si va sincronizada.
pub struct Verso {
    pub ms: Option<i64>,
    pub texto: String,
}

/// Echoplex visto por el servidor. Se llama desde los hilos de las conexiones (el que use COM, que lo inicie en ellos).
pub trait Anfitrion: Portadas + Conversor + Send + Sync + 'static {
    /// Ejecuta `f` con la biblioteca y los datos del usuario en exclusiva (lo que en C# era el hilo de la interfaz).
    fn con(&self, f: &mut dyn FnMut(&dyn Biblioteca, &mut dyn Usuario));
    /// La letra (archivo, .lrc o internet), ya con su desfase.
    fn letra(&self, ruta: &str) -> Option<Vec<Verso>>;
    /// El archivo (o la canción en línea) tal cual.
    fn abrir(&self, ruta: &str) -> io::Result<Box<dyn Flujo>>;
    /// Se conectó una app (parámetro `c`).
    fn acceso(&self, _app: &str, _desde: IpAddr) {}
}
