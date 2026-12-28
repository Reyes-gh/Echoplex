//! La forma de onda de la barra de progreso (WaveformBar). Las barritas se pintan una vez en una máscara: avanzar solo
//! mueve el corte entre lo escuchado y el resto (dos llamadas de pintado por fotograma).
use crate::comun::*;
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{Common::*, *};

const PASO: f32 = 3.0; // 2 de barra y 1 de hueco

#[derive(Default)]
pub struct Onda {
    picos: Vec<f32>,
    progreso: f64,
    ancho: f32,
    mascara: Option<((f32, f32, f32, f32, f32), ID2D1Bitmap1)>,
    pincel: Option<ID2D1SolidColorBrush>,
}

impl Onda {
    pub fn nueva() -> Self {
        Self::default()
    }

    /// Volumen máximo de cada trozo de la canción, de 0 a 1.
    pub fn pon_picos(&mut self, picos: &[f32]) {
        self.picos = picos.to_vec();
        self.mascara = None;
    }

    fn escuchadas(&self, progreso: f64) -> usize {
        ((progreso * self.ancho as f64 - 1.0) / PASO as f64 + 1.0).floor().max(0.0) as usize
    }

    /// Por dónde va, de 0 a 1. Verdadero si cambia lo que se ve (hay que repintar).
    pub fn progreso(&mut self, progreso: f64) -> bool {
        let p = progreso.clamp(0.0, 1.0);
        let cambia = self.escuchadas(p) != self.escuchadas(self.progreso);
        self.progreso = p;
        cambia
    }

    pub fn suelta(&mut self) {
        self.mascara = None;
        self.pincel = None;
    }

    pub fn pinta(&mut self, dc: &ID2D1DeviceContext, rect: D2D_RECT_F, escuchado: D2D1_COLOR_F, resto: D2D1_COLOR_F) -> Result<()> {
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        self.ancho = w;
        let n = (w / PASO) as usize;
        if self.picos.is_empty() || w < 4.0 || h < 4.0 || n < 1 {
            return Ok(());
        }
        let s = sitio(dc, rect.left, rect.top, 1.0);
        let clave = (w, h, s.p, s.fx, s.fy);
        let (mw, mh) = ((w * s.p + s.fx).ceil(), (h * s.p + s.fy).ceil());
        unsafe {
            if self.mascara.as_ref().is_none_or(|m| m.0 != clave) {
                let picos = &self.picos;
                let max = picos.iter().fold(0f32, |a, &v| a.max(v));
                let max = if max <= 0.0 { 1.0 } else { max };
                let m = mapa(dc, mw, mh, |d| {
                    d.SetTransform(&(windows_numerics::Matrix3x2::scale(s.p, s.p) * windows_numerics::Matrix3x2::translation(s.fx, s.fy)));
                    let b = liso(d, color(255, 255, 255, 255))?;
                    let l = picos.len();
                    for i in 0..n {
                        let de = i * l / n;
                        let a = ((i + 1) * l / n).max(de + 1).min(l);
                        let v = picos[de.min(l)..a].iter().fold(0f32, |a, &v| a.max(v));
                        let alto = (((v / max) as f64).powf(1.6) as f32 * h).max(2.0);
                        d.FillRoundedRectangle(&redonda(caja(i as f32 * PASO, (h - alto) / 2.0, 2.0, alto), 1.0, 1.0), &b);
                    }
                    Ok(())
                })?;
                self.mascara = Some((clave, m));
            }
            let m = &self.mascara.as_ref().unwrap().1;
            let hechas = self.escuchadas(self.progreso).min(n);
            let corte = if hechas == 0 { 0.0 } else { ((hechas as f32 * PASO - 0.5) * s.p + s.fx).round().min(mw) };
            let antes = transformacion(dc);
            let aa = dc.GetAntialiasMode();
            dc.SetTransform(&s.m);
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            let mut r = Ok(());
            for (x0, x1, c) in [(0.0, corte, escuchado), (corte, mw, resto)] {
                if x1 > x0 {
                    let z = caja(x0, 0.0, x1 - x0, mh);
                    match tinte(&mut self.pincel, dc, c) {
                        Ok(b) => dc.FillOpacityMask(m, &b, Some(&z), Some(&z)),
                        Err(e) => r = Err(e),
                    }
                }
            }
            dc.SetAntialiasMode(aa);
            dc.SetTransform(&antes);
            r
        }
    }
}
