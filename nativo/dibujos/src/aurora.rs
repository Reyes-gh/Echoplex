//! La aurora: manchas de color que derivan detrás del contenido (y las luces de la pantalla completa). El degradado de
//! cada mancha es una máscara fija de 256×256 que se estira; el color es un pincel liso: nada se rehace por fotograma.
use crate::comun::*;
use crate::curvas::{vaiven, Curva};
use windows::core::Result;
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_A8_UNORM;
use windows_numerics::Matrix3x2;

#[derive(Clone, Copy)]
enum Lado {
    Menor,
    Centro,
    Mayor,
}
use Lado::*;

struct Mancha {
    h: Lado,
    v: Lado,
    ancho: f32,
    alto: f32,
    margen: [f32; 4], // izq, arriba, der, abajo
    dx: f64,
    dy: f64,
    s: f64,
}

macro_rules! m {
    ($h:ident, $v:ident, $w:expr, $a:expr, $m:expr, $dx:expr, $dy:expr, $s:expr) => {
        Mancha { h: $h, v: $v, ancho: $w, alto: $a, margen: $m, dx: $dx, dy: $dy, s: $s }
    };
}

static APP: [Mancha; 3] = [
    m!(Menor, Menor, 820.0, 600.0, [-240.0, -220.0, 0.0, 0.0], 140.0, 90.0, 17.0),
    m!(Mayor, Menor, 720.0, 560.0, [0.0, -120.0, -260.0, 0.0], -120.0, 130.0, 21.0),
    m!(Centro, Mayor, 900.0, 560.0, [0.0, 0.0, 0.0, -300.0], 110.0, -100.0, 26.0),
];

static COMPLETA: [Mancha; 4] = [
    m!(Menor, Menor, 1000.0, 760.0, [-300.0, -260.0, 0.0, 0.0], 180.0, 120.0, 19.0),
    m!(Mayor, Menor, 900.0, 700.0, [0.0, -200.0, -280.0, 0.0], -160.0, 150.0, 23.0),
    m!(Centro, Mayor, 1100.0, 640.0, [0.0, 0.0, 0.0, -320.0], 150.0, -120.0, 27.0),
    m!(Mayor, Mayor, 760.0, 620.0, [0.0, 0.0, -200.0, -220.0], -130.0, -90.0, 31.0),
];

const FUNDIDO_MS: f64 = 1400.0;
type Color4 = [f32; 4]; // en lineal (así interpola ColorAnimation) y alfa

