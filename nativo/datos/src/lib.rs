//! La capa de datos de Echoplex: biblioteca, etiquetas, ajustes, datos del usuario, búsqueda,
//! letras, temas y las listas que pintan las páginas. Sin interfaz, sin red y sin hilos propios.

mod tablas;

pub mod ajustes;
pub mod azar;
pub mod biblioteca;
pub mod busqueda;
pub mod cancion;
pub mod catalogo;
pub mod cola;
pub mod en_linea;
pub mod escaneo;
pub mod etiquetas;
pub mod fechas;
pub mod filtro;
pub mod formato;
pub mod json;
pub mod letras;
pub mod listas;
pub mod meta;
pub mod onedrive;
pub mod paginas;
pub mod paleta;
pub mod portadas;
pub mod rutas;
pub mod salud;
pub mod secreto;
pub mod temas;
pub mod texto;
pub mod usuario;
pub use biblioteca::Biblioteca;
