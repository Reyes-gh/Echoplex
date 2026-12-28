//! Lo que comparten los dibujos: colores, pinceles y capas pintadas aparte y colocadas a píxel exacto.
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::{Matrix3x2, Vector2};

pub(crate) fn color(r: u8, g: u8, b: u8, a: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: a as f32 / 255.0 }
}

pub(crate) fn caja(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

pub(crate) fn punto(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

pub(crate) fn redonda(r: D2D_RECT_F, rx: f32, ry: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: r, radiusX: rx, radiusY: ry }
}

pub(crate) fn elipse(x: f32, y: f32, rx: f32, ry: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE { point: punto(x, y), radiusX: rx, radiusY: ry }
}

pub(crate) fn transformacion(dc: &ID2D1DeviceContext) -> Matrix3x2 {
    let mut m = Matrix3x2::default();
    unsafe { dc.GetTransform(&mut m) };
    m
}

pub(crate) unsafe fn liso(dc: &ID2D1DeviceContext, c: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
    dc.CreateSolidColorBrush(&c, None)
}

/// Un pincel liso que se crea una vez y solo cambia de color.
pub(crate) unsafe fn tinte(p: &mut Option<ID2D1SolidColorBrush>, dc: &ID2D1DeviceContext, c: D2D1_COLOR_F) -> Result<ID2D1SolidColorBrush> {
    if p.is_none() {
        *p = Some(liso(dc, c)?);
    }
    let b = p.clone().unwrap();
    b.SetColor(&c);
    Ok(b)
}

unsafe fn paradas(dc: &ID2D1DeviceContext, p: &[(f32, D2D1_COLOR_F)]) -> Result<ID2D1GradientStopCollection1> {
    let v: Vec<_> = p.iter().map(|&(position, color)| D2D1_GRADIENT_STOP { position, color }).collect();
    dc.CreateGradientStopCollection(&v, D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_EXTEND_MODE_CLAMP, D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT)
}

pub(crate) unsafe fn lineal(dc: &ID2D1DeviceContext, de: Vector2, a: Vector2, p: &[(f32, D2D1_COLOR_F)]) -> Result<ID2D1LinearGradientBrush> {
    let g = paradas(dc, p)?;
    let rt: &ID2D1RenderTarget = dc;
    rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: de, endPoint: a }, None, &g)
}

pub(crate) unsafe fn radial(dc: &ID2D1DeviceContext, c: Vector2, rx: f32, ry: f32, p: &[(f32, D2D1_COLOR_F)]) -> Result<ID2D1RadialGradientBrush> {
    let g = paradas(dc, p)?;
    let rt: &ID2D1RenderTarget = dc;
    rt.CreateRadialGradientBrush(&D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: c, gradientOriginOffset: punto(0.0, 0.0), radiusX: rx, radiusY: ry }, None, &g)
}

/// Mapa de bits de w×h píxeles pintado en un contexto aparte (no toca el estado del de quien llama).
pub(crate) unsafe fn mapa(dc: &ID2D1DeviceContext, w: f32, h: f32, pinta: impl FnOnce(&ID2D1DeviceContext) -> Result<()>) -> Result<ID2D1Bitmap1> {
    let d2 = dc.GetDevice()?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
    let max = d2.GetMaximumBitmapSize();
    let tam = D2D_SIZE_U { width: (w.ceil() as u32).clamp(1, max), height: (h.ceil() as u32).clamp(1, max) };
    let props = D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
        ..Default::default()
    };
    let b = d2.CreateBitmap(tam, None, 0, &props)?;
    d2.SetTarget(&b);
    d2.BeginDraw();
    d2.Clear(None);
    let r = pinta(&d2);
    let fin = d2.EndDraw(None, None);
    d2.SetTarget(None::<&ID2D1Image>);
    r?;
    fin?;
    Ok(b)
}

/// Dónde cae en la pantalla un punto local: la escala (píxeles por unidad), la parte de píxel en que empieza y la
/// transformación que, desde píxeles de una capa que empieza ahí, la pone en su sitio. Sin giros, cae a píxel exacto.
pub(crate) struct Sitio {
    pub p: f32,
    pub fx: f32,
    pub fy: f32,
    pub m: Matrix3x2,
}

/// `u` = unidades locales por unidad del dibujo; (x, y) = posición local del origen de la capa.
pub(crate) fn sitio(dc: &ID2D1DeviceContext, x: f32, y: f32, u: f32) -> Sitio {
    let t = transformacion(dc);
    let (mut dx, mut dy) = (96.0, 96.0);
    unsafe { dc.GetDpi(&mut dx, &mut dy) };
    let k = dx / 96.0;
    if t.M12 == 0.0 && t.M21 == 0.0 && t.M11 > 0.0 && (t.M11 - t.M22).abs() < 1e-4 {
        let (px, py) = ((x * t.M11 + t.M31) * k, (y * t.M22 + t.M32) * k);
        // a octavos de píxel: así un movimiento mínimo no obliga a rehacer las capas
        let (qx, qy) = ((px * 8.0).round() / 8.0, (py * 8.0).round() / 8.0);
        Sitio { p: u * t.M11 * k, fx: qx - qx.floor(), fy: qy - qy.floor(), m: Matrix3x2::translation(qx.floor(), qy.floor()) * Matrix3x2::scale(1.0 / k, 1.0 / k) }
    } else {
        let e = (t.M11 * t.M11 + t.M12 * t.M12).sqrt().max(0.01) * k;
        let p = u * e;
        Sitio { p, fx: 0.0, fy: 0.0, m: Matrix3x2::scale(u / p, u / p) * Matrix3x2::translation(x, y) * t }
    }
}

/// Dibuja un mapa entero con su esquina en (x, y) del sistema actual.
pub(crate) unsafe fn estampa(dc: &ID2D1DeviceContext, b: &ID2D1Bitmap1, x: f32, y: f32) -> Result<()> {
    let s = b.GetPixelSize();
    let r = caja(x, y, s.width as f32, s.height as f32);
    dc.DrawBitmap(&b.cast::<ID2D1Bitmap>()?, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
    Ok(())
}
