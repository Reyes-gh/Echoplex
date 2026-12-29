//! Pinta lo ya colocado con Direct2D y DirectWrite. Vale para cualquier destino: la ventana (con tarjeta o sin ella) o una imagen.
use crate::{efectos::Efecto, arbol::{Arbol, Id, V}, medir::{Letra, Medidas, Rect, Tam}, valor::{color, cuatro, numero, Color, Cuatro}, xaml::{Atr, Nodo}};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use windows::{core::*, Win32::Graphics::{Direct2D::{Common::*, *}, DirectWrite::*}};
use windows_numerics::{Matrix3x2, Vector2};

pub struct Letras { pub f: IDWriteFactory, formatos: RefCell<HashMap<(Rc<str>, u32, Rc<str>, bool), IDWriteTextFormat>>, medidas: RefCell<crate::rapido::Tabla<u64, Tam>>, /** textos ya dispuestos: volver a pintarlos no cuesta casi nada */ dispuestos: RefCell<crate::rapido::Tabla<u64, IDWriteTextLayout>> }
impl Letras {
    // medir un texto cuesta unas 50 veces más que recordarlo, y al cambiar el tamaño de la ventana casi todos siguen igual
    fn recuerda(&self, que: u8, t: &str, l: &Letra, ancho: f32, f: impl Fn() -> Tam) -> Tam {
        use std::hash::{Hash, Hasher}; let mut h = crate::rapido::Mezcla::default(); (que, t, &l.fuente, l.tam.to_bits(), &l.peso, l.cursiva, l.linea.map(|x| (x.0.to_bits(), x.1)), ancho.to_bits()).hash(&mut h); let k = h.finish();
        if let Some(t) = self.medidas.borrow().get(&k) { return *t; }
        let v = f(); let mut m = self.medidas.borrow_mut(); if m.len() > 8192 { m.clear(); } m.insert(k, v); v
    }
    pub fn nuevas() -> Result<Letras> { Ok(Letras { f: unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? }, formatos: Default::default(), medidas: Default::default(), dispuestos: Default::default() }) }

    /// Las letras con el mismo cuerpo que las de WPF (gamma y contraste medidos contra una ventana suya) y el ClearType que tenga puesto Windows.
    pub fn como_wpf(&self, d: &ID2D1RenderTarget) -> Result<()> { unsafe {
        let s = self.f.CreateRenderingParams()?; let p = self.f.CreateCustomRenderingParams(2.1, 0.9, s.GetClearTypeLevel(), s.GetPixelGeometry(), DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC)?;
        d.SetTextRenderingParams(&p); d.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_DEFAULT); Ok(())
    } }

    fn formato(&self, l: &Letra) -> Result<IDWriteTextFormat> {
        let k = (l.fuente.clone(), l.tam.to_bits(), l.peso.clone(), l.cursiva);
        if let Some(f) = self.formatos.borrow().get(&k) { return Ok(f.clone()); }
        let peso = match &*l.peso { "Light" => 300, "SemiLight" => 350, "Medium" => 500, "SemiBold" => 600, "Bold" => 700, "Black" => 900, _ => 400 };
        let f = unsafe {
            // la primera fuente de la lista que haya en este Windows (en Windows 10 no están las «Variable» ni «Fluent»)
            let mut todas = None; self.f.GetSystemFontCollection(&mut todas, false)?; let mut elegida = HSTRING::from("Segoe UI");
            if let Some(t) = todas { for n in l.fuente.split(',') { let (mut i, mut hay) = (0, BOOL(0)); let n = HSTRING::from(n.trim()); if t.FindFamilyName(&n, &mut i, &mut hay).is_ok() && hay.as_bool() { elegida = n; break; } } }
            self.f.CreateTextFormat(&elegida, None, DWRITE_FONT_WEIGHT(peso), if l.cursiva { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL }, DWRITE_FONT_STRETCH_NORMAL, l.tam.max(1.0), w!("es-es"))?
        };
        self.formatos.borrow_mut().insert(k, f.clone()); Ok(f)
    }
    pub fn dispone(&self, t: &str, l: &Letra, ancho: f32, alto: f32, parte: bool) -> Result<IDWriteTextLayout> { unsafe {
        let u: Vec<u16> = t.encode_utf16().collect(); let d = self.f.CreateTextLayout(&u, &self.formato(l)?, if ancho.is_finite() { ancho } else { 1e6 }, alto)?;
        d.SetWordWrapping(if parte { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP })?;
        if let Some((h, bloque)) = l.linea {
            // por defecto, el hueco de más va debajo y nunca se aprietan; con `BlockLineHeight`, el alto justo y la línea base en proporción
            let mut m = [DWRITE_LINE_METRICS::default()]; let mut n = 0; self.f.CreateTextLayout(&[120], &self.formato(l)?, 1e6, 1e6)?.GetLineMetrics(Some(&mut m), &mut n)?; let (alto, base) = (m[0].height, m[0].baseline);
            if bloque { d.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, h, h * base / alto)?; } else if h > alto { d.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, h, base)?; }
        } Ok(d)
    } }
}
impl Letras {
    /// Pone a cada trozo su letra.
    pub fn viste(&self, d: &IDWriteTextLayout, l: &Letra, tr: &[(u32, u32, Letra, Id)]) -> Result<()> { unsafe {
        for (a, n, q, _) in tr { let r = DWRITE_TEXT_RANGE { startPosition: *a, length: *n }; if q.tam != l.tam { d.SetFontSize(q.tam, r)?; } if q.peso != l.peso || q.cursiva != l.cursiva || q.fuente != l.fuente { let f = self.formato(q)?; d.SetFontWeight(f.GetFontWeight(), r)?; d.SetFontStyle(f.GetFontStyle(), r)?; let mut n = vec![0u16; f.GetFontFamilyNameLength() as usize + 1]; f.GetFontFamilyName(&mut n)?; d.SetFontFamilyName(PCWSTR(n.as_ptr()), r)?; } } Ok(())
    } }
}
impl Medidas for Letras {
    fn trozos(&self, t: &str, l: &Letra, tr: &[(u32, u32, Letra, Id)], ancho: f32) -> Tam {
        let mide = || -> Result<Tam> { let d = self.dispone(t, l, ancho, 1e6, ancho.is_finite())?; self.viste(&d, l, tr)?; let mut m = DWRITE_TEXT_METRICS::default(); unsafe { d.GetMetrics(&mut m)? }; Ok(Tam { w: m.widthIncludingTrailingWhitespace, h: m.height }) }; mide().unwrap_or_default()
    }
    fn cortado(&self, t: &str, l: &Letra, ancho: f32) -> Tam {
        let mide = || -> Result<Tam> { let d = self.dispone(t, l, ancho, 1e6, false)?; let mut m = DWRITE_TEXT_METRICS::default(); unsafe { let s = self.f.CreateEllipsisTrimmingSign(&d)?; d.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &s)?; d.GetMetrics(&mut m)? }; Ok(Tam { w: m.width, h: m.height }) }; self.recuerda(1, t, l, ancho, || mide().unwrap_or_default())
    }
    fn texto(&self, t: &str, l: &Letra, ancho: f32) -> Tam {
        // sin texto, WPF guarda el alto de una línea
        let mide = |t: &str| -> Result<Tam> { let d = self.dispone(t, l, ancho, 1e6, ancho.is_finite())?; let mut m = DWRITE_TEXT_METRICS::default(); unsafe { d.GetMetrics(&mut m)? }; Ok(Tam { w: m.widthIncludingTrailingWhitespace, h: m.height }) };
        self.recuerda(0, t, l, ancho, || if t.is_empty() { Tam { w: 0.0, h: mide("x").unwrap_or_default().h } } else { mide(t).unwrap_or_default() })
    }
}

