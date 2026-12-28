//! El vinilo de Inicio: la portada es la funda y el disco asoma por la derecha girando a 33⅓ rpm.
use crate::comun::*;
use crate::curvas::Curva;
use std::mem::ManuallyDrop;
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows_numerics::{Matrix3x2, Vector2};

// la funda (S × S), el disco (radio R) y el escenario, en sus unidades
const S: f32 = 200.0;
const ESQUINA: f32 = 3.0;
const R: f32 = 94.0;
const ETIQUETA: f32 = 33.0;
const AGUJERO: f32 = 2.6;
const IZQ: f32 = 2.0;
const ARR: f32 = 4.0;
const ANCHO: f32 = IZQ + S + R + 8.0;
const ALTO: f32 = ARR + S + 10.0;
const DENTRO: f64 = -78.0;
const VUELTA_MS: f64 = 1800.0;
const RAMPA_MS: f64 = 800.0;
const RAMPA_GRADOS: f64 = 80.0;
const FOTOGRAMA: f64 = 1000.0 / 30.0;

#[derive(Clone, Copy)]
enum Giro {
    Quieto(f64),
    Arranca(f64, f64), // ángulo de partida y hora
    Frena(f64, f64),
}

// lo que se ve (unidades: x, y, ancho, alto) de cada capa
type Zona = (f32, f32, f32, f32);
const Z_DISCO: Zona = (-2.0, -2.0, 2.0 * R + 4.0, 2.0 * R + 4.0);
const Z_SOMBRA: Zona = (0.0, 0.0, 2.0 * R + 24.0, 2.0 * R + 24.0);
const Z_FUNDA: Zona = (-14.0, -12.0, 238.0, 240.0);

struct Capas {
    clave: (f32, f32, f32),
    sombra: ID2D1Bitmap1,
    brillo: ID2D1Bitmap1,
    disco: Option<ID2D1Bitmap1>,
    funda: Option<ID2D1Bitmap1>,
}

pub struct Vinilo {
    portada: Option<ID2D1Bitmap>,
    acento: [u8; 3],
    sonando: bool,
    se_mueve: bool,
    giro: Giro,
    desliza: (f64, f64, f64), // de, a, hora de salida
    suave: bool,
    ahora: f64,
    capas: Option<Capas>,
}

impl Default for Vinilo {
    fn default() -> Self {
        Self::nuevo()
    }
}

impl Vinilo {
    pub fn nuevo() -> Self {
        Vinilo { portada: None, acento: [0, 191, 255], sonando: false, se_mueve: true, giro: Giro::Quieto(0.0), desliza: (DENTRO, DENTRO, 0.0), suave: false, ahora: 0.0, capas: None }
    }

    /// La portada (opaca: detrás de la funda no se pinta el disco) y el color del tema para cuando no la hay.
    pub fn pon_portada(&mut self, portada: Option<ID2D1Bitmap>, acento: [u8; 3]) {
        self.portada = portada;
        self.acento = acento;
        if let Some(c) = &mut self.capas {
            c.disco = None;
            c.funda = None;
        }
    }

    /// Suena o está en pausa; `suave` sale o se mete con su animación y arranca o frena poco a poco.
    pub fn gira(&mut self, sonando: bool, suave: bool, ahora_ms: f64) {
        self.ahora = ahora_ms;
        let suave = suave && self.se_mueve;
        let x = self.deslizamiento();
        let angulo = self.angulo();
        let destino = if sonando { 0.0 } else { DENTRO };
        self.desliza = (if suave { x } else { destino }, destino, ahora_ms);
        self.suave = suave;
        let girar = sonando && self.se_mueve;
        let giraba = matches!(self.giro, Giro::Arranca(..));
        self.sonando = sonando;
        if girar != giraba {
            self.giro = match (girar, suave) {
                (true, true) => Giro::Arranca(angulo, ahora_ms),
                // ya lanzado: como si la rampa hubiera terminado
                (true, false) => Giro::Arranca(angulo - RAMPA_GRADOS, ahora_ms - RAMPA_MS),
                (false, true) => Giro::Frena(angulo, ahora_ms),
                (false, false) => Giro::Quieto(angulo),
            };
        } else if !suave {
            if let Giro::Frena(..) = self.giro {
                self.giro = Giro::Quieto(angulo);
            }
        }
    }

