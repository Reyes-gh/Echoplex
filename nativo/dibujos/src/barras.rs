//! Las tres barritas de ecualizador (EqualizerBars).
use crate::comun::*;
use crate::curvas::vaiven;
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{Common::*, *};

// bajo, alto, ms, retraso y altura de reposo de cada una
const BARRAS: [(f64, f64, f64, f64, f64); 3] = [(0.25, 1.0, 420.0, 0.0, 0.55), (0.35, 0.9, 560.0, 140.0, 0.9), (0.2, 0.8, 480.0, 60.0, 0.4)];

#[derive(Default)]
pub struct Barras {
    lleva: Option<f64>,  // ms de animación; None = en reposo
    desde: Option<f64>, // hora de la última cuenta; None = congeladas
    congeladas: bool,
    ahora: f64,
    pincel: Option<ID2D1SolidColorBrush>,
}

impl Barras {
    /// Ancho y alto que ocupan.
    pub const TAMANO: (f32, f32) = (11.5, 12.0);

    pub fn nuevas() -> Self {
        Self::default()
    }

    fn cuenta(&mut self, ahora: f64) {
        self.ahora = ahora;
        if let (Some(t), Some(d)) = (self.lleva, self.desde) {
            self.lleva = Some(t + ahora - d);
        }
        self.desde = (self.lleva.is_some() && !self.congeladas).then_some(ahora);
    }

    /// Suben y bajan, o (falso) vuelven a sus alturas de reposo.
    pub fn anima(&mut self, anima: bool, ahora_ms: f64) {
        self.cuenta(ahora_ms);
        self.lleva = if anima { self.lleva.or(Some(0.0)) } else { None };
        self.cuenta(ahora_ms);
    }

    /// Sin ventana a la vista se quedan donde están y siguen desde ahí.
    pub fn congela(&mut self, congela: bool, ahora_ms: f64) {
        self.cuenta(ahora_ms);
        self.congeladas = congela;
        self.cuenta(ahora_ms);
    }

    pub fn avanza(&mut self, ahora_ms: f64) -> Option<f64> {
        self.cuenta(ahora_ms);
        self.desde.map(|_| 1000.0 / 30.0)
    }

    pub fn suelta(&mut self) {
        self.pincel = None;
    }

    /// Desde la esquina de arriba a la izquierda de `rect`.
    pub fn pinta(&mut self, dc: &ID2D1DeviceContext, rect: D2D_RECT_F, relleno: D2D1_COLOR_F) -> Result<()> {
        unsafe {
            let b = tinte(&mut self.pincel, dc, relleno)?;
            for (i, &(bajo, alto, ms, retraso, reposo)) in BARRAS.iter().enumerate() {
                let k = match self.lleva {
                    Some(t) if t >= retraso => (bajo + (alto - bajo) * vaiven((t - retraso) / ms)) as f32,
                    _ => reposo as f32,
                };
                let x = rect.left + i as f32 * 4.5;
                let pie = rect.top + 12.0;
                // el escalado de WPF estira también las esquinas
                dc.FillRoundedRectangle(&redonda(caja(x, pie - 12.0 * k, 2.5, 12.0 * k), 1.0, k), &b);
            }
        }
        Ok(())
    }
}
