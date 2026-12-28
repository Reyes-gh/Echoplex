//! Los controles propios de Echoplex pintados con Direct2D con el aspecto de la versión WPF.
//!
//! La hora (ms) viene siempre de fuera: `avanza(ahora)` pone el estado en esa hora y devuelve en cuántos ms hay que
//! volver a pintar (`None` = quieto); `pinta` dibuja ese estado, dentro del BeginDraw de quien llama. Lo caro se pinta
//! una vez en mapas de bits; `suelta` los libera (obligatorio si se pierde el dispositivo).

mod aurora;
mod barras;
mod comun;
pub mod curvas;
mod onda;
mod portada;
pub mod transicion;
mod vinilo;

pub use aurora::Aurora;
pub use barras::Barras;
pub use onda::Onda;
pub use portada::PortadaBorrosa;
pub use vinilo::Vinilo;
pub use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

/// Desviación típica del gaussiano de Direct2D que equivale a un radio de BlurEffect/DropShadowEffect de WPF (medido).
pub fn sigma(radio: f32) -> f32 {
    radio / 3.0
}
