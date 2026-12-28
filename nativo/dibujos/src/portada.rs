//! La portada muy difuminada (BlurredCover): se calcula una vez a un cuarto de resolución y luego solo se estira.
use crate::comun::*;
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::{Common::*, *};

const REDUCCION: f32 = 4.0;
const TOLERANCIA: f32 = 0.06;
const ASIENTO_MS: f64 = 160.0;

pub struct PortadaBorrosa {
    fuente: Option<ID2D1Bitmap>,
    /// Radio del desenfoque, en las unidades del BlurEffect.
    pub radio: f32,
    hecha: Option<(ID2D1Bitmap1, (f32, f32))>,
    visto: (f32, f32),
    cambio: Option<f64>, // hora del último cambio de tamaño, mientras se estira
    exacta: bool,
    ahora: f64,
}

impl Default for PortadaBorrosa {
    fn default() -> Self {
        Self::nueva()
    }
}

impl PortadaBorrosa {
    pub fn nueva() -> Self {
        PortadaBorrosa { fuente: None, radio: 45.0, hecha: None, visto: (0.0, 0.0), cambio: None, exacta: false, ahora: 0.0 }
    }

    pub fn pon_portada(&mut self, portada: Option<ID2D1Bitmap>) {
        self.fuente = portada;
        self.suelta();
    }

    pub fn suelta(&mut self) {
        self.hecha = None;
        self.cambio = None;
    }

    /// `Some` mientras queda por rehacerla exacta tras un cambio de tamaño.
    pub fn avanza(&mut self, ahora_ms: f64) -> Option<f64> {
        self.ahora = ahora_ms;
        let falta = ASIENTO_MS - (ahora_ms - self.cambio?);
        if falta > 0.0 {
            return Some(falta);
        }
        self.cambio = None;
        self.exacta = true;
        Some(0.0)
    }

    pub fn pinta(&mut self, dc: &ID2D1DeviceContext, rect: D2D_RECT_F) -> Result<()> {
        let tam = (rect.right - rect.left, rect.bottom - rect.top);
        let Some(fuente) = &self.fuente else { return Ok(()) };
        if tam.0 < 1.0 || tam.1 < 1.0 {
            return Ok(());
        }
        let lejos = |a: f32, b: f32| (a - b).abs() > a * TOLERANCIA;
        let rehacer = match &self.hecha {
            None => true,
            Some((_, t)) => *t != tam && (self.exacta || lejos(tam.0, t.0) || lejos(tam.1, t.1)),
        };
        if tam != self.visto && !rehacer {
            self.cambio = Some(self.ahora);
        }
        self.visto = tam;
        self.exacta = false;
        unsafe {
            if rehacer {
                self.hecha = Some((difumina(dc, fuente, tam, self.radio)?, tam));
                // hecha a medio cambio: se vuelve a mirar al quedarse quieto
                if self.cambio.is_some() {
                    self.cambio = Some(self.ahora);
                }
            }
            let b = &self.hecha.as_ref().unwrap().0;
            dc.DrawBitmap(&b.cast::<ID2D1Bitmap>()?, Some(&rect), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        }
        Ok(())
    }
}

/// La portada en w×h (UniformToFill) con un gaussiano de ese radio, a 1/4 de resolución.
unsafe fn difumina(dc: &ID2D1DeviceContext, fuente: &ID2D1Bitmap, tam: (f32, f32), radio: f32) -> Result<ID2D1Bitmap1> {
    let (w, h) = (tam.0 / REDUCCION, tam.1 / REDUCCION);
    let nitida = mapa(dc, w, h, |d| {
        let t = fuente.GetSize();
        let k = (w / t.width).max(h / t.height);
        let r = caja((w - t.width * k) / 2.0, (h - t.height * k) / 2.0, t.width * k, t.height * k);
        d.PushAxisAlignedClip(&caja(0.0, 0.0, w, h), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        d.DrawBitmap(fuente, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
        d.PopAxisAlignedClip();
        Ok(())
    })?;
    mapa(dc, w, h, |d| {
        let e = d.CreateEffect(&CLSID_D2D1GaussianBlur)?;
        e.SetInput(0, &nitida, true);
        e.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(crate::sigma(radio) / REDUCCION).to_ne_bytes())?;
        d.DrawImage(&e.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        Ok(())
    })
}
