//! Echoplex sin ventana: une los datos, el audio, internet y el servidor del móvil.
//!
//! La app crea una [`Casa`], le da órdenes y recibe [`Aviso`]s. Ninguna orden espera al disco ni a la red, salvo las que lo
//! dicen. Los avisos llegan desde otros hilos (casi todos, desde el del reproductor): el cierre no debe bloquear, solo
//! apuntar qué ha cambiado y despertar a la ventana.

mod casa;
mod cuentas;
pub mod imagenes;
pub mod letra;
pub mod linea;
mod movil;
mod musica;
mod nucleo;
mod onda;
mod portadas;
pub mod remuestreo;
mod tempo;
mod vigia;

pub use ::movil::Portada;
pub use casa::{Casa, Opciones};
pub use nucleo::Nucleo;

/// Lo que cambia. Los que no llevan datos dicen qué hay que volver a mirar.
#[derive(Clone, Debug)]
pub enum Aviso {
    Reproductor(audio::reproductor::Aviso),
    /// Hay otra biblioteca: los números de canción de antes ya no valen (`ahora` dice dónde está cada una, o `NINGUNA`).
    Biblioteca { ahora: std::sync::Arc<[u32]> },
    /// Se ha reescaneado y todo sigue igual (como mucho, alguna pasó a estar solo en la nube o al revés).
    SinCambios,
    /// Una imagen de esa carpeta es otra: sus carátulas de antes ya no valen.
    Imagen(String),
    /// Han llegado etiquetas (se juntan: como mucho uno cada 0,4 s).
    Etiquetas,
    /// Ha cambiado el BPM de alguna canción, o si se está calculando.
    Bpm,
    /// Favoritas, playlists o escuchas, cambiadas desde el móvil.
    Usuario,
    /// Cambió lo pendiente de enviar a Last.fm o ListenBrainz.
    Cuentas,
    /// Qué decir de esa cuenta (None: nada; mirar si está conectada).
    Cuenta(red::Service, Option<String>),
    Discord(String),
    /// Cómo está el servidor del móvil (None: apagado).
    Movil(Option<String>),
    AccesoMovil(String),
    Tailscale(::movil::fuera::Estado),
    /// Cómo va una carpeta en línea (por su id; vacío: la que se está añadiendo) y si está trabajando.
    EnLinea { id: String, texto: Option<String>, ocupada: bool },
    /// Cuántas se han medido y si ha acabado («medir la biblioteca»).
    Midiendo { hechas: u32, acabado: bool },
    /// Abrir esta página en el navegador.
    AbrirWeb(String),
    /// Para enseñárselo al usuario.
    Nota(String),
}