fn a_lineal(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn a_srgb(c: f32) -> f32 {
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

pub struct Aurora {
    manchas: &'static [Mancha],
    codo: f32, // posición de la parada del medio
    escala: (f64, f64, f64, f64),
    de: Vec<Color4>,
    a: Vec<Color4>,
    fundido: Option<f64>,
    lleva: f64,
    desde: Option<f64>,
    animada: bool,
    ahora: f64,
    mascara: Option<ID2D1Bitmap1>,
    /// La misma, para dar forma a lo guardado.
    forma: Option<ID2D1BitmapBrush1>,
    pincel: Option<ID2D1SolidColorBrush>,
}

impl Aurora {
    /// La de la zona principal (3 manchas).
    pub fn nueva() -> Self {
        Self::con(&APP, 0.45, (0.9, 1.18, 1.12, 0.92))
    }

    /// Las luces de la pantalla completa (4).
    pub fn completa() -> Self {
        Self::con(&COMPLETA, 0.5, (0.88, 1.2, 1.15, 0.9))
    }

    fn con(manchas: &'static [Mancha], codo: f32, escala: (f64, f64, f64, f64)) -> Self {
        let vacio = vec![[1.0, 1.0, 1.0, 0.0]; manchas.len()];
        Aurora { manchas, codo, escala, de: vacio.clone(), a: vacio, fundido: None, lleva: 0.0, desde: None, animada: true, ahora: 0.0, mascara: None, forma: None, pincel: None }
    }

    fn actual(&self, i: usize) -> Color4 {
        let p = self.fundido.map_or(1.0, |t| Curva::SenoSalida.en((self.ahora - t) / FUNDIDO_MS)) as f32;
        std::array::from_fn(|k| self.de[i][k] + (self.a[i][k] - self.de[i][k]) * p)
    }

    /// Colores de la portada (se reparten entre las manchas); alfa 92 en tema oscuro y 58 en claro.
    pub fn colores(&mut self, colores: &[[u8; 3]], alfa: u8, fundido: bool, ahora_ms: f64) {
        if colores.is_empty() {
            return;
        }
        self.ahora = ahora_ms;
        self.de = (0..self.manchas.len()).map(|i| self.actual(i)).collect();
        for (i, a) in self.a.iter_mut().enumerate() {
            let c = colores[i % colores.len()];
            *a = [a_lineal(c[0]), a_lineal(c[1]), a_lineal(c[2]), alfa as f32 / 255.0];
        }
        self.fundido = fundido.then_some(ahora_ms);
    }

    /// Deriva o se queda en pausa donde está (ventana sin ver, redimensionando).
    pub fn corre(&mut self, corre: bool, ahora_ms: f64) {
        self.cuenta(ahora_ms);
        self.desde = corre.then_some(ahora_ms);
    }

    /// Sin animaciones: manchas en su sitio, sin escalar.
    pub fn animada(&mut self, animada: bool) {
        self.animada = animada;
    }

    fn cuenta(&mut self, ahora: f64) {
        self.ahora = ahora;
        if let Some(d) = self.desde {
            self.lleva += ahora - d;
            self.desde = Some(ahora);
        }
    }

    pub fn avanza(&mut self, ahora_ms: f64) -> Option<f64> {
        self.cuenta(ahora_ms);
        if self.fundido.is_some_and(|t| ahora_ms - t >= FUNDIDO_MS) {
            self.fundido = None;
        }
        if self.fundido.is_some() {
            Some(1000.0 / 60.0)
        } else {
            // 20 fotogramas: se mueve a menos de 15 px/s y sin bordes
            (self.animada && self.desde.is_some()).then_some(50.0)
        }
    }

    pub fn suelta(&mut self) {
        self.mascara = None;
        self.forma = None;
        self.pincel = None;
    }

    /// Los colores de las manchas, opacos, si ya no están cambiando.
    pub fn quietos(&self) -> Option<Vec<D2D1_COLOR_F>> {
        self.fundido.is_none().then(|| (0..self.manchas.len()).map(|i| { let c = self.actual(i); D2D1_COLOR_F { r: a_srgb(c[0]), g: a_srgb(c[1]), b: a_srgb(c[2]), a: 1.0 } }).collect())
    }

    /// `rect` es la zona entera; las manchas se salen de ella (quien llama recorta).
    pub fn pinta(&mut self, dc: &ID2D1DeviceContext, rect: D2D_RECT_F) -> Result<()> {
        self.pinta_con(dc, rect, None)
    }

    /// Con `fondos`, cada mancha no pone su color, sino esa imagen (y dónde empieza): lo que se ve de la ventana con ese color
    /// en toda la zona. Mezclar así las imágenes da lo mismo que pintar las manchas y, encima, todo lo demás.
    pub fn pinta_con(&mut self, dc: &ID2D1DeviceContext, rect: D2D_RECT_F, fondos: Option<(&[ID2D1BitmapBrush1], f32, f32)>) -> Result<()> {
        unsafe {
            if self.mascara.is_none() {
                self.mascara = Some(mascara(dc, self.codo)?);
            }
            let antes = transformacion(dc);
            let aa = dc.GetAntialiasMode();
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            let mut r = Ok(());
            for (i, m) in self.manchas.iter().enumerate() {
                let c = self.actual(i);
                if c[3] <= 0.0 {
                    continue;
                }
                let pos = |l: Lado, total: f32, tam: f32, a: f32, b: f32| match l {
                    Menor => a,
                    Centro => a + (total - a - b - tam) / 2.0,
                    Mayor => total - b - tam,
                };
                let x = rect.left + pos(m.h, rect.right - rect.left, m.ancho, m.margen[0], m.margen[2]);
                let y = rect.top + pos(m.v, rect.bottom - rect.top, m.alto, m.margen[1], m.margen[3]);
                let z = caja(x, y, m.ancho, m.alto);
                let mut t = Matrix3x2::identity();
                if self.animada {
                    let v = |de: f64, a: f64, s: f64| (de + (a - de) * vaiven(self.lleva / (s * 1000.0))) as f32;
                    let e = self.escala;
                    let centro = punto(x + m.ancho / 2.0, y + m.alto / 2.0);
                    let escala = Matrix3x2 { M11: v(e.0, e.1, m.s * 1.3), M12: 0.0, M21: 0.0, M22: v(e.2, e.3, m.s * 1.1), M31: 0.0, M32: 0.0 };
                    t = Matrix3x2::translation(-centro.X, -centro.Y) * escala * Matrix3x2::translation(centro.X + v(0.0, m.dx, m.s), centro.Y + v(0.0, m.dy, m.s * 0.77));
                }
                if let Some((f, ox, oy)) = fondos {
                    // lo guardado se queda en su sitio, punto por punto, y solo se mueve la forma de la luz: agrandarlo con ella y
                    // encogerlo a la vez depende de cómo redondee cada tarjeta, y en algunas las letras ondulan
                    let forma = match &self.forma {
                        Some(b) => b.clone(),
                        None => {
                            let pp = D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR };
                            self.forma.insert(dc.CreateBitmapBrush(self.mascara.as_ref().unwrap(), Some(&pp), None)?).clone()
                        }
                    };
                    let k = Matrix3x2 { M11: m.ancho / LADO as f32, M12: 0.0, M21: 0.0, M22: m.alto / LADO as f32, M31: x, M32: y } * t;
                    forma.SetTransform(&k);
                    f[i].SetTransform(&Matrix3x2::translation(ox, oy));
                    f[i].SetOpacity(c[3]);
                    let l = LADO as f32;
                    let g = dc.GetFactory()?.CreateRectangleGeometry(&D2D_RECT_F { left: k.M31, top: k.M32, right: k.M31 + k.M11 * l, bottom: k.M32 + k.M22 * l })?;
                    dc.SetTransform(&antes);
                    dc.FillGeometry(&g, &f[i], &forma);
                    continue;
                }
                dc.SetTransform(&(t * antes));
                let rgb = D2D1_COLOR_F { r: a_srgb(c[0]), g: a_srgb(c[1]), b: a_srgb(c[2]), a: c[3] };
                match tinte(&mut self.pincel, dc, rgb) {
                    Ok(b) => dc.FillOpacityMask(self.mascara.as_ref().unwrap(), &b, Some(&z), None),
                    Err(e) => r = Err(e),
                }
            }
            dc.SetAntialiasMode(aa);
            dc.SetTransform(&antes);
            r
        }
    }
}

/// Alfa relativo de las tres paradas: 1 en el centro, 0,45 en `codo` y 0 en el borde de la elipse.
const LADO: usize = 256;
unsafe fn mascara(dc: &ID2D1DeviceContext, codo: f32) -> Result<ID2D1Bitmap1> {
    const N: usize = LADO;
    let medio = 41.0 / 92.0;
    let mut v = vec![0u8; N * N];
    for (i, p) in v.iter_mut().enumerate() {
        let f = |k: usize| (k as f32 + 0.5) / (N as f32 / 2.0) - 1.0;
        let r = f(i % N).hypot(f(i / N));
        let a = if r <= codo { 1.0 + (medio - 1.0) * r / codo } else { medio * (1.0 - r.min(1.0)) / (1.0 - codo) };
        *p = (a * 255.0).round() as u8;
    }
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        ..Default::default()
    };
    dc.CreateBitmap(D2D_SIZE_U { width: N as u32, height: N as u32 }, Some(v.as_ptr().cast()), N as u32, &props)
}