pub fn col(c: Color, op: f32) -> D2D1_COLOR_F { D2D1_COLOR_F { r: c.r as f32 / 255.0, g: c.g as f32 / 255.0, b: c.b as f32 / 255.0, a: c.a as f32 / 255.0 * op } }
fn rf(r: Rect) -> D2D_RECT_F { D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h } }

pub struct Pintor<'a> { pub a: &'a Arbol, pub cajas: &'a crate::rapido::Cajas, pub letras: &'a Letras, pub d: &'a ID2D1RenderTarget,
    pub imagenes: &'a dyn Imagenes,
    /// Solo hace falta pintar lo que toque aquí.
    pub zona: Rect,
    /// Sombras ya hechas: una igual no se vuelve a calcular.
    pub sombras: &'a Sombras,
    /// Los pinceles lisos de este destino, por color.
    pub pinceles: &'a Pinceles,
    pub propios: &'a RefCell<crate::propios::Propios>,
    /// Las cajas en las que se ha escrito.
    /// Lo de dentro de lo que se mueve entero y borroso.
    pub capas: &'a crate::gestos::Capas,
    pub editores: &'a RefCell<crate::rapido::Tabla<Id, escribir::Editor>> }
#[derive(Default)]
pub struct Cuenco { tema: u32, lisos: crate::rapido::Tabla<(u32, u32), ID2D1Brush>, /** por su nodo: los del tema se piden cientos de veces */ nodos: crate::rapido::Tabla<*const Nodo, ID2D1Brush> }
impl Cuenco { pub fn vacia(&mut self) { self.lisos.clear(); self.nodos.clear(); } }
pub type Pinceles = RefCell<Cuenco>;
pub type Sombras = RefCell<HashMap<(u32, u32, [u32; 4], u32, [u32; 3]), (ID2D1Bitmap1, Rect)>>;
pub trait Imagenes {
    fn natural(&self, v: &V) -> Tam;
    /// La imagen, ya al tamaño en píxeles en que se va a ver.
    fn mapa(&self, d: &ID2D1RenderTarget, v: &V, hueco: Tam, modo: &str, id: Id) -> Option<(ID2D1Bitmap, Tam)>;
    fn entera(&self, d: &ID2D1RenderTarget, v: &V, id: Id) -> Option<ID2D1Bitmap> { self.mapa(d, v, Tam::default(), "", id).map(|x| x.0) }
}