    /// Falso cuando no se ve o las animaciones están quitadas: todo se queda en su sitio y sin fotogramas.
    pub fn se_mueve(&mut self, se_mueve: bool, ahora_ms: f64) {
        if self.se_mueve != se_mueve {
            self.ahora = ahora_ms;
            self.se_mueve = se_mueve;
            self.gira(self.sonando, false, ahora_ms);
        }
    }

    pub fn avanza(&mut self, ahora_ms: f64) -> Option<f64> {
        self.ahora = ahora_ms;
        if let Giro::Frena(de, t) = self.giro {
            if ahora_ms - t >= RAMPA_MS {
                self.giro = Giro::Quieto((de + RAMPA_GRADOS) % 360.0);
            }
        }
        let (de, a, t) = self.desliza;
        let fin = t + if a == 0.0 { 620.0 } else { 900.0 };
        let deslizando = self.suave && de != a && ahora_ms < fin;
        (deslizando || !matches!(self.giro, Giro::Quieto(_))).then_some(FOTOGRAMA)
    }

    /// Grados, en el sentido de las agujas.
    pub fn angulo(&self) -> f64 {
        match self.giro {
            Giro::Quieto(a) => a,
            Giro::Arranca(de, t) => {
                let ms = (self.ahora - t).max(0.0);
                let a = if ms < RAMPA_MS { de + RAMPA_GRADOS * (ms / RAMPA_MS).powi(2) } else { de + RAMPA_GRADOS + (ms - RAMPA_MS) / VUELTA_MS * 360.0 };
                a.rem_euclid(360.0)
            }
            Giro::Frena(de, t) => {
                let p = ((self.ahora - t) / RAMPA_MS).clamp(0.0, 1.0);
                (de + RAMPA_GRADOS * (1.0 - (1.0 - p) * (1.0 - p))).rem_euclid(360.0)
            }
        }
    }

    /// Cuánto está metido el disco (0 fuera, -78 dentro).
    pub fn deslizamiento(&self) -> f64 {
        let (de, a, t) = self.desliza;
        if !self.suave {
            return a;
        }
        let ms = self.ahora - t;
        let k = if a == 0.0 { Curva::Atras(0.28).en(ms / 620.0) } else { Curva::CubicaEntradaSalida.en((ms - 250.0) / 650.0) };
        de + (a - de) * k
    }

    pub fn suelta(&mut self) {
        self.capas = None;
    }

