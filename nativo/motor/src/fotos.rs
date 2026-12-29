//! Las imágenes: se leen y se encogen en otros hilos, justo al tamaño al que se ven. Aquí no se guarda ninguna entera, y las que hace tiempo que no se ven se sueltan.
use crate::{arbol::{Id, V}, medir::{ajusta, Tam}, pintar::Imagenes, rapido::Tabla};
use std::{cell::{Cell, RefCell}, rc::Rc, sync::{Arc, Condvar, Mutex}};
use windows::{core::*, Win32::{Foundation::*, Graphics::{Direct2D::{Common::*, *}, Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, Imaging::*}, System::{Com::*, Threading::*}, UI::{Shell::SHCreateMemStream, WindowsAndMessaging::*}}};

/// De dónde salen los bytes de una imagen (`pack://…`, una carátula…). Se llama desde otros hilos.
pub type Bytes = Arc<dyn Fn(&str) -> Option<Arc<[u8]>> + Send + Sync>;
pub const FOTOS: u32 = WM_APP + 2;
/// Lo que pueden ocupar los mapas ya hechos, sin contar lo que se está viendo.
const TOPE: usize = 40 << 20;
/// Lo usado hace menos de esto (ms) se está viendo: soltarlo sería volver a pedirlo en el siguiente fotograma, y así sin parar.
const VISTO: u64 = 2000;
/// Una imagen que hay que agrandar por encima de este lado se queda como es: la agranda la tarjeta al pintar, igual y sin gastar memoria.
const GRANDE: u32 = 1024;
/// Cuántos hay que soltar, empezando por los que hace más que no se usan (van en ese orden: cuándo y cuánto ocupan).
fn sobran(v: &[(u64, usize)], ahora: u64) -> usize {
    let mut total: usize = v.iter().map(|x| x.1).sum();
    if total <= TOPE { return 0; }
    v.iter().take_while(|x| { let si = total > TOPE * 3 / 4 && ahora.saturating_sub(x.0) >= VISTO; if si { total -= x.1; } si }).count()
}

type Clave = (Rc<str>, u32, u32);
struct Encargo { foto: String, hueco: Tam, modo: String }
struct Hecha { foto: String, hueco: (u32, u32), modo: String, natural: Tam, tam: (u32, u32), puntos: Vec<u8>, /** sin mirar: había demasiadas pedidas */ caida: bool }
#[derive(Default)]
struct Cola { pide: Vec<Encargo>, da: Vec<Hecha>, fin: bool }
struct Mapa { b: ID2D1Bitmap, bytes: usize, /** cuándo se pintó por última vez (ms) */ uso: Cell<u64> }

pub struct Album { wic: IWICImagingFactory, bytes: Bytes, hwnd: isize, cola: Arc<(Mutex<Cola>, Condvar)>, hilos: Cell<bool>, naturales: RefCell<Tabla<Rc<str>, Tam>>, mapas: RefCell<Tabla<Clave, Mapa>>, reloj: std::time::Instant,
    /// Quién espera cada una, para repintarlo cuando llegue.
    esperan: RefCell<Tabla<(Rc<str>, u32, u32, Rc<str>), Vec<Id>>> }
impl Drop for Album { fn drop(&mut self) { if let Ok(mut c) = self.cola.0.lock() { c.fin = true; c.pide.clear(); } self.cola.1.notify_all(); } }