impl Pintor<'_> {
    pub(crate) fn v(&self, id: Id, p: &str) -> V { self.a.nombres.busca(p).map_or(V::Nada, |n| self.a.valor(id, n)) }
    pub(crate) fn num(&self, id: Id, p: &str) -> Option<f32> { self.v(id, p).num().map(|n| n as f32) }
    fn atr(&self, id: Id, n: &Nodo, p: &str) -> Option<V> { self.a.atr_de(id, n, p) }

    pub(crate) fn pincel(&self, id: Id, v: &V, r: Rect) -> Option<ID2D1Brush> { unsafe {
        match v {
            V::Txt(t) => { let c = color(t)?; if c.a == 0 { return None; } self.liso(c, 1.0) }
            V::Nodo(n) => {
                let op = self.atr(id, n, "Opacity").and_then(|v| v.num()).unwrap_or(1.0) as f32;
                match self.a.nombres.texto(n.tipo) {
                    "SolidColorBrush" => { { let mut p = self.pinceles.borrow_mut(); if p.tema != self.a.tema { p.vacia(); p.tema = self.a.tema; } if let Some(b) = p.nodos.get(&Rc::as_ptr(n)) { return Some(b.clone()); } } let c = match self.atr(id, n, "Color")? { V::Nodo(c) => color(c.texto.as_deref()?)?, v => color(&v.texto())? }; let b = self.liso(c, op)?; self.pinceles.borrow_mut().nodos.insert(Rc::as_ptr(n), b.clone()); Some(b) }
                    "LinearGradientBrush" => {
                        let punto = |p: &str, x: f32, y: f32| { let t = self.atr(id, n, p).map(|v| v.texto()); let v: Vec<f32> = t.iter().flat_map(|t| t.split(',').filter_map(numero)).collect(); let (x, y) = if v.len() == 2 { (v[0], v[1]) } else { (x, y) }; Vector2 { X: r.x + x * r.w, Y: r.y + y * r.h } };
                        let g = self.d.CreateGradientStopCollection(&self.paradas(id, n, op), D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
                        self.d.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: punto("StartPoint", 0.0, 0.0), endPoint: punto("EndPoint", 1.0, 1.0) }, None, &g).ok()?.cast().ok()
                    }
                    "RadialGradientBrush" => {
                        let k = |p: &str, si_no: f32| self.atr(id, n, p).and_then(|v| v.num()).map_or(si_no, |v| v as f32); let punto = |p: &str| { let t = self.atr(id, n, p).map(|v| v.texto()); let v: Vec<f32> = t.iter().flat_map(|t| t.split(',').filter_map(numero)).collect(); if v.len() == 2 { (v[0], v[1]) } else { (0.5, 0.5) } };
                        let g = self.d.CreateGradientStopCollection(&self.paradas(id, n, op), D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?; let (c, o) = (punto("Center"), punto("GradientOrigin"));
                        self.d.CreateRadialGradientBrush(&D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: Vector2 { X: r.x + c.0 * r.w, Y: r.y + c.1 * r.h }, gradientOriginOffset: Vector2 { X: (o.0 - c.0) * r.w, Y: (o.1 - c.1) * r.h }, radiusX: k("RadiusX", 0.5) * r.w, radiusY: k("RadiusY", 0.5) * r.h }, None, &g).ok()?.cast().ok()
                    }
                    "ImageBrush" => {
                        let v = self.atr(id, n, "ImageSource")?; let modo = self.atr(id, n, "Stretch").map_or("Fill".into(), |v| v.texto()); let k = self.escala(); let zoom = if let Some(V::Nodo(g)) = self.atr(id, n, "RelativeTransform") { Some(self.a.matriz(id, &g)) } else { None }; let pide = |k: f32| self.imagenes.mapa(self.d, &v, Tam { w: r.w * k, h: r.h * k }, &modo, id);
                        // agrandada, con más puntos; mientras llega, la que haya
                        let (b, t) = zoom.filter(|z| z.M11 > 1.001).and_then(|z| pide(k * z.M11.max(1.12))).or_else(|| pide(k))?; let t = crate::medir::ajusta(t, Tam { w: r.w, h: r.h }, &modo);
                        let q = b.GetSize(); let mut m = Matrix3x2::scale(t.w / q.width, t.h / q.height) * Matrix3x2::translation(r.x + (r.w - t.w) / 2.0, r.y + (r.h - t.h) / 2.0);
                        // en partes del cuadro: el zoom lento de las tarjetas
                        if let Some(z) = zoom { let x = Matrix3x2::scale(r.w, r.h) * Matrix3x2::translation(r.x, r.y); if let Some(a) = crate::efectos::al_reves(&x) { m = m * a * z * x; } }
                        self.d.CreateBitmapBrush(&b, None, Some(&D2D1_BRUSH_PROPERTIES { opacity: op, transform: m })).ok()?.cast().ok()
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    } }

    fn liso(&self, c: Color, op: f32) -> Option<ID2D1Brush> { let k = (u32::from_be_bytes([c.r, c.g, c.b, c.a]), op.to_bits()); if let Some(b) = self.pinceles.borrow().lisos.get(&k) { return Some(b.clone()); } let b: ID2D1Brush = unsafe { self.d.CreateSolidColorBrush(&col(c, op), None).ok()?.cast().ok()? }; let mut p = self.pinceles.borrow_mut(); if p.lisos.len() > 256 { p.vacia(); } p.lisos.insert(k, b.clone()); Some(b) }

    fn paradas(&self, id: Id, n: &Nodo, op: f32) -> Vec<D2D1_GRADIENT_STOP> {
        let hijos: Vec<Rc<Nodo>> = match self.a.nombres.busca("GradientStops").and_then(|k| n.atr(k)) { Some(Atr::Nodos(v)) => v.to_vec(), _ => n.hijos.clone() };
        hijos.iter().filter_map(|s| Some(D2D1_GRADIENT_STOP { position: self.atr(id, s, "Offset")?.num()? as f32, color: col(color(&self.atr(id, s, "Color")?.texto())?, op) })).collect()
    }

    pub fn pinta(&self, id: Id) -> Result<()> { unsafe {
        // lo de una ventanita se pinta en la suya
        if self.a.es(id, "Popup") { return Ok(()); }
        // nada de esta rama cae aquí (con algo de margen: hay letras que se salen un poco de su sitio)
        let q = self.a.ocupa(self.cajas, id); if q.vacio() || (Rect { x: q.x - 8.0, y: q.y - 8.0, w: q.w + 16.0, h: q.h + 16.0 }).corta(self.zona).vacio() { return Ok(()); }
        if !matches!(&*self.a.valor(id, self.a.n.visibility).texto(), "" | "Visible") { return Ok(()); }
        let Some(c) = self.cajas.get(&id) else { return Ok(()) }; let r = c.sitio; let op = self.num(id, "Opacity").unwrap_or(1.0).min(1.0);
        let e = self.a.e(id); e.pintada.set((!e.animado.is_empty()).then(|| self.a.huella(self.cajas, id)));
        if op <= 0.0 { return Ok(()); }
        let gira = self.a.gira(id, r); let mut antes = Matrix3x2::default(); let mut zona = self.zona;
        if let Some(m) = gira { let Some(q) = crate::efectos::al_reves(&m) else { return Ok(()) }; self.d.GetTransform(&mut antes); self.d.SetTransform(&(m * antes)); zona = crate::efectos::envuelve(&q, zona); }
        let p = Pintor { zona, ..*self }; let res = match self.a.efecto(id) { Some(e) => p.con_efecto(id, r, c.corta, op, e), None => p.con_capas(id, r, c.corta, op) };
        if gira.is_some() { self.d.SetTransform(&antes); } res
    } }

    fn con_capas(&self, id: Id, r: Rect, corta: Option<Rect>, op: f32) -> Result<()> { unsafe {
        let recorta = self.a.recorta(id); if recorta && r.corta(self.zona).vacio() { return Ok(()); }
        let mascara = match self.v(id, "OpacityMask") { V::Nada => None, m => match self.pincel(id, &m, r) { None => return Ok(()), p => p } }; let capa = op < 1.0 || mascara.is_some();
        if capa { let p = D2D1_LAYER_PARAMETERS { contentBounds: rf(self.zona), maskTransform: Matrix3x2::identity(), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, opacity: op, opacityBrush: std::mem::ManuallyDrop::new(mascara), ..Default::default() }; self.d.PushLayer(&p, None); drop(std::mem::ManuallyDrop::into_inner(p.opacityBrush)); }
        if let Some(s) = corta { self.d.PushAxisAlignedClip(&rf(s), D2D1_ANTIALIAS_MODE_ALIASED); }
        if recorta { self.d.PushAxisAlignedClip(&rf(r), D2D1_ANTIALIAS_MODE_ALIASED); }
        // si lo que toca pintar no llega a las esquinas, basta el recorte recto
        let z = self.zona.corta(r); let esq = self.a.redondeado(id).filter(|e| !(z.x >= r.x + e && z.x + z.w <= r.x + r.w - e || z.y >= r.y + e && z.y + z.h <= r.y + r.h - e)); let forma = match esq { Some(e) => Some(self.redondo(r, Cuatro(e, e, e, e))?), None => None };
        if let Some(g) = &forma { let p = D2D1_LAYER_PARAMETERS { contentBounds: rf(z), geometricMask: std::mem::ManuallyDrop::new(Some(g.cast()?)), maskTransform: Matrix3x2::identity(), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, opacity: 1.0, ..Default::default() }; self.d.PushLayer(&p, None); drop(std::mem::ManuallyDrop::into_inner(p.geometricMask)); }
        let hecho = self.dentro(id, r); if forma.is_some() { self.d.PopLayer(); }
        if recorta { self.d.PopAxisAlignedClip(); } if corta.is_some() { self.d.PopAxisAlignedClip(); } if capa { self.d.PopLayer(); } hecho
    } }
    fn dentro(&self, id: Id, r: Rect) -> Result<()> {
        if !r.corta(self.zona).vacio() { self.uno(id, self.a.nombres.texto(self.a.e(id).nodo.tipo), r)?; }
        if self.a.redondeado(id).is_some() && self.fondo_quieto(id, r)? { return Ok(()); }
        // los que piden ir encima (`Panel.ZIndex`), después
        let z = |h: &Id| self.a.nombres.busca("Panel.ZIndex").and_then(|n| self.a.e(*h).nodo.atr(n)).map_or(0, |a| self.a.interpreta(*h, a).num().unwrap_or(0.0) as i32);
        let hijos = &self.a.e(id).hijos; if hijos.iter().any(|h| z(h) != 0) { let mut o = hijos.clone(); o.sort_by_key(z); for h in &o[self.tapados(id, &o)..] { self.pinta(*h)?; } } else { for h in &hijos[self.tapados(id, hijos)..] { self.pinta(*h)?; } } Ok(())
    }

    // ---------- sombras y desenfoques ----------

    /// Pinta algo aparte, en una imagen transparente del tamaño de `r` (`k`: píxeles por unidad).
    pub(crate) fn aparte(&self, dc: &ID2D1DeviceContext, r: Rect, k: f32, f: &dyn Fn(&Pintor) -> Result<()>) -> Result<ID2D1Bitmap1> { unsafe {
        let d2 = dc.GetDevice()?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?; let dpi = 96.0 * k; let px = |v: f32| (v * k).ceil().max(1.0) as u32;
        let b = d2.CreateBitmap(D2D_SIZE_U { width: px(r.w), height: px(r.h) }, None, 0, &D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: dpi, dpiY: dpi, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET, ..Default::default() })?;
        d2.SetDpi(dpi, dpi); d2.SetTarget(&b); d2.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE); d2.BeginDraw(); d2.Clear(None); d2.SetTransform(&Matrix3x2::translation(-r.x, -r.y));
        let d: ID2D1RenderTarget = d2.cast()?; let otros = Default::default(); let res = f(&Pintor { d: &d, zona: r, pinceles: &otros, ..*self }); d2.EndDraw(None, None)?; res?; Ok(b)
    } }
    pub(crate) fn borra(&self, dc: &ID2D1DeviceContext, b: &ID2D1Bitmap1, radio: f32) -> Result<ID2D1Effect> { unsafe {
        // el radio de WPF son tres desviaciones
        let e = dc.CreateEffect(&CLSID_D2D1GaussianBlur)?; e.SetInput(0, b, true); e.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(radio / 3.0).to_ne_bytes())?; Ok(e)
    } }
    /// Un hueco para una foto que no hay: no se ve nada, así que tampoco da sombra.
    fn sin_foto(&self, id: Id) -> bool { matches!(self.v(id, "Background"), V::Nodo(n) if self.a.nombres.texto(n.tipo) == "ImageBrush" && self.atr(id, &n, "ImageSource").is_none_or(|v| v.vacio())) && self.a.e(id).hijos.is_empty() && self.v(id, "BorderBrush").vacio() }
    fn guarda_capa(&self, id: Id) -> bool { use crate::{anima::{Canal, Mov}, propios::{Propio, Que}}; let Some(c) = self.cajas.get(&id) else { return false }; let q = self.a.huella_dentro(self.cajas, id); self.a.animado(id, &Canal::Mov(Mov::Borroso)).is_some() && q.w * q.h <= 3.0 * c.sitio.w * c.sitio.h && !matches!(self.propios.borrow().cosas.get(&id), Some(Propio { que: Que::Foto(_), .. })) }
    /// Cuántos de esos hijos no se ven por tener delante a `Arbol::delante`, del todo opaco y tapando la zona.
    fn tapados(&self, id: Id, hijos: &[Id]) -> usize {
        let Some(d) = self.a.delante.filter(|d| self.a.vale(*d) && self.a.e(*d).padre == Some(id)) else { return 0 };
        let Some(i) = hijos.iter().position(|h| *h == d) else { return 0 }; let Some(r) = self.cajas.get(&d).map(|c| c.sitio) else { return 0 }; let z = self.zona;
        let liso = { let f = self.v(d, "Background").texto().to_string(); f.starts_with('#') && (f.len() == 7 || f.len() == 9 && f[1..3].eq_ignore_ascii_case("FF")) };
        let tapa = liso && self.a.visible(d) && self.a.base_o_animada(d) >= 1.0 && self.a.gira(d, r).is_none() && self.a.efecto(d).is_none() && r.x <= z.x && r.y <= z.y && r.x + r.w >= z.x + z.w && r.y + r.h >= z.y + z.h;
        if tapa { i } else { 0 }
    }
    /// Los hijos de esa misma capa que ahora no se ven por estar detrás: lo que se mueva dentro no hay que repintarlo.
    pub(crate) fn detras(&self) -> Vec<Id> { let Some(p) = self.a.tapando().and_then(|d| self.a.e(d).padre) else { return vec![] }; let h = &self.a.e(p).hijos; h[..self.tapados(p, h)].to_vec() }
    /// La tarjeta de lo que suena: todo menos lo último (el texto y el vinilo, que gira) es un fondo caro que casi nunca cambia. Se
    /// pinta una vez aparte. `false`: ahora se está moviendo, hay que pintarlo como siempre.
    fn fondo_quieto(&self, id: Id, r: Rect) -> Result<bool> { unsafe {
        let hijos = &self.a.e(id).hijos; let Some((ultimo, fondo)) = hijos.split_last() else { return Ok(false) }; if fondo.is_empty() { return Ok(false); }
        // lo de dentro cuenta: el texto cambia cada poco, el fondo no
        let mueve = |h: Id| self.a.e(h).dentro.get(); let que = (self.a.traza(), fondo.iter().fold(0u32, |n, h| n.wrapping_mul(31).wrapping_add(mueve(*h))), fondo.len() as u32);
        let se_mueve = self.propios.borrow().cosas.iter().any(|(i, p)| p.toca.is_some() && self.a.vale(*i) && fondo.iter().any(|h| self.a.dentro(*i, *h))); if se_mueve { return Ok(false); }
        let hay = self.propios.borrow().halos.get(&id).filter(|h| h.0 == que).map(|h| (h.1.clone(), h.2));
        let (b, q) = if let Some(x) = hay { x } else {
            let dc: ID2D1DeviceContext = self.d.cast()?; let k = self.escala(); let (x, y) = ((r.x * k).floor() / k, (r.y * k).floor() / k); let q = Rect { x, y, w: ((r.x + r.w - x) * k).ceil() / k, h: ((r.y + r.h - y) * k).ceil() / k };
            let b = self.aparte(&dc, q, k, &|p| { for h in fondo { p.pinta(*h)?; } Ok(()) })?;
            // al pintarlo puede haber empezado a moverse (una portada que se funde con otra): esa imagen no vale
            let se_mueve = self.propios.borrow().cosas.iter().any(|(i, p)| (p.toca.is_some() || p.falta) && self.a.vale(*i) && fondo.iter().any(|h| self.a.dentro(*i, *h)));
            if !se_mueve { self.propios.borrow_mut().halos.insert(id, (que, b.clone(), q)); } (b, q) };
        self.d.DrawBitmap(&b.cast::<ID2D1Bitmap>()?, Some(&rf(q)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
        self.pinta(*ultimo)?; Ok(true)
    } }
    /// Vale la pena guardar su desenfoque: es pequeño, no se está desenfocando y dentro no hay nada que se dibuje solo.
    fn halo(&self, id: Id) -> bool {
        let q = self.a.huella_dentro(self.cajas, id); if q.w * q.h > 60_000.0 || self.a.animado(id, &crate::anima::Canal::Mov(crate::anima::Mov::Borroso)).is_some() { return false; }
        !self.propios.borrow().cosas.keys().any(|i| { let mut a = self.a.vale(*i).then_some(*i); while let Some(x) = a { if x == id { return true; } a = self.a.e(x).padre; } false })
    }
    fn escala(&self) -> f32 { let (mut x, mut y) = (96.0, 96.0); unsafe { self.d.GetDpi(&mut x, &mut y) }; x / 96.0 }

    fn con_efecto(&self, id: Id, r: Rect, corta: Option<Rect>, op: f32, e: Efecto) -> Result<()> { unsafe {
        let todo = e.crece(r); if todo.corta(self.zona).vacio() && self.a.e(id).hijos.is_empty() { return Ok(()); }
        let dc: ID2D1DeviceContext = self.d.cast()?; let k = self.escala(); let entero = |r: Rect| { let (x, y) = ((r.x * k).floor() / k, (r.y * k).floor() / k); Rect { x, y, w: ((r.x + r.w - x) * k).ceil() / k, h: ((r.y + r.h - y) * k).ceil() / k } };
        match e {
            // animado: lo de dentro se pinta una vez y luego solo se emborrona y se mueve
            Efecto::Borroso(radio) if self.guarda_capa(id) => {
                let flojo = crate::gestos::SIN_TARJETA.load(std::sync::atomic::Ordering::Relaxed); let mut mitad = match (radio * k, flojo) { (r, false) if r <= 10.0 => 1.0, (r, false) if r > 24.0 => 4.0, (r, true) if r > 10.0 => 4.0, _ => 2.0 }; let hay = self.capas.borrow().get(&id).filter(|c| c.mitad <= mitad).map(|c| (c.mapa.clone(), c.sitio, c.mitad));
                let (b, q) = if let Some((b, q, m)) = hay { mitad = m; (b, q) } else { let q = entero(self.a.huella_dentro(self.cajas, id)); if q.vacio() { return Ok(()); } let b = self.aparte(&dc, q, k / mitad, &|p| p.con_capas(id, r, corta, 1.0))?; self.capas.borrow_mut().insert(id, crate::gestos::Capa { mapa: b.clone(), sitio: q, mitad }); (b, q) };
                let f = self.borra(&dc, &b, radio / mitad)?; f.SetValue(D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &D2D1_GAUSSIANBLUR_OPTIMIZATION_SPEED.0.to_ne_bytes())?;
                // la opacidad, en el mismo paso: una capa del tamaño de la ventana cuesta mucho más
                let f = if op < 1.0 { let o = dc.CreateEffect(&CLSID_D2D1ColorMatrix)?; o.SetInput(0, &f.GetOutput()?, true); let m: Vec<u8> = (0..20).map(|i| if i < 16 && i % 5 == 0 { op } else { 0.0f32 }).flat_map(|v| v.to_ne_bytes()).collect(); o.SetValue(D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, &m)?; o.SetValue(D2D1_COLORMATRIX_PROP_ALPHA_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &D2D1_COLORMATRIX_ALPHA_MODE_STRAIGHT.0.to_ne_bytes())?; o } else { f };
                let mut m = Matrix3x2::default(); dc.GetTransform(&mut m); dc.SetTransform(&(Matrix3x2::scale(mitad, mitad) * Matrix3x2::translation(q.x, q.y) * m)); dc.DrawImage(&f.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER); dc.SetTransform(&m); Ok(())
            }
            // pequeño y quieto por dentro (aunque él gire o se mueva): se emborrona una vez
            Efecto::Borroso(radio) if self.halo(id) => {
                let que = (self.a.traza(), self.a.e(id).dentro.get(), radio.to_bits()); let hay = self.propios.borrow().halos.get(&id).filter(|h| h.0 == que).map(|h| (h.1.clone(), h.2));
                let (b, q) = if let Some(x) = hay { x } else {
                    let q = entero(self.a.huella_dentro(self.cajas, id)); if q.vacio() { return Ok(()); } let mitad = if radio * k > 10.0 { 2.0 } else { 1.0 }; let b = self.aparte(&dc, q, k / mitad, &|p| p.con_capas(id, r, corta, 1.0))?; let f = self.borra(&dc, &b, radio / mitad)?;
                    let m = radio.ceil() + 1.0; let g = entero(Rect { x: q.x - m, y: q.y - m, w: q.w + 2.0 * m, h: q.h + 2.0 * m });
                    let b = self.aparte(&dc, g, k, &|p| { let c: ID2D1DeviceContext = p.d.cast()?; let mut t = Matrix3x2::default(); c.GetTransform(&mut t); c.SetTransform(&(Matrix3x2::scale(mitad, mitad) * Matrix3x2::translation(q.x, q.y) * t)); c.DrawImage(&f.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER); c.SetTransform(&t); Ok(()) })?;
                    self.propios.borrow_mut().halos.insert(id, (que, b.clone(), g)); (b, g) };
                self.d.DrawBitmap(&b.cast::<ID2D1Bitmap>()?, Some(&rf(q)), op, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); Ok(())
            }
            Efecto::Borroso(radio) => {
                // solo lo que se ve y lo que le llega de alrededor; muy borroso, a mitad de resolución: no se nota y cuesta la cuarta parte
                let m = radio.ceil() + 1.0; let ve = Rect { x: self.zona.x - m, y: self.zona.y - m, w: self.zona.w + 2.0 * m, h: self.zona.h + 2.0 * m }; let q = entero(self.a.huella_dentro(self.cajas, id).corta(ve)); if q.vacio() { return Ok(()); }
                // (los efectos cuentan píxeles de la imagen, no sus ppp: por eso se escala aquí)
                let mitad = if radio * k > 10.0 { 2.0 } else { 1.0 }; let b = self.aparte(&dc, q, k / mitad, &|p| p.con_capas(id, r, corta, op))?; let f = self.borra(&dc, &b, radio / mitad)?;
                let mut m = Matrix3x2::default(); dc.GetTransform(&mut m); dc.SetTransform(&(Matrix3x2::scale(mitad, mitad) * Matrix3x2::translation(q.x, q.y) * m)); dc.DrawImage(&f.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER); dc.SetTransform(&m); Ok(())
            }
            Efecto::Sombra { radio, x, y, op: fuerza } => {
                if !todo.corta(self.zona).vacio() && !self.sin_foto(id) {
                    let esq = cuatro(&self.v(id, "CornerRadius").texto()).unwrap_or_default(); let forma = matches!(self.a.nombres.texto(self.a.e(id).nodo.tipo), "Border" | "Ellipse") && (self.a.nombres.texto(self.a.e(id).nodo.tipo) == "Ellipse" || !matches!(self.v(id, "Background"), V::Nada)); let clave = ((r.w * k).round() as u32, (r.h * k).round() as u32, [esq.0, esq.1, esq.2, esq.3].map(f32::to_bits), if forma { self.a.e(id).nodo.tipo.0 as u32 } else { u32::MAX - id.0 }, [radio.to_bits(), fuerza.to_bits(), k.to_bits()]);
                    let hay = if forma { self.sombras.borrow().get(&clave).cloned() } else { None }; let (b, q) = if let Some(x) = hay { x } else {
                        // la sombra solo depende de la forma, no de lo que haya dentro
                        let m = radio.ceil() + 1.0; let base = Rect { x: 0.0, y: 0.0, w: r.w, h: r.h }; let q = entero(Rect { x: -m, y: -m, w: r.w + 2.0 * m, h: r.h + 2.0 * m });
                        let silueta = self.aparte(&dc, q, k, &|p| if forma { let b = p.d.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, None)?; if p.a.nombres.texto(p.a.e(id).nodo.tipo) == "Ellipse" { p.d.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: r.w / 2.0, Y: r.h / 2.0 }, radiusX: r.w / 2.0, radiusY: r.h / 2.0 }, &b); } else { p.d.FillGeometry(&p.redondo(base, esq)?, &b, None); } Ok(()) } else { p.d.SetTransform(&Matrix3x2::translation(-q.x - r.x, -q.y - r.y)); Pintor { zona: Rect { x: r.x - m, y: r.y - m, w: q.w, h: q.h }, ..*p }.con_capas(id, r, corta, 1.0) })?;
                        let f = dc.CreateEffect(&CLSID_D2D1Shadow)?; f.SetInput(0, &silueta, true); f.SetValue(D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(radio / 3.0).to_ne_bytes())?; let color: Vec<u8> = [0.0f32, 0.0, 0.0, fuerza].iter().flat_map(|v| v.to_ne_bytes()).collect(); f.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &color)?;
                        let b = self.aparte(&dc, q, k, &|p| { let c: ID2D1DeviceContext = p.d.cast()?; c.DrawImage(&f.GetOutput()?, Some(&Vector2 { X: q.x, Y: q.y }), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER); Ok(()) })?;
                        let mut s = self.sombras.borrow_mut(); if s.len() > 64 { s.clear(); } if forma { s.insert(clave, (b.clone(), q)); } (b, q) };
                    self.d.DrawBitmap(&b.cast::<ID2D1Bitmap>()?, Some(&rf(Rect { x: r.x + q.x + x, y: r.y + q.y + y, ..q })), op, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                }
                self.con_capas(id, r, corta, op)
            }
        }
    } }

    fn uno(&self, id: Id, tipo: &str, r: Rect) -> Result<()> { unsafe {
        if matches!(tipo, "Image" | "Canvas") && self.foto(id, r) { return Ok(()); }
        match tipo {
            "Border" => {
                let borde = self.pincel(id, &self.v(id, "BorderBrush"), r);
                let g = cuatro(&self.v(id, "BorderThickness").texto()).unwrap_or_default(); let e = cuatro(&self.v(id, "CornerRadius").texto()).unwrap_or_default();
                let dentro = Rect { x: r.x + g.0, y: r.y + g.1, w: (r.w - g.0 - g.2).max(0.0), h: (r.h - g.1 - g.3).max(0.0) };
                // el fondo se encaja en lo de dentro del borde
                let fondo = self.pincel(id, &self.v(id, "Background"), dentro);
                if e == Cuatro::default() {
                    // sin esquinas: rayas y un fondo, sin crear ninguna forma
                    if let (Some(b), true) = (&borde, g != Cuatro::default()) { for q in [(r.x, r.y, r.w, g.1), (r.x, r.y + r.h - g.3, r.w, g.3), (r.x, r.y + g.1, g.0, r.h - g.1 - g.3), (r.x + r.w - g.2, r.y + g.1, g.2, r.h - g.1 - g.3)] { if q.2 > 0.0 && q.3 > 0.0 { self.d.FillRectangle(&rf(Rect { x: q.0, y: q.1, w: q.2, h: q.3 }), b); } } }
                    if let Some(b) = fondo { self.d.FillRectangle(&rf(dentro), &b); } return Ok(());
                }
                // las cuatro iguales y el borde también: lo dibuja Direct2D de una vez
                if e.0 == e.1 && e.1 == e.2 && e.2 == e.3 && g.0 == g.1 && g.1 == g.2 && g.2 == g.3 && e.0 >= g.0 / 2.0 && 2.0 * e.0 <= dentro.w.min(dentro.h) {
                    if let Some(b) = fondo { let q = (e.0 - g.0 / 2.0).max(0.0); self.d.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(dentro), radiusX: q, radiusY: q }, &b); }
                    if let (Some(b), true) = (&borde, g.0 > 0.0) { let m = g.0 / 2.0; self.d.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(Rect { x: r.x + m, y: r.y + m, w: r.w - g.0, h: r.h - g.0 }), radiusX: e.0, radiusY: e.0 }, b, g.0, None); } return Ok(());
                }
                let menos = |a: f32, b: f32, c: f32| (a - (b + c) / 4.0).max(0.0);
                if let (Some(b), true) = (&borde, g != Cuatro::default()) { let f = self.marco(r, dentro, Cuatro(e.0 + (g.0 + g.1) / 4.0, e.1 + (g.1 + g.2) / 4.0, e.2 + (g.2 + g.3) / 4.0, e.3 + (g.3 + g.0) / 4.0), Cuatro(menos(e.0, g.0, g.1), menos(e.1, g.1, g.2), menos(e.2, g.2, g.3), menos(e.3, g.3, g.0)))?; self.d.FillGeometry(&f, b, None); }
                if let Some(b) = fondo { { let f = self.redondo(dentro, Cuatro(menos(e.0, g.0, g.1), menos(e.1, g.1, g.2), menos(e.2, g.2, g.3), menos(e.3, g.3, g.0)))?; self.d.FillGeometry(&f, &b, None); } }
            }
            "Rectangle" | "Ellipse" => {
                let (rx, ry) = if tipo == "Ellipse" { (r.w / 2.0, r.h / 2.0) } else { let x = self.num(id, "RadiusX").unwrap_or(0.0); (x, self.num(id, "RadiusY").unwrap_or(x)) };
                let g = if matches!(self.v(id, "Stroke"), V::Nada) { 0.0 } else { self.num(id, "StrokeThickness").unwrap_or(1.0) };
                let q = Rect { x: r.x + g / 2.0, y: r.y + g / 2.0, w: (r.w - g).max(0.0), h: (r.h - g).max(0.0) }; let rr = D2D1_ROUNDED_RECT { rect: rf(q), radiusX: rx, radiusY: ry };
                if let Some(b) = self.pincel(id, &self.v(id, "Fill"), r) { if rx == 0.0 { self.d.FillRectangle(&rf(q), &b) } else { self.d.FillRoundedRectangle(&rr, &b) } }
                if g > 0.0 { if let Some(b) = self.pincel(id, &self.v(id, "Stroke"), r) { self.d.DrawRoundedRectangle(&rr, &b, g, None); } }
            }
            "Image" => { let (k, modo) = (self.escala(), self.v(id, "Stretch").texto()); if r.w >= 1.0 && r.h >= 1.0 { if let Some((b, _)) = self.imagenes.mapa(self.d, &self.v(id, "Source"), Tam { w: r.w * k, h: r.h * k }, if modo.is_empty() { "Uniform" } else { &modo }, id) { self.d.DrawBitmap(&b, Some(&rf(r)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); } } }
            "Vinyl" | "BlurredCover" | "EqualizerBars" | "WaveformBar" => self.propio(id, tipo, r)?,
            "TextBoxView" if self.a.e(id).dueno.is_some_and(|d| self.editores.borrow().contains_key(&d)) => {
                let d = self.a.e(id).dueno.unwrap(); let tinta = |p: &str, si_no: V| self.pincel(d, &match self.v(d, p) { V::Nada => si_no, v => v }, r); let letra = self.a.valor(d, self.a.n.foreground); let letra = if let V::Nada = letra { V::from("Black") } else { letra };
                if let (Some(texto), Some(cursor), Some(seleccion)) = (self.pincel(d, &letra, r), tinta("CaretBrush", letra.clone()), tinta("SelectionBrush", V::from("#FF0078D7"))) { if let Some(e) = self.editores.borrow_mut().get_mut(&d) { e.pinta(self.d, (r.x, r.y, r.w, r.h), &escribir::Tinta { texto: &texto, cursor: &cursor, seleccion: &seleccion }, self.propios.borrow().ahora as u64); } }
            }
            "TextBoxView" => { let (t, l) = (self.a.texto(id), self.a.letra(id)); if !t.is_empty() { let de = |p: &str| self.a.e(id).dueno.map_or(V::Nada, |d| self.v(d, p)).texto(); let d = self.letras.dispone(&t, &l, (r.w - 4.0).max(0.0), r.h, &*de("TextWrapping") == "Wrap")?; let lado = match de("TextAlignment") { l if l.is_empty() => de("HorizontalContentAlignment"), l => l }; d.SetTextAlignment(match &*lado { "Center" => DWRITE_TEXT_ALIGNMENT_CENTER, "Right" => DWRITE_TEXT_ALIGNMENT_TRAILING, _ => DWRITE_TEXT_ALIGNMENT_LEADING })?; if let Some(b) = self.pincel(id, &self.a.valor(id, self.a.n.foreground), r) { self.d.DrawTextLayout(Vector2 { X: r.x + 2.0, Y: r.y }, &d, &b, D2D1_DRAW_TEXT_OPTIONS_NONE); } } }
            "Path" | "Line" => {
                let g = self.num(id, "StrokeThickness").unwrap_or(1.0); let f = self.fabrica()?;
                let n = |p| self.num(id, p).unwrap_or(0.0); let geo = crate::trazo::geometria(&f, &if tipo == "Line" { format!("M{},{} L{},{}", n("X1"), n("Y1"), n("X2"), n("Y2")) } else { self.v(id, "Data").texto().to_string() })?;
                let modo = self.v(id, "Stretch").texto(); let m = if tipo == "Path" && !matches!(&*modo, "" | "None") { encaja(geo.GetBounds(None)?, r, &modo, g) } else { Matrix3x2::translation(r.x, r.y) }; let geo = f.CreateTransformedGeometry(&geo, &m)?;
                let punta = |p: &str| match &*self.v(id, p).texto() { "Round" => D2D1_CAP_STYLE_ROUND, "Square" => D2D1_CAP_STYLE_SQUARE, "Triangle" => D2D1_CAP_STYLE_TRIANGLE, _ => D2D1_CAP_STYLE_FLAT };
                let e = f.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES { startCap: punta("StrokeStartLineCap"), endCap: punta("StrokeEndLineCap"), dashCap: D2D1_CAP_STYLE_FLAT, lineJoin: if &*self.v(id, "StrokeLineJoin").texto() == "Round" { D2D1_LINE_JOIN_ROUND } else { D2D1_LINE_JOIN_MITER }, miterLimit: 10.0, dashStyle: D2D1_DASH_STYLE_SOLID, dashOffset: 0.0 }, None)?;
                if let Some(b) = self.pincel(id, &self.v(id, "Fill"), r) { self.d.FillGeometry(&geo, &b, None); } if let Some(b) = self.pincel(id, &self.v(id, "Stroke"), r) { self.d.DrawGeometry(&geo, &b, g, &e); }
            }
            "TextBlock" => {
                let (t, l) = (self.a.texto(id), self.a.letra(id)); if t.is_empty() { return Ok(()); }
                let p = cuatro(&self.v(id, "Padding").texto()).unwrap_or_default(); let (w, h) = ((r.w - p.0 - p.2).max(0.0), (r.h - p.1 - p.3).max(0.0)); let medio = crate::medir::medio_pixel(self.escala());
                let parte = matches!(&*self.v(id, "TextWrapping").texto(), "Wrap" | "WrapWithOverflow"); let (lado, raya, corta) = (self.v(id, "TextAlignment").texto(), &*self.v(id, "TextDecorations").texto() == "Underline", matches!(&*self.v(id, "TextTrimming").texto(), "CharacterEllipsis" | "WordEllipsis"));
                let tr = self.a.trozos(id); let clave = { use std::hash::{Hash, Hasher}; let mut k = crate::rapido::Mezcla::default(); (&*t, &*l.fuente, l.tam.to_bits(), &*l.peso, l.cursiva, l.linea.map(|x| (x.0.to_bits(), x.1)), w.to_bits(), h.to_bits(), parte, &*lado, raya, corta).hash(&mut k); k.finish() };
                let hay = if tr.is_empty() { self.letras.dispuestos.borrow().get(&clave).cloned() } else { None };
                let d = if let Some(d) = hay { d } else {
                    let mut d = self.letras.dispone(&t, &l, w, h, parte)?; self.letras.viste(&d, &l, &tr)?;
                    // el ancho ya viene redondeado: que eso no le haga partir una línea más
                    if parte { let mut m = DWRITE_TEXT_METRICS::default(); d.GetMetrics(&mut m)?; if m.height > h + 1.0 { let e = self.letras.dispone(&t, &l, w + medio, h, parte)?; self.letras.viste(&e, &l, &tr)?; let alto = m.height; e.GetMetrics(&mut m)?; if m.height < alto { d = e; } } }
                    for (a, n, _, h) in &tr { if let V::Nada = self.a.valor(*h, self.a.n.foreground) { continue; } if let Some(b) = self.pincel(*h, &self.a.valor(*h, self.a.n.foreground), r) { d.SetDrawingEffect(&b, DWRITE_TEXT_RANGE { startPosition: *a, length: *n })?; } }
                    d.SetTextAlignment(match &*lado { "Center" => DWRITE_TEXT_ALIGNMENT_CENTER, "Right" => DWRITE_TEXT_ALIGNMENT_TRAILING, _ => DWRITE_TEXT_ALIGNMENT_LEADING })?;
                    // por menos de medio píxel de la pantalla (el redondeo) no se corta: con la interfaz reducida es más de medio punto
                    let mut m = DWRITE_TEXT_METRICS::default(); d.GetMetrics(&mut m)?; let justo = !parte && m.width <= w + medio;
                    if raya { d.SetUnderline(true, DWRITE_TEXT_RANGE { startPosition: 0, length: u32::MAX })?; }
                    if !justo && corta { d.SetMaxWidth(w + medio)?; let s = self.letras.f.CreateEllipsisTrimmingSign(&d)?; d.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &s)?; }
                    if tr.is_empty() { let mut c = self.letras.dispuestos.borrow_mut(); if c.len() > 600 { c.clear(); } c.insert(clave, d.clone()); } d
                };
                let tinta = match self.a.valor(id, self.a.n.foreground) { V::Nada => V::from("Black"), v => v };
                if let Some(b) = self.pincel(id, &tinta, r) { self.d.DrawTextLayout(Vector2 { X: r.x + p.0, Y: r.y + p.1 }, &d, &b, D2D1_DRAW_TEXT_OPTIONS_NONE); }
            }
            _ => { if matches!(tipo, "Grid" | "StackPanel" | "DockPanel" | "WrapPanel" | "Canvas" | "UniformGrid") { if let Some(b) = self.pincel(id, &self.v(id, "Background"), r) { self.d.FillRectangle(&rf(r), &b); } } if tipo == "Grid" && self.propios.borrow().cosas.contains_key(&id) { self.propio(id, tipo, r)?; } }
        }
        Ok(())
    } }

    fn fabrica(&self) -> Result<ID2D1Factory> { unsafe { self.d.GetFactory() } }
    fn figura(s: &ID2D1GeometrySink, r: Rect, e: Cuatro) { unsafe {
        // esquinas que no caben juntas se encogen, como en WPF
        let k = [r.w / (e.0 + e.1), r.w / (e.2 + e.3), r.h / (e.0 + e.3), r.h / (e.1 + e.2)].into_iter().filter(|k| k.is_finite()).fold(1.0f32, f32::min); let e = Cuatro(e.0 * k, e.1 * k, e.2 * k, e.3 * k);
        let p = |x, y| Vector2 { X: x, Y: y }; let (x1, y1) = (r.x + r.w, r.y + r.h);
        let arco = |fin, q: f32| if q > 0.0 { s.AddArc(&D2D1_ARC_SEGMENT { point: fin, size: D2D_SIZE_F { width: q, height: q }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL }) };
        s.BeginFigure(p(r.x + e.0, r.y), D2D1_FIGURE_BEGIN_FILLED); s.AddLine(p(x1 - e.1, r.y)); arco(p(x1, r.y + e.1), e.1); s.AddLine(p(x1, y1 - e.2)); arco(p(x1 - e.2, y1), e.2); s.AddLine(p(r.x + e.3, y1)); arco(p(r.x, y1 - e.3), e.3); s.AddLine(p(r.x, r.y + e.0)); arco(p(r.x + e.0, r.y), e.0); s.EndFigure(D2D1_FIGURE_END_CLOSED);
    } }
    fn redondo(&self, r: Rect, e: Cuatro) -> Result<ID2D1PathGeometry> { unsafe { let g = self.fabrica()?.CreatePathGeometry()?; let s = g.Open()?; Self::figura(&s, r, e); s.Close()?; Ok(g) } }
    fn marco(&self, r: Rect, d: Rect, e: Cuatro, f: Cuatro) -> Result<ID2D1PathGeometry> { unsafe { let g = self.fabrica()?.CreatePathGeometry()?; let s = g.Open()?; s.SetFillMode(D2D1_FILL_MODE_ALTERNATE); Self::figura(&s, r, e); if d.w > 0.0 && d.h > 0.0 { Self::figura(&s, d, f); } s.Close()?; Ok(g) } }
}

/// Un dibujo estirado hasta su hueco: la línea no se escala y cabe dentro.
fn encaja(b: D2D_RECT_F, r: Rect, modo: &str, g: f32) -> Matrix3x2 {
    let (w, h) = (b.right - b.left, b.bottom - b.top); let t = |hay: f32, x: f32| if x > 0.0 { (hay - g).max(0.0) / x } else { 1.0 }; let (a, c) = (t(r.w, w), t(r.h, h));
    let (a, c) = match modo { "Uniform" => (a.min(c), a.min(c)), "UniformToFill" => (a.max(c), a.max(c)), _ => (a, c) };
    Matrix3x2 { M11: a, M12: 0.0, M21: 0.0, M22: c, M31: r.x + (r.w - w * a) / 2.0 - b.left * a, M32: r.y + (r.h - h * c) / 2.0 - b.top * c }
}
