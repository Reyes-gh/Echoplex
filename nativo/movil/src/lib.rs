//! Lo de Echoplex que habla con el móvil: el servidor Subsonic (API 1.16.1 y lo básico de OpenSubsonic), lo que hace falta
//! para emparejarlo y el Tailscale de fuera de casa.
//!
//! La biblioteca y los datos del usuario no se copian: se piden al [`Anfitrion`] de canción en canción. En reposo solo
//! duerme el hilo que acepta conexiones.

mod api;
mod datos;
pub mod emparejar;
pub mod fuera;
mod indice;
mod nodo;
mod servidor;
mod win;

pub use datos::{Anfitrion, Biblioteca, ColaPc, Conversion, Conversor, Escucha, Ficha, Flujo, Lista, Portada, Portadas, Puntuar, Usuario, Verso};
pub use servidor::{Ajustes, Servidor, tipo_contenido};