    /// Encajado sin deformar en `rect`, como el Viewbox.
    pub fn pinta(&mut self, dc: &ID2D1DeviceContext, rect: D2D_RECT_F) -> Result<()> {
        let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
        let u = (w / ANCHO).min(h / ALTO);
        if u <= 0.0 {
            return Ok(());
        }
        let s = sitio(dc, rect.left + (w - ANCHO * u) / 2.0, rect.top + (h - ALTO * u) / 2.0, u);
        let p = s.p.min(8.0);
        let (angulo, desliza) = (self.angulo() as f32, self.deslizamiento() as f32);
        unsafe {
            let clave = (p, s.fx, s.fy);
            if self.capas.as_ref().is_none_or(|c| c.clave != clave) {
                self.capas = Some(Capas { clave, sombra: capa(dc, Z_SOMBRA, p, 0.0, 0.0, |d| sombra_disco(d))?, brillo: capa(dc, Z_DISCO, p, 0.0, 0.0, |d| brillo(d))?, disco: None, funda: None });
            }
            let c = self.capas.as_mut().unwrap();
            let (portada, ac) = (self.portada.as_ref(), self.acento);
            if c.disco.is_none() {
                c.disco = Some(capa(dc, Z_DISCO, p, 0.0, 0.0, |d| disco(d, portada, ac))?);
            }
            if c.funda.is_none() {
                c.funda = Some(funda(dc, p, s.fx, s.fy, portada, ac)?);
            }

            let antes = transformacion(dc);
            let base = s.m;
            // píxeles de capa (desde el origen del escenario) de un punto en unidades
            let en = |x: f32, y: f32| punto(x * p + s.fx, y * p + s.fy);
            let pon = |v: Vector2, giro: f32, b: &ID2D1Bitmap1| -> Result<()> {
                let t = b.GetPixelSize();
                let m = Matrix3x2::translation(v.X, v.Y) * base;
                let m = if giro == 0.0 { m } else { Matrix3x2::rotation_around(giro, punto(t.width as f32 / 2.0, t.height as f32 / 2.0)) * m };
                dc.SetTransform(&m);
                estampa(dc, b, 0.0, 0.0)
            };
            // lo que tapa la funda no se pinta
            dc.SetTransform(&base);
            let tapa = en(IZQ + S - ESQUINA, 0.0).X.floor();
            dc.PushAxisAlignedClip(&caja(tapa, -40.0 * p, ANCHO * p, (ALTO + 80.0) * p), D2D1_ANTIALIAS_MODE_ALIASED);
            let (dx, dy) = (IZQ + S - R + desliza, ARR + S / 2.0 - R);
            let r = pon(en(dx - 10.0, dy - 7.0), 0.0, &c.sombra)
                .and_then(|_| pon(en(dx - 2.0, dy - 2.0), angulo, c.disco.as_ref().unwrap()))
                .and_then(|_| pon(en(dx - 2.0, dy - 2.0), 0.0, &c.brillo));
            dc.SetTransform(&base);
            dc.PopAxisAlignedClip();
            let f = c.funda.as_ref().unwrap();
            let (ox, oy) = ((Z_FUNDA.0 * p + s.fx).floor(), (Z_FUNDA.1 * p + s.fy).floor());
            let r = r.and_then(|_| estampa(dc, f, ox, oy));
            dc.SetTransform(&antes);
            r
        }
    }
}

/// Como Render() del original: se pinta a 3 px por unidad y se reduce una sola vez al tamaño en que se ve.
unsafe fn capa(dc: &ID2D1DeviceContext, z: Zona, p: f32, fx: f32, fy: f32, pinta: impl FnOnce(&ID2D1DeviceContext) -> Result<()>) -> Result<ID2D1Bitmap1> {
    let q = p.max(3.0);
    let grande = mapa(dc, z.2 * q, z.3 * q, |d| {
        d.SetTransform(&(Matrix3x2::translation(-z.0, -z.1) * Matrix3x2::scale(q, q)));
        pinta(d)
    })?;
    if q == p && fx == 0.0 && fy == 0.0 {
        return Ok(grande);
    }
    let t = grande.GetPixelSize();
    mapa(dc, z.2 * p + fx, z.3 * p + fy, |d| {
        let k = p / q;
        d.DrawBitmap(&grande.cast::<ID2D1Bitmap>()?, Some(&caja(fx, fy, t.width as f32 * k, t.height as f32 * k)), 1.0, D2D1_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR, None, None);
        Ok(())
    })
}

/// La parte central cuadrada de la portada como pincel que llena `r`.
unsafe fn cuadrada(d: &ID2D1DeviceContext, portada: &ID2D1Bitmap, r: D2D_RECT_F) -> Result<ID2D1BitmapBrush1> {
    let t = portada.GetSize();
    let lado = r.right - r.left;
    let k = lado / t.width.min(t.height);
    let props = D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC };
    let marco = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2::scale(k, k) * Matrix3x2::translation(r.left + (lado - t.width * k) / 2.0, r.top + (lado - t.height * k) / 2.0) };
    d.CreateBitmapBrush(portada, Some(&props), Some(&marco))
}

fn blanco(a: u8) -> D2D1_COLOR_F {
    color(255, 255, 255, a)
}

fn negro(a: u8) -> D2D1_COLOR_F {
    color(0, 0, 0, a)
}