fn abre(wic: &IWICImagingFactory, bytes: &Bytes, k: &str) -> Option<(IWICBitmapFrameDecode, bool, Tam)> { unsafe {
    let k = k.strip_prefix("gris:").unwrap_or(k); let b = bytes(k)?; let s = SHCreateMemStream(Some(&b))?; let d = wic.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?; let f = d.GetFrame(0).ok()?; let (mut w, mut h) = (0, 0); f.GetSize(&mut w, &mut h).ok()?;
    if w == 0 || h == 0 { return None; } Some((f, d.GetContainerFormat().ok()? == GUID_ContainerFormatJpeg, Tam { w: w as f32, h: h as f32 }))
} }
fn convierte(wic: &IWICImagingFactory, s: &IWICBitmapSource, a: &GUID) -> Option<IWICBitmapSource> { unsafe { let c = wic.CreateFormatConverter().ok()?; c.Initialize(s, a, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?; c.cast().ok() } }
/// Los puntos de una imagen a ese tamaño.
fn encoge(wic: &IWICImagingFactory, f: IWICBitmapFrameDecode, jpeg: bool, gris: bool, (w, h): (u32, u32)) -> Option<Vec<u8>> { unsafe {
    // un JPEG no tiene transparencia: se encoge según se lee, sin descomprimirlo entero
    let mut s: IWICBitmapSource = f.cast().ok()?; if gris { s = convierte(wic, &s, &GUID_WICPixelFormat8bppGray)?; } else if !jpeg { s = convierte(wic, &s, &GUID_WICPixelFormat32bppPBGRA)?; } let (mut a, mut b) = (0, 0); s.GetSize(&mut a, &mut b).ok()?;
    if (a, b) != (w, h) { let e = wic.CreateBitmapScaler().ok()?; e.Initialize(&s, w, h, WICBitmapInterpolationModeFant).ok()?; s = e.cast().ok()?; } let s = convierte(wic, &s, &GUID_WICPixelFormat32bppPBGRA)?; let mut v = vec![0; (w * h * 4) as usize]; s.CopyPixels(std::ptr::null(), w * 4, &mut v).ok()?; Some(v)
} }
fn medida(natural: Tam, hueco: Tam, modo: &str) -> (u32, u32) { let t = if hueco.w <= 0.0 { natural } else { ajusta(natural, hueco, modo) }; let t = if t.w.max(t.h) > GRANDE as f32 && t.w >= natural.w && t.h >= natural.h { natural } else { t }; ((t.w.round() as u32).max(1), (t.h.round() as u32).max(1)) }

fn trabaja(cola: Arc<(Mutex<Cola>, Condvar)>, bytes: Bytes, hwnd: isize) { unsafe {
    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() { return; }
    let Ok(wic) = CoCreateInstance::<_, IWICImagingFactory>(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) else { return };
    loop {
        let e = { let mut c = cola.0.lock().unwrap(); loop { if c.fin { return; } if let Some(e) = c.pide.pop() { break e; } c = cola.1.wait(c).unwrap(); } };
        let mut h = Hecha { hueco: (e.hueco.w as u32, e.hueco.h as u32), natural: Tam::default(), tam: (0, 0), puntos: vec![], caida: false, foto: e.foto, modo: e.modo };
        if let Some((f, jpeg, n)) = abre(&wic, &bytes, &h.foto) { h.natural = n; let t = medida(n, e.hueco, &h.modo); if let Some(p) = encoge(&wic, f, jpeg, h.foto.starts_with("gris:"), t) { h.tam = t; h.puntos = p; } }
        cola.0.lock().unwrap().da.push(h); let _ = PostMessageW(Some(HWND(hwnd as *mut _)), FOTOS, WPARAM(0), LPARAM(0));
    }
} }

impl Album {
    pub fn nuevo(bytes: Bytes, hwnd: HWND) -> Result<Album> { Ok(Album { wic: unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? }, bytes, hwnd: hwnd.0 as isize, cola: Default::default(), hilos: Cell::new(false), naturales: Default::default(), mapas: Default::default(), reloj: std::time::Instant::now(), esperan: Default::default() }) }
    /// Otro con las mismas imágenes, para pintar en otra parte.
    pub fn otro(&self, hwnd: HWND) -> Result<Album> { Album::nuevo(self.bytes.clone(), hwnd) }
    pub fn suelta(&self) { self.mapas.borrow_mut().clear(); }
    /// Cuántas faltan por llegar.
    pub fn faltan(&self) -> usize { self.esperan.borrow().len() }
    fn ahora(&self) -> u64 { self.reloj.elapsed().as_millis() as u64 }
    fn guarda(&self, k: Clave, b: ID2D1Bitmap) {
        let mut m = self.mapas.borrow_mut(); let bytes = (k.1 * k.2 * 4) as usize; let u = self.ahora(); m.insert(k, Mapa { b, bytes, uso: Cell::new(u) });
        if m.values().map(|x| x.bytes).sum::<usize>() > TOPE { let mut v: Vec<(u64, usize, Clave)> = m.iter().map(|(k, x)| (x.uso.get(), x.bytes, k.clone())).collect(); v.sort_by_key(|x| x.0); let n = sobran(&v.iter().map(|x| (x.0, x.1)).collect::<Vec<_>>(), u); for (_, _, k) in v.into_iter().take(n) { m.remove(&k); } }
    }
    /// Han cambiado: hay que volver a pedirlas.
    pub fn olvida(&self, cual: impl Fn(&str) -> bool) { self.mapas.borrow_mut().retain(|k, _| !cual(&k.0)); self.naturales.borrow_mut().retain(|k, _| !cual(k)); }
    /// Recoge las que han llegado y dice qué hay que repintar.
    pub fn recoge(&self, d: Option<&ID2D1RenderTarget>) -> Vec<Id> {
        let hechas = std::mem::take(&mut self.cola.0.lock().unwrap().da); let mut ids = vec![];
        for h in hechas {
            let k: Rc<str> = h.foto.as_str().into(); if let Some(v) = self.esperan.borrow_mut().remove(&(k.clone(), h.hueco.0, h.hueco.1, h.modo.as_str().into())) { ids.extend(v); } if h.caida { continue; }
            self.naturales.borrow_mut().insert(k.clone(), h.natural); let Some(d) = d.filter(|_| !h.puntos.is_empty()) else { continue };
            if let Some(b) = mapa_de(d, h.tam, &h.puntos) { self.guarda((k, h.tam.0, h.tam.1), b); }
        }
        ids
    }
}
fn mapa_de(d: &ID2D1RenderTarget, t: (u32, u32), p: &[u8]) -> Option<ID2D1Bitmap> { unsafe { d.CreateBitmap(D2D_SIZE_U { width: t.0, height: t.1 }, Some(p.as_ptr() as *const _), t.0 * 4, &D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 }).ok() } }
impl Album {
    /// La copia más grande que haya ya cargada de una imagen, sin pedir nada.
    pub fn cargada(&self, v: &V) -> Option<ID2D1Bitmap> { let k = v.texto(); self.mapas.borrow().iter().filter(|x| x.0.0 == k).max_by_key(|x| x.0.1).map(|x| x.1.b.clone()) }
}
impl Imagenes for Album {
    fn natural(&self, v: &V) -> Tam { let k = v.texto(); if let Some(t) = self.naturales.borrow().get(&k) { return *t; } if !(k.is_empty() || k.starts_with("pack:") || k.starts_with('/')) { return Tam { w: 640.0, h: 640.0 }; /* una carátula: cuadrada hasta que llegue */ } let t = abre(&self.wic, &self.bytes, &k).map_or(Tam::default(), |x| x.2); self.naturales.borrow_mut().insert(k, t); t }
    fn mapa(&self, d: &ID2D1RenderTarget, v: &V, hueco: Tam, modo: &str, id: Id) -> Option<(ID2D1Bitmap, Tam)> {
        let foto = v.texto(); if foto.is_empty() { return None; } let hueco = Tam { w: hueco.w.round(), h: hueco.h.round() };
        if let Some(n) = self.naturales.borrow().get(&foto).copied() { if n.w <= 0.0 { return None; } let t = medida(n, hueco, modo); if let Some(m) = self.mapas.borrow().get(&(foto.clone(), t.0, t.1)) { m.uso.set(self.ahora()); return Some((m.b.clone(), n)); } }
        // los dibujos del programa son pequeños y van ya mismo; una carátula, en otro hilo
        if foto.starts_with("pack:") || foto.starts_with('/') { let (f, j, n) = abre(&self.wic, &self.bytes, &foto).or_else(|| { self.naturales.borrow_mut().insert(foto.clone(), Tam::default()); None })?; let t = medida(n, hueco, modo); let b = mapa_de(d, t, &encoge(&self.wic, f, j, false, t)?)?; self.naturales.borrow_mut().insert(foto.clone(), n); self.guarda((foto, t.0, t.1), b.clone()); return Some((b, n)); }
        let mut e = self.esperan.borrow_mut(); let q = e.entry((foto.clone(), hueco.w as u32, hueco.h as u32, modo.into())).or_default(); if !q.contains(&id) { q.push(id); } if q.len() > 1 { return None; }
        if !self.hilos.replace(true) { let n = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 3)); for _ in 0..n { let (c, b, h) = (self.cola.clone(), self.bytes.clone(), self.hwnd); let _ = std::thread::Builder::new().name("fotos".into()).stack_size(256 << 10).spawn(move || trabaja(c, b, h)); } }
        // primero las últimas pedidas: al bajar deprisa, las que ya han pasado no importan
        let mut c = self.cola.0.lock().unwrap(); c.pide.push(Encargo { foto: foto.to_string(), hueco, modo: modo.into() }); if c.pide.len() > 96 { let x = c.pide.remove(0); c.da.push(Hecha { hueco: (x.hueco.w as u32, x.hueco.h as u32), foto: x.foto, modo: x.modo, natural: Tam::default(), tam: (0, 0), puntos: vec![], caida: true }); } drop(c); self.cola.1.notify_one(); None
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    const M: usize = 1 << 20;
    #[test]
    fn no_suelta_lo_que_se_ve() {
        // en 4K, el fondo solo ya pasa del tope: si se soltara, se volvería a pedir en cada fotograma
        assert_eq!(sobran(&[(9_900, 2 * M), (10_000, 59 * M)], 10_000), 0);
        // lo que ya no se ve, sí, y lo justo
        assert_eq!(sobran(&[(100, 20 * M), (200, 5 * M), (300, 5 * M), (9_900, 15 * M)], 10_000), 1);
        assert_eq!(sobran(&[(100, 20 * M), (200, 5 * M)], 10_000), 0);
    }
    #[test]
    fn no_infla_las_que_se_agrandan_mucho() {
        let t = |a, b| Tam { w: a, h: b };
        assert_eq!(medida(t(640.0, 640.0), t(3840.0, 2160.0), "UniformToFill"), (640, 640));
        assert_eq!(medida(t(640.0, 640.0), t(560.0, 560.0), "UniformToFill"), (560, 560));
        assert_eq!(medida(t(300.0, 300.0), t(560.0, 560.0), "UniformToFill"), (560, 560));
        assert_eq!(medida(t(3000.0, 3000.0), t(1120.0, 1120.0), "UniformToFill"), (1120, 1120));
    }
}
