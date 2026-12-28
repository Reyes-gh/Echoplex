//! El motor de audio de Echoplex. Lo normal es usar [`reproductor::Reproductor`]; las piezas sueltas (decodificar, medir,
//! ecualizador…) también se pueden usar por su cuenta.

pub mod analisis;
pub mod bpm;
#[doc(hidden)]
pub mod com;
pub mod controles;
pub mod decodificar;
pub mod dispositivo;
pub mod ecualizador;
pub mod evento;
pub mod flac;
pub mod formato;
pub mod mp3;
pub(crate) mod nucleo;
pub mod onda;
pub mod origen;
pub mod reproductor;
pub(crate) mod rutas;
pub(crate) mod salida;
pub mod sonoridad;