unsafe fn funda(dc: &ID2D1DeviceContext, p: f32, fx: f32, fy: f32, portada: Option<&ID2D1Bitmap>, ac: [u8; 3]) -> Result<ID2D1Bitmap1> {
    let z = Z_FUNDA;
    // la funda, a su resolución de pintado y reducida
    let (ox, oy) = ((z.0 * p + fx).floor(), (z.1 * p + fy).floor());
    let en = |x: f32, y: f32| punto(x * p + fx - ox, y * p + fy - oy);
    let sitio = en(IZQ, ARR);
    let carton = capa(dc, (0.0, 0.0, S, S), p, sitio.X.fract(), sitio.Y.fract(), |d| {
        let r = caja(0.0, 0.0, S, S);
        let forma = redonda(r, ESQUINA, ESQUINA);
        match portada {
            Some(c) => d.FillRoundedRectangle(&forma, &cuadrada(d, c, r)?),
            None => {
                let oscuro = |v: u8| (v as f32 * 0.35) as u8;
                let fin = S * std::f32::consts::FRAC_1_SQRT_2;
                let g = lineal(d, punto(0.0, 0.0), punto(fin, fin), &[(0.0, color(ac[0], ac[1], ac[2], 255)), (1.0, color(oscuro(ac[0]), oscuro(ac[1]), oscuro(ac[2]), 255))])?;
                d.FillRoundedRectangle(&forma, &g);
            }
        }
        d.FillRoundedRectangle(&forma, &lineal(d, punto(0.0, 0.0), punto(S, S), &[(0.0, blanco(0x1C)), (0.45, blanco(0))])?);
        d.FillRoundedRectangle(&forma, &lineal(d, punto(0.9 * S, 0.0), punto(S, 0.0), &[(0.0, negro(0)), (1.0, negro(0x38))])?);
        let filo = lineal(d, punto(0.0, 0.4), punto(0.0, S - 0.4), &[(0.0, blanco(0x48)), (1.0, negro(0x30))])?;
        d.DrawRoundedRectangle(&redonda(caja(0.4, 0.4, S - 0.8, S - 0.8), ESQUINA, ESQUINA), &filo, 0.8, None);
        Ok(())
    })?;
    // su sombra (radio 10) y encima la funda, en una sola capa
    let (w, h) = (z.2 * p + 1.0, z.3 * p + 1.0);
    let silueta = mapa(dc, w, h, |d| {
        let a = en(IZQ + 3.0, ARR + 5.0);
        d.FillRoundedRectangle(&redonda(caja(a.X, a.Y, S * p, S * p), ESQUINA * p, ESQUINA * p), &liso(d, negro(0x78))?);
        Ok(())
    })?;
    mapa(dc, w, h, |d| {
        let e = d.CreateEffect(&CLSID_D2D1GaussianBlur)?;
        e.SetInput(0, &silueta, true);
        e.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(crate::sigma(10.0) * p).to_ne_bytes())?;
        d.DrawImage(&e.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        estampa(d, &carton, sitio.X.floor(), sitio.Y.floor())
    })
}

unsafe fn disco(d: &ID2D1DeviceContext, portada: Option<&ID2D1Bitmap>, ac: [u8; 3]) -> Result<()> {
    let c = punto(R, R);
    let anillo = |r: f32| elipse(R, R, r, r);
    d.FillEllipse(&anillo(R), &radial(d, c, R, R, &[(0.0, color(0x1B, 0x1C, 0x21, 255)), (1.0, color(0x0D, 0x0E, 0x11, 255))])?);
    let (a, b, hueco) = (liso(d, blanco(0x13))?, liso(d, blanco(0x09))?, liso(d, blanco(0x0C))?);
    let huecos = [ETIQUETA + 21.0, ETIQUETA + 34.0, ETIQUETA + 46.0];
    let (mut r, mut i) = ((ETIQUETA + 7.0) as f64, 0);
    while r < (R - 3.0) as f64 {
        if !huecos.iter().any(|&g| (r - g as f64).abs() < 0.9) {
            d.DrawEllipse(&anillo(r as f32), if i % 2 == 0 { &a } else { &b }, 0.32, None);
        }
        r += 1.05;
        i += 1;
    }
    for g in huecos {
        d.DrawEllipse(&anillo(g), &hueco, 0.9, None);
    }
    d.DrawEllipse(&anillo(R - 0.7), &liso(d, color(0x5A, 0x5C, 0x66, 0x40))?, 1.2, None);
    match portada {
        Some(p) => d.FillEllipse(&anillo(ETIQUETA), &cuadrada(d, p, caja(R - ETIQUETA, R - ETIQUETA, 2.0 * ETIQUETA, 2.0 * ETIQUETA))?),
        None => d.FillEllipse(&anillo(ETIQUETA), &liso(d, color(ac[0], ac[1], ac[2], 255))?),
    }
    d.DrawEllipse(&anillo(ETIQUETA), &liso(d, negro(0x90))?, 0.8, None);
    d.FillEllipse(&anillo(AGUJERO), &liso(d, color(0x0A, 0x0A, 0x0C, 255))?);
    d.DrawEllipse(&anillo(AGUJERO), &liso(d, blanco(0x50))?, 0.4, None);
    Ok(())
}

unsafe fn brillo(d: &ID2D1DeviceContext) -> Result<()> {
    let c = punto(R, R);
    let f = d.GetFactory()?;
    let aros = [Some(f.CreateEllipseGeometry(&elipse(R, R, R - 1.0, R - 1.0))?.cast::<ID2D1Geometry>()?), Some(f.CreateEllipseGeometry(&elipse(R, R, ETIQUETA + 4.0, ETIQUETA + 4.0))?.cast()?)];
    let corona: ID2D1Geometry = f.CreateGeometryGroup(D2D1_FILL_MODE_ALTERNATE, &aros)?.cast()?;
    let mut capa = D2D1_LAYER_PARAMETERS1 {
        contentBounds: caja(-1e4, -1e4, 2e4, 2e4),
        geometricMask: ManuallyDrop::new(Some(corona)),
        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        maskTransform: Matrix3x2::identity(),
        opacity: 1.0,
        ..Default::default()
    };
    d.PushLayer(&capa, None::<&ID2D1Layer>);
    ManuallyDrop::drop(&mut capa.geometricMask);
    let r = (|| -> Result<()> {
        for (grados, alfa) in [(40.0f32, 0x34u8), (220.0, 0x24)] {
            let en = |g: f32, r: f32| punto(c.X + r * g.to_radians().cos(), c.Y - r * g.to_radians().sin());
            let (p1, p2) = (en(grados - 16.0, R * 1.3), en(grados + 16.0, R * 1.3));
            let cuna = f.CreatePathGeometry()?;
            let s = cuna.Open()?;
            s.BeginFigure(c, D2D1_FIGURE_BEGIN_FILLED);
            s.AddLine(p1);
            s.AddLine(p2);
            s.EndFigure(D2D1_FIGURE_END_CLOSED);
            s.Close()?;
            // el degradado de WPF va en proporción a la caja de la cuña
            let (x0, x1) = (c.X.min(p1.X).min(p2.X), c.X.max(p1.X).max(p2.X));
            let (y0, y1) = (c.Y.min(p1.Y).min(p2.Y), c.Y.max(p1.Y).max(p2.Y));
            let m = grados.to_radians();
            let centro = punto(x0 + (0.5 + 0.5 * m.cos()) * (x1 - x0), y0 + (0.5 - 0.5 * m.sin()) * (y1 - y0));
            let g = radial(d, centro, 0.55 * (x1 - x0), 0.55 * (y1 - y0), &[(0.0, color(0xE8, 0xEC, 0xF4, alfa)), (1.0, blanco(0))])?;
            d.FillGeometry(&cuna, &g, None::<&ID2D1Brush>);
        }
        Ok(())
    })();
    d.PopLayer();
    r
}

unsafe fn sombra_disco(d: &ID2D1DeviceContext) -> Result<()> {
    let r = R + 12.0;
    d.FillEllipse(&elipse(r, r, r, r), &radial(d, punto(r, r), r, r, &[(0.82, negro(0x80)), (1.0, negro(0))])?);
    Ok(())
}
