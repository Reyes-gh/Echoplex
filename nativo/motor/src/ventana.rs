//! La ventana: tarjeta gráfica si la hay (aunque sea vieja) y procesador si no; repinta solo lo que cambia y no hace nada en reposo.
use crate::{entrada::{Arrastre, Cita, Clic, Dedo}, globos::{Clase, Globo, Taller}, arbol::{Arbol, Id, V}, medir::{Colocador, Letra, Medidas, Rect, Tam}, propios::{Propio, Propios, Que}, pintar::{Imagenes, Letras, Pinceles, Pintor, Sombras}};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::atomic::{AtomicBool, Ordering::Relaxed}};
use windows::{core::*, Win32::{Foundation::*, Graphics::{Direct2D::{Common::*, *}, Direct3D::*, Direct3D11::*, Dxgi::{Common::*, *}, Gdi::{GetDC, GetDeviceCaps, HBRUSH, ReleaseDC, VREFRESH, ScreenToClient, ValidateRect}}, System::{Com::*, LibraryLoader::GetModuleHandleW}, UI::{Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*}}};

pub use crate::fotos::Bytes;
use crate::fotos::{Album, FOTOS};
/// Lo que hace la app cuando pasa algo: `que` es `Click`, `MouseLeftButtonDown`…, y `maneja`, lo que pone el diseño (`Stats_Click`).
pub trait Programa { fn evento(&mut self, v: &mut Ventana, id: Id, que: &str, maneja: &str); fn tecla(&mut self, _v: &mut Ventana, _tecla: u32) -> bool { false }
    /// Ha acabado la animación que pidió con ese número.
    fn acabada(&mut self, _v: &mut Ventana, _aviso: u32) {}
    /// Ha elegido algo de un menú: el dato con el que se hizo.
    fn elegido(&mut self, _v: &mut Ventana, _que: &V) {}
    /// Mueve un deslizador, y lo suelta.
    fn valor(&mut self, _v: &mut Ventana, _id: Id, _valor: f64) {}
    fn suelto(&mut self, _v: &mut Ventana, _id: Id) {}
    /// Se está moviendo un separador de columnas.
    fn separado(&mut self, _v: &mut Ventana) {}
    /// Lo que se mandó con [`avisa_a`] (de cualquier hilo).
    fn aviso(&mut self, _v: &mut Ventana) {}
    /// Ha llegado la hora pedida con [`Ventana::dentro_de`].
    fn hora(&mut self, _v: &mut Ventana, _cual: u32) {}
    /// Van a cerrar la ventana: `false` para que no se cierre.
    fn cierra(&mut self, _v: &mut Ventana) -> bool { true }
    /// Ha cambiado de tamaño, se ha minimizado, maximizado o ha dejado de moverse.
    fn medida(&mut self, _v: &mut Ventana) {}
    /// Otros mensajes de Windows; `Some` si ya está atendido.
    fn mensaje(&mut self, _v: &mut Ventana, _m: u32, _w: WPARAM, _l: LPARAM) -> Option<isize> { None } }
/// Despierta a esa ventana desde cualquier hilo: llegará a `Programa::aviso`.
pub fn avisa_a(hwnd: isize) { unsafe { let _ = PostMessageW(Some(HWND(hwnd as *mut _)), AVISO, WPARAM(0), LPARAM(0)); } }
const AVISO: u32 = WM_APP + 3;
thread_local! { static VENTANAS: RefCell<Vec<HWND>> = const { RefCell::new(vec![]) }; }
fn periodo(h: HWND) -> f64 { unsafe { let d = GetDC(Some(h)); let n = GetDeviceCaps(Some(d), VREFRESH); ReleaseDC(Some(h), d); if n > 1 { 1000.0 / n as f64 } else { 1000.0 / 60.0 } } }
const PASO: u32 = WM_APP + 1;
/// Se perdió un aviso de Windows (llegó mientras se atendía otro): hay que volver a mirar cómo está la ventana.
const AL_DIA: u32 = WM_APP + 4;

pub(crate) struct Mide<'a>(pub &'a Letras, pub &'a Album);
impl Medidas for Mide<'_> { fn texto(&self, t: &str, l: &Letra, a: f32) -> Tam { self.0.texto(t, l, a) } fn cortado(&self, t: &str, l: &Letra, a: f32) -> Tam { self.0.cortado(t, l, a) } fn trozos(&self, t: &str, l: &Letra, tr: &[(u32, u32, Letra, Id)], a: f32) -> Tam { self.0.trozos(t, l, tr, a) } fn imagen(&self, v: &V) -> Tam { self.1.natural(v) } fn dibujo(&self, t: &str, _hay: Tam, modo: &str, linea: f32) -> Tam { if matches!(modo, "" | "None") { crate::trazo::medida(t, linea) } else { Tam::default() } } }

struct Tarjeta { dc: ID2D1DeviceContext, sc: IDXGISwapChain1, /* lo pintado en el fotograma de antes: al otro búfer le falta */ antes: Option<(Vec<Rect>, bool)>, tam: (u32, u32), /** la zona de la aurora ya pintada, y cuántos pasos seguidos solo se ha movido ella */ luces: Option<crate::luces::Luces>, quietas: u32, de_luces: Rect, pub nombre: &'static str }

pub struct Ventana {
    pub hwnd: HWND, pub a: Arbol, pub raiz: Id, pub cajas: crate::rapido::Cajas, pub bajado: HashMap<Id, (f32, f64)>, /** ppp de la pantalla por el zoom */ pub escala: f32, pub(crate) zoom: f32, /** la última versión de los datos con la que se repasó el árbol */ repasado: u32, repasados: u32, pub tam: (u32, u32),
    pub(crate) letras: Rc<Letras>, pub(crate) album: Album, pub(crate) f2d: ID2D1Factory1, g: Option<Tarjeta>, pub(crate) encima: Vec<Id>, pub(crate) pulsado: Option<Id>, pub(crate) programa: Option<Box<dyn Programa>>,
    /// Cómo está el ratón o la tecla de lo que se está avisando; quien lo atienda pone `atendido` para que no siga hacia fuera.
    pub dedo: Dedo, pub atendido: bool, pub(crate) arrastre: Option<Arrastre>, /** por donde pasa lo que se lleva */ pub(crate) sobre: Vec<Id>, pub(crate) clic: Clic, pub(crate) foco: Option<Id>, pub(crate) con_teclado: bool, pub(crate) editores: RefCell<crate::rapido::Tabla<Id, escribir::Editor>>, pub(crate) citas: Vec<(f64, Cita)>, pub(crate) fila_en: Option<(Id, usize)>, pub(crate) bajados: Vec<Id>,
    pub globos: Vec<Globo>, pub(crate) taller: Taller, pub(crate) gestos: crate::gestos::Gestos, capas: crate::gestos::Capas, pub(crate) ayuda: Option<Id>, pub(crate) ayuda_cerrada: f64, pub(crate) menu_en: Option<Id>, pub(crate) resaltado: Option<Id>, pub(crate) espera_menu: f64, /** no enseña las ventanitas (para las pruebas) */ pub a_oscuras: bool, pub(crate) visible: bool, apartada: bool, sombras: Sombras, pinceles: Pinceles, /** los que se dibujan solos */ pub(crate) propios: RefCell<Propios>, /** ms del último fotograma: colocar, pintar y enseñar */ pub tiempos: [f64; 3],
    /// Cuándo toca el siguiente fotograma de una animación; `None` = no hay nada que mover.
    pub toca: Option<f64>, pub(crate) periodo: f64, reloj: std::time::Instant,
    /// Copia de lo pintado, para las pruebas.
    pub captura: Option<Vec<u8>>, pub quiero_captura: bool, pub ultima_zona: Rect,
    /// Lo mínimo que puede medir, en puntos.
    pub minimo: (f32, f32), pub(crate) pendiente: Option<Rect>, pub(crate) hondo: u8, pub(crate) corridos: Vec<Id>, fallos: crate::tarjeta::Fallos, /** lo que tardó el último fotograma (ms) */ cuesta: f64,
}

/// Falla demasiado: hasta cerrar el programa, con el procesador.
static PROHIBIDA: AtomicBool = AtomicBool::new(false);
fn crea_dispositivo() -> Result<(ID3D11Device, &'static str)> { unsafe {
    let todos = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_9_3, D3D_FEATURE_LEVEL_9_2, D3D_FEATURE_LEVEL_9_1];
    let modo = std::env::var("ECHOPLEX_GRAFICOS").unwrap_or_default();
    let prueba = |t, n: &[D3D_FEATURE_LEVEL]| { let mut d = None; D3D11CreateDevice(None, t, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS, Some(n), D3D11_SDK_VERSION, Some(&mut d), None, None).map(|_| d.unwrap()) };
    if modo != "cpu" && !PROHIBIDA.load(Relaxed) {
        let n = if modo == "9" { &todos[6..] } else { &todos[..] };
        // 11_1 da error en un Windows sin él: entonces, sin pedirlo
        if let Ok(d) = prueba(D3D_DRIVER_TYPE_HARDWARE, n).or_else(|_| prueba(D3D_DRIVER_TYPE_HARDWARE, &todos[1..])) { crate::gestos::SIN_TARJETA.store(false, Relaxed); return Ok((d, "tarjeta")); }
    }
    crate::gestos::SIN_TARJETA.store(true, Relaxed); Ok((prueba(D3D_DRIVER_TYPE_WARP, &todos[1..])?, "procesador"))
} }

impl Ventana {
    /// `sitio`: x, y, ancho y alto en píxeles; sin `activa`, no quita el foco a nadie; con ella, la enseña quien la crea, cuando ya esté lista.
    pub fn nueva(titulo: &str, sitio: (i32, i32, i32, i32), estilo: WINDOW_STYLE, activa: bool, bytes: Bytes, monta: impl FnOnce(&mut Arbol) -> Id, programa: Box<dyn Programa>) -> Result<Rc<RefCell<Ventana>>> { unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let hi = GetModuleHandleW(None)?; let clase = w!("Echoplex.Ventana");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(recibe), hInstance: hi.into(), lpszClassName: clase, hbrBackground: HBRUSH::default(), hCursor: LoadCursorW(None, IDC_ARROW)?, style: CS_DBLCLKS, ..Default::default() });
        let ex = if activa { WINDOW_EX_STYLE(0) } else { WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW }; let hwnd = CreateWindowExW(ex, clase, &HSTRING::from(titulo), estilo, sitio.0, sitio.1, sitio.2, sitio.3, None, None, Some(hi.into()), None)?;
        let mut a = Arbol::nuevo(); let raiz = monta(&mut a); let mut r = RECT::default(); GetClientRect(hwnd, &mut r)?;
        let v = Ventana { hwnd, a, raiz, cajas: Default::default(), bajado: HashMap::new(), escala: GetDpiForWindow(hwnd).max(96) as f32 / 96.0, zoom: 1.0, repasado: 0, repasados: 0, tam: (r.right as u32, r.bottom as u32), letras: Rc::new(Letras::nuevas()?), album: Album::nuevo(bytes, hwnd)?, propios: Default::default(), f2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?, g: None, encima: vec![], pulsado: None, dedo: Default::default(), atendido: false, arrastre: None, sobre: vec![], clic: Default::default(), foco: None, con_teclado: activa, editores: Default::default(), citas: vec![], fila_en: None, bajados: vec![], globos: vec![], taller: Default::default(), gestos: Default::default(), capas: Default::default(), ayuda: None, ayuda_cerrada: -1e9, menu_en: None, resaltado: None, espera_menu: { let mut n = 400u32; let _ = SystemParametersInfoW(SPI_GETMENUSHOWDELAY, 0, Some(&mut n as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); n as f64 }, a_oscuras: false, programa: Some(programa), visible: true, apartada: false, sombras: Default::default(), pinceles: Default::default(), tiempos: [0.0; 3], toca: None, periodo: periodo(hwnd), reloj: std::time::Instant::now(), captura: None, quiero_captura: false, ultima_zona: Rect::default() , minimo: (0.0, 0.0), pendiente: None, hondo: 0, corridos: vec![], fallos: Default::default(), cuesta: 0.0};
        let v = Rc::new(RefCell::new(v)); SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::as_ptr(&v) as isize); VENTANAS.with(|l| l.borrow_mut().push(hwnd));
        // pintada antes de enseñarla: no se ve ningún hueco en blanco
        v.borrow_mut().pinta()?; if !activa { let _ = ShowWindow(hwnd, SW_SHOWNA); } Ok(v)
    } }
    pub fn con_que(&self) -> &'static str { self.g.as_ref().map_or("nada", |g| g.nombre) }

    fn prepara(&mut self) -> Result<()> { unsafe {
        let tam = (self.tam.0.max(1), self.tam.1.max(1));
        if let Some(g) = &mut self.g { if g.tam == tam { return Ok(()); } g.dc.SetTarget(None); g.sc.ResizeBuffers(0, tam.0, tam.1, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?; g.tam = tam; g.antes = None; g.luces = None; g.quietas = 0; }
        else {
            let (d3d, nombre) = crea_dispositivo()?; let dx: IDXGIDevice1 = d3d.cast()?; dx.SetMaximumFrameLatency(1)?; let dc = self.f2d.CreateDevice(&dx)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?; let fac: IDXGIFactory2 = dx.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 { Width: tam.0, Height: tam.1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, Scaling: DXGI_SCALING_NONE, SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, ..Default::default() };
            let sc = fac.CreateSwapChainForHwnd(&d3d, self.hwnd, &desc, None, None)?; fac.MakeWindowAssociation(self.hwnd, DXGI_MWA_NO_ALT_ENTER)?; self.letras.como_wpf(&dc.cast()?)?; self.g = Some(Tarjeta { dc, sc, antes: None, tam, luces: None, quietas: 0, de_luces: Rect::default(), nombre });
        }
        let g = self.g.as_ref().unwrap(); let dpi = 96.0 * self.escala; let bb: IDXGISurface = g.sc.GetBuffer(0)?;
        let bp = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: dpi, dpiY: dpi, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, ..Default::default() };
        g.dc.SetDpi(dpi, dpi); g.dc.SetTarget(&g.dc.CreateBitmapFromDxgiSurface(&bb, Some(&bp))?); Ok(())
    } }

    /// Coloca y pinta lo que haya cambiado. Si no ha cambiado nada, no hace nada.
    pub fn pinta(&mut self) -> Result<()> {
        if !self.a_la_vista_ya() { return self.pinta_sueltas().inspect_err(|_| self.toca = Some(self.ahora() + 500.0)); } if self.tam.0 == 0 || self.tam.1 == 0 { return Ok(()); }
        let Err(e) = self.pinta_ya() else { return Ok(()) };
        let con = self.con_que(); let cual = self.g.as_ref().map_or("?".into(), |g| crate::tarjeta::cual(&g.sc)); self.fallos.apunta(&format!("{con}: error {:08x}. {cual}", e.code().0));
        let harta = con != "procesador" && self.fallos.otro(self.ahora());
        // desde cero; y si recién creada vuelve a fallar, o falla cada poco, sin ella
        self.suelta(); if !harta { match self.pinta_ya() { Ok(()) => return Ok(()), Err(e) => { self.fallos.apunta(&format!("{}: y otra vez, {:08x}", self.con_que(), e.code().0)); self.suelta(); } } }
        let antes = PROHIBIDA.swap(true, Relaxed); if !antes { self.fallos.apunta("se sigue con el procesador"); }
        self.pinta_ya().inspect_err(|_| { /* no era la tarjeta. Otra vez en medio segundo: si no, se quedaría sin pintar */ PROHIBIDA.store(antes, Relaxed); self.suelta(); self.toca = Some(self.ahora() + 500.0); })
    }
    // con la principal escondida, solo las ventanas aparte y sus menús; lo demás espera
    fn pinta_sueltas(&mut self) -> Result<()> {
        if self.globos.is_empty() { return Ok(()); } let r: Vec<Id> = self.globos.iter().map(|g| g.raiz).filter(|i| self.a.vale(*i)).collect();
        if self.repasados != self.a.version() { for i in &r { self.a.repasa(*i); } self.repasados = self.a.version(); }
        self.iguala_textos(); self.a.vigila(); let ahora = self.ahora(); let (aqui, fuera) = std::mem::take(&mut self.a.guiones).into_iter().partition(|g: &crate::anima::Guion| self.a.vale(g.id) && r.contains(&self.a.cima(g.id))); self.a.guiones = aqui;
        let falta = self.a.avanza(ahora); self.a.guiones.extend(fuera as Vec<_>); let movidos = std::mem::take(&mut self.a.repinta); let f = self.pinta_globos(ahora, &movidos)?;
        self.toca = [falta, f].into_iter().flatten().reduce(f64::min).map(|f| ahora + if f <= 0.0 { self.periodo } else { f }); Ok(())
    }
    pub(crate) fn tarjeta_ya(&self) -> Option<ID2D1DeviceContext> { self.g.as_ref().map(|g| g.dc.clone()) }
    pub(crate) fn pintor<'a>(&'a self, d: &'a ID2D1RenderTarget, zona: Rect) -> Pintor<'a> { Pintor { a: &self.a, cajas: &self.cajas, letras: &self.letras, d, imagenes: &self.album, zona, sombras: &self.sombras, pinceles: &self.pinceles, propios: &self.propios, capas: &self.capas, editores: &self.editores } }
    /// La escala y el tamaño que tiene ahora de verdad. Dice si la escala ha cambiado.
    fn mide_ventana(&mut self) -> bool { unsafe {
        let mut r = RECT::default(); if !IsIconic(self.hwnd).as_bool() && GetClientRect(self.hwnd, &mut r).is_ok() && r.right > 0 && r.bottom > 0 { self.tam = (r.right as u32, r.bottom as u32); }
        let e = GetDpiForWindow(self.hwnd).max(96) as f32 / 96.0 * self.zoom; let otra = (e - self.escala).abs() > 0.001; if otra { self.escala = e; self.a.cambia(); self.suelta(); } otra
    } }
    // lo que habría hecho con los avisos perdidos
    fn al_dia(&mut self) { unsafe {
        let (h, antes) = (self.hwnd, self.visible); self.visible = IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool(); if antes && !self.visible { self.suelta(); }
        self.mide_ventana(); let si = GetForegroundWindow() == h; if si != self.con_teclado { self.activa(si); } self.con(|p, v| p.medida(v));
    } }
    // la han reiniciado (o cambiado el controlador) sin que se estuviera pintando nada
    fn tarjeta_perdida(&self) -> bool { self.g.as_ref().is_some_and(|g| unsafe { g.sc.GetDevice::<ID3D11Device>().and_then(|d| d.GetDeviceRemovedReason()) }.is_err()) }
    /// Suelta todo lo de la tarjeta (al esconder la ventana): se vuelve a crear solo.
    pub fn suelta(&mut self) { self.g = None; self.a.de_golpe = true; self.propios.borrow_mut().halos.clear(); self.capas.borrow_mut().clear(); self.gestos.suelta(); self.propios.borrow_mut().cosas.retain(|_, p| !matches!(p.que, Que::Foto(_))); self.sombras.borrow_mut().clear(); self.pinceles.borrow_mut().vacia(); self.album.suelta(); for p in self.propios.borrow_mut().cosas.values_mut() { p.suelta(); } }

    fn pinta_ya(&mut self) -> Result<()> { unsafe {
        let nueva = self.g.as_ref().is_none_or(|g| g.tam != self.tam); self.prepara()?;
        let (w, h) = (self.tam.0 as f32 / self.escala, self.tam.1 as f32 / self.escala); let todo = Rect { x: 0.0, y: 0.0, w, h };
        // lo que mueven las animaciones: hay que repintar donde estaba y donde queda
        // han cambiado los datos: lo que ahora necesita otra plantilla (otra página, otra lista) se vuelve a crear
        if self.repasado != self.a.version() { let mut r = vec![self.raiz]; r.extend(self.globos.iter().map(|g| g.raiz)); for i in r { if self.a.vale(i) { self.a.repasa(i); } } self.repasado = self.a.version(); }
        self.iguala_textos(); self.a.vigila(); self.a.de_golpe = false; let ahora = self.ahora(); let falta = self.a.avanza(ahora); let mut movidos = std::mem::take(&mut self.a.repinta); let mut suelta: Vec<Rect> = vec![]; let mas = |z: &mut Vec<Rect>, r: Rect| { let r = r.corta(todo); if !r.vacio() && !z.iter().any(|q| q.une(r) == *q) { z.push(r); if z.len() > 24 { crate::luces::junta(z); } } };
        movidos.retain(|i| self.a.vale(*i)); let detras = if self.g.is_some() { let d: ID2D1RenderTarget = self.g.as_ref().unwrap().dc.cast()?; self.pintor(&d, todo).detras() } else { vec![] }; let aqui: Vec<bool> = movidos.iter().map(|i| (self.globos.is_empty() || self.a.cima(*i) == self.raiz) && !detras.iter().any(|d| self.a.dentro(*i, *d))).collect(); for (id, _) in movidos.iter().zip(&aqui).filter(|x| *x.1) { if self.a.vale(*id) { mas(&mut suelta, match self.a.e(*id).pintada.get() { Some(r) => r, None => { let q = std::mem::take(&mut self.a.uno(*id).animado); self.a.mueve_a(*id); let r = self.a.huella(&self.cajas, *id); self.a.uno(*id).animado = q; self.a.mueve_a(*id); r } }); } }
        let mide = Mide(&self.letras, &self.album); let mut c = Colocador::nuevo(&mut self.a, &mide, self.escala); c.cajas = std::mem::take(&mut self.cajas); c.bajado = std::mem::take(&mut self.bajado); c.todo(self.raiz, w, h);
        let mut zona = c.zona; self.cajas = std::mem::take(&mut c.cajas); self.bajado = std::mem::take(&mut c.bajado); drop(c);
        for (id, _) in movidos.iter().zip(&aqui).filter(|x| *x.1) { if self.a.vale(*id) { let r = self.a.huella(&self.cajas, *id); mas(&mut suelta, r); } }
        if let Some(p) = self.pendiente.take() { zona = Some(zona.map_or(p, |z: Rect| z.une(p))); }
        // lo recién creado, medido o desplazado se avisa antes de pintar: lo que cambie el programa ya sale en este fotograma
        if self.hondo < 4 && self.avisa_colocados() { self.pendiente = suelta.into_iter().chain(zona).reduce(|a, b| a.une(b)); self.a.repinta.extend(movidos); self.hondo += 1; let r = self.pinta_ya(); self.hondo -= 1; return r; }
        // una capa guardada vale mientras no cambie nada de dentro
        if !self.capas.borrow().is_empty() { let borroso = crate::anima::Canal::Mov(crate::anima::Mov::Borroso); let mut v = self.capas.borrow_mut(); if zona.is_some() { v.clear(); } v.retain(|id, _| self.a.vale(*id) && self.a.animado(*id, &borroso).is_some_and(|r| r > 0.0)); let p = self.propios.borrow(); for id in movidos.iter().chain(p.cosas.iter().filter(|x| x.1.toca.is_some_and(|t| t <= ahora + 0.5)).map(|x| x.0)) { let mut a = self.a.vale(*id).then(|| self.a.e(*id).padre).flatten(); while let Some(i) = a { v.remove(&i); a = self.a.e(i).padre; } } }
        // los que se dibujan solos: a los que les toca, y los que han dejado de verse
        // (cada cosa que se mueve, por su lado: el reloj a la izquierda y la letra a la derecha no son la ventana entera)
        let mut partes: Vec<Rect> = zona.into_iter().chain(suelta).collect(); let mut luz: Option<(Id, Rect)> = None;
        { let mut p = self.propios.borrow_mut(); p.ahora = ahora; p.cosas.retain(|id, _| self.a.vale(*id)); p.halos.retain(|id, _| self.a.vale(*id)); let delante = self.a.tapando(); for (id, p) in p.cosas.iter_mut() { let r = self.a.huella(&self.cajas, *id).corta(todo); if r.vacio() || delante.is_some_and(|d| !self.a.dentro(*id, d)) { p.esconde(); } else if p.toca.is_some_and(|t| t <= ahora + 0.5) { if luz.is_none() && matches!(p.que, Que::Aurora(_)) { luz = Some((*id, r)); } else { partes.push(r); } } } }
        let falta = match self.pinta_globos(ahora, &movidos)? { Some(f) => Some(falta.map_or(f, |x: f64| x.min(f))), None => falta };
        self.toca = falta.map(|f| ahora + if f <= 0.0 { self.periodo } else { f });
        if nueva { partes = vec![todo]; luz = None; }
        if partes.is_empty() && luz.is_none() { self.antes_toca(ahora); return Ok(()); }
        let e = self.escala; let tam = self.tam;
        // en píxeles enteros
        let justo = |z: Rect| { let (x, y) = ((z.x * e).floor(), (z.y * e).floor()); let (q, w) = (((z.x + z.w) * e).ceil().min(tam.0 as f32), ((z.y + z.h) * e).ceil().min(tam.1 as f32)); Rect { x: x / e, y: y / e, w: (q - x) / e, h: (w - y) / e } };
        let a_px = |z: &Rect| RECT { left: (z.x * e).round() as i32, top: (z.y * e).round() as i32, right: ((z.x + z.w) * e).round() as i32, bottom: ((z.y + z.h) * e).round() as i32 };
        for r in &mut partes { *r = justo(*r); } crate::luces::junta(&mut partes); if let Some(l) = &mut luz { l.1 = justo(l.1); }
        let t1 = self.ahora(); self.tiempos[0] = t1 - ahora; let reloj = self.reloj; let mut g = self.g.take().unwrap(); let hecho = self.pinta_partes(&mut g, partes, luz, todo, ahora, &justo); self.g = Some(g); let pintado = hecho?;
        for p in self.propios.borrow().cosas.values() { if let Some(t) = p.toca { self.toca = Some(self.toca.map_or(t, |x| x.min(t)).max(ahora + self.periodo)); } }
        self.ultima_zona = pintado.iter().skip(1).fold(pintado[0], |a, b| a.une(*b)); let g = self.g.as_mut().unwrap();
        if self.quiero_captura {
            let b = g.dc.CreateBitmap(D2D_SIZE_U { width: self.tam.0, height: self.tam.1 }, None, 0, &D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, ..Default::default() })?;
            b.CopyFromBitmap(None, &g.dc.GetTarget()?.cast::<ID2D1Bitmap>()?, None)?; let m = b.Map(D2D1_MAP_OPTIONS_READ)?; let mut v = Vec::with_capacity((self.tam.0 * self.tam.1 * 4) as usize); for y in 0..self.tam.1 { v.extend_from_slice(std::slice::from_raw_parts(m.bits.add((y * m.pitch) as usize), self.tam.0 as usize * 4)); } b.Unmap()?; self.captura = Some(v); self.quiero_captura = false;
        }
        let t2 = reloj.elapsed().as_secs_f64() * 1e3; self.tiempos[1] = t2 - t1; let mut s: Vec<RECT> = pintado.iter().map(a_px).collect(); let p = if nueva { DXGI_PRESENT_PARAMETERS::default() } else { DXGI_PRESENT_PARAMETERS { DirtyRectsCount: s.len() as u32, pDirtyRects: s.as_mut_ptr(), ..Default::default() } };
        g.sc.Present1(if self.toca.is_some() { 1 } else { 0 }, DXGI_PRESENT(0), &p).ok()?; self.tiempos[2] = reloj.elapsed().as_secs_f64() * 1e3 - t2;
        let ms = self.tiempos[1] + self.tiempos[2]; crate::anima::ha_costado(ms, !nueva); self.cuesta = ms; if !nueva && ms > crate::tarjeta::ATASCO && self.con_que() == "tarjeta" { self.fallos.apunta(&format!("un fotograma de {ms:.0} ms. {}", crate::tarjeta::cual(&self.g.as_ref().unwrap().sc))); } Ok(())
    } }

    /// Pinta esas partes y, si le toca, la zona de las luces. Lo del fotograma anterior también, que en este búfer no está. Dice qué ha pintado.
    fn pinta_partes(&self, g: &mut Tarjeta, partes: Vec<Rect>, luz: Option<(Id, Rect)>, todo: Rect, ahora: f64, justo: &dyn Fn(Rect) -> Rect) -> Result<Vec<Rect>> { unsafe {
        use crate::luces::{self, Luces}; let d: ID2D1RenderTarget = g.dc.cast()?; let p = self.pintor(&d, todo);
        // ¿sigue valiendo lo guardado?
        if let Some(l) = &mut g.luces { let vale = luz.is_none_or(|x| x == (l.id, l.zona)); if !vale || !partes.iter().fold(true, |si, r| l.ensucia(*r, ahora) && si) { g.luces = None; g.quietas = 0; } }
        else if let Some((id, zona)) = luz {
            if g.de_luces != zona || partes.iter().map(|r| luces::area(&r.corta(zona))).sum::<f32>() > luces::area(&zona) * 0.15 { g.quietas = 0; } else { g.quietas += 1; }
            if g.quietas >= luces::ESPERA && g.nombre == "tarjeta" && self.capas.borrow().is_empty() && self.recta(id) {
                let c = self.propios.borrow().cosas.get(&id).and_then(|p| if let Que::Aurora(a) = &p.que { a.quietos() } else { None });
                if let Some(c) = c { let mut l = Luces::nuevas(&g.dc, id, zona, self.escala, c)?; l.hornea(&g.dc, &p, self.raiz, &[zona], ahora)?; for r in &partes { l.ensucia(*r, ahora); } g.luces = Some(l); }
            }
        } else if partes.iter().map(|r| luces::area(&r.corta(g.de_luces))).sum::<f32>() > luces::area(&g.de_luces) * 0.15 { g.quietas = 0; }
        if let (Some(l), true) = (&mut g.luces, luz.is_some()) { let v = l.posados(ahora); if !v.is_empty() { let v: Vec<Rect> = v.into_iter().map(|r| justo(r).corta(l.zona)).collect(); l.hornea(&g.dc, &p, self.raiz, &v, ahora)?; } }
        if let Some(x) = luz { g.de_luces = x.1; }
        let (antes, antes_luz) = g.antes.take().unwrap_or((vec![todo], false)); let hay = luz.is_some() || antes_luz;
        let mut lista = partes.clone(); lista.extend(antes); let junto = g.luces.as_ref().filter(|_| hay);
        match junto { Some(l) => lista.extend(l.sucios.iter().map(|s| justo(s.0))), None if hay => lista.push(g.de_luces), None => {} } luces::junta(&mut lista);
        g.dc.BeginDraw(); let mut sale = Ok(());
        if let Some(l) = junto { let sitio = self.cajas.get(&l.id).map_or(Rect::default(), |c| c.sitio); sale = l.pinta(&g.dc, &p, sitio, self.a.animaciones); }
        for r in &lista { d.PushAxisAlignedClip(&D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }, D2D1_ANTIALIAS_MODE_ALIASED); d.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })); let x = self.pintor(&d, *r).pinta(self.raiz); d.PopAxisAlignedClip(); sale = sale.and(x); }
        let fin = g.dc.EndDraw(None, None); if let Some(l) = junto { lista.push(l.zona); } g.antes = Some((partes, luz.is_some())); fin?; sale?; Ok(lista)
    } }
    /// Nadie de fuera la gira, la escala ni le pone un efecto.
    fn recta(&self, id: Id) -> bool { let mut i = Some(id); while let Some(x) = i { let r = self.cajas.get(&x).map_or(Rect::default(), |c| c.sitio); if self.a.gira(x, r).is_some() || self.a.efecto(x).is_some() { return false; } i = self.a.e(x).padre; } true }

    // `Loaded`, `IsVisibleChanged`, `SizeChanged` y `ScrollChanged`; dice si ha avisado de algo
    fn avisa_colocados(&mut self) -> bool {
        if self.programa.is_none() { return false; } let n = self.a.n; let mut algo = false;
        for id in std::mem::take(&mut self.a.nacidos) { if self.a.vale(id) { for q in ["Loaded", "IsVisibleChanged"] { if self.a.vale(id) && self.a.maneja(id, q).is_some() && (q == "Loaded" || self.a.visible(id)) { self.avisa(id, q); algo = true; } } } }
        let mut v = std::mem::take(&mut self.a.medidos); v.retain(|x| self.a.vale(x.0)); for x in &mut v { let t = self.cajas.get(&x.0).map_or((0.0, 0.0), |c| (c.sitio.w, c.sitio.h)); if t != x.1 && t.0 > 0.0 && self.a.vale(x.0) { x.1 = t; self.avisa(x.0, "SizeChanged"); algo = true; } } v.append(&mut self.a.medidos); self.a.medidos = v;
        let mut c = std::mem::take(&mut self.corridos); c.dedup(); for id in c { if self.a.vale(id) && self.a.maneja(id, "ScrollChanged").is_some() { self.avisa(id, "ScrollChanged"); algo = true; } } let _ = n; algo
    }
    /// Pide que dentro de esos ms llegue `Programa::hora` con `cual` (si ya estaba pedida, cambia la hora).
    pub fn dentro_de(&mut self, ms: f64, cual: u32) { self.ya_no(cual); let t = self.ahora() + ms; self.citas.push((t, Cita::Programa(cual))); }
    pub fn ya_no(&mut self, cual: u32) { self.citas.retain(|c| c.1 != Cita::Programa(cual)); }
    pub fn espera_a(&self, cual: u32) -> bool { self.citas.iter().any(|c| c.1 == Cita::Programa(cual)) }
    pub fn con<R>(&mut self, f: impl FnOnce(&mut dyn Programa, &mut Ventana) -> R) -> Option<R> { let mut p = self.programa.take()?; let r = f(&mut *p, self); self.programa = Some(p); Some(r) }
    /// Lo agranda todo, como en un navegador.
    pub fn pon_zoom(&mut self, z: f32) { if z != self.zoom { self.escala = self.escala / self.zoom * z; self.zoom = z; self.a.cambia(); self.suelta(); } }
    /// Que se vuelvan a pedir esas imágenes la próxima vez.
    pub fn olvida_fotos(&self, cual: impl Fn(&str) -> bool) { self.album.olvida(cual); }
    pub fn a_la_vista_ya(&self) -> bool { self.visible && !self.apartada }
    /// Nadie la ve aunque siga puesta (sesión bloqueada, pantalla apagada, otro escritorio): ni se anima ni se pinta. Al volver, todo está al día.
    pub fn aparta(&mut self, si: bool) -> bool { let cambia = std::mem::replace(&mut self.apartada, si) != si; if cambia && !si { self.a.cambia(); } cambia }
    fn antes_toca(&mut self, ahora: f64) { let t = self.propios.borrow().cosas.values().filter_map(|p| p.toca).fold(f64::INFINITY, f64::min); if t.is_finite() { self.toca = Some(self.toca.map_or(t, |x| x.min(t)).max(ahora)); } }
    /// Las luces de color de detrás del contenido, en ese hueco: colores, transparencia y si cambian poco a poco. `todas`: las de la vista completa.
    pub fn aurora(&mut self, id: Id, todas: bool, colores: &[[u8; 3]], alfa: u8, fundido: bool) {
        let ahora = self.ahora(); let mut p = self.propios.borrow_mut(); let x = p.cosas.entry(id).or_insert_with(|| Propio::nuevo(Que::Aurora(Box::new(if todas { dibujos::Aurora::completa() } else { dibujos::Aurora::nueva() })))); if let Que::Aurora(a) = &mut x.que { a.colores(colores, alfa, fundido, ahora); } drop(p); self.a.repinta.push(id);
    }
    /// Cuántas imágenes faltan por llegar.
    pub fn faltan_fotos(&self) -> usize { self.album.faltan() }
    /// Pinta las imágenes que hayan llegado.
    pub fn recoge(&mut self) -> bool { let mut ids = self.album.recoge(self.g.as_ref().map(|g| &*g.dc)); ids.extend(self.taller.recoge()); let algo = !ids.is_empty(); self.a.repinta.extend(ids); if algo { self.llega_foto(); } algo }
    pub fn ahora(&self) -> f64 { self.reloj.elapsed().as_secs_f64() * 1e3 }
    /// Cuándo hay que volver a mirar esta ventana (ms desde que se abrió); `None` = hasta que pase algo.
    pub fn cuando(&self) -> Option<f64> { self.citas.iter().map(|c| c.0).chain(self.toca).reduce(f64::min) }
    /// El siguiente fotograma, si ya toca. Los avisos de lo que ha acabado van al programa.
    pub fn paso(&mut self) {
        if self.cumple_citas() { let _ = self.pinta(); }
        if self.toca.is_some_and(|t| self.ahora() >= t - 0.5) { if self.a_la_vista_ya() || !self.globos.is_empty() { let _ = self.pinta(); } else { self.toca = None; } }
        if !self.a.terminados.is_empty() { let v = std::mem::take(&mut self.a.terminados); if let Some(mut p) = self.programa.take() { for n in v { p.acabada(self, n); } self.programa = Some(p); let _ = self.pinta(); } }
    }

}

unsafe extern "system" fn recibe(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT { unsafe {
    let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *const RefCell<Ventana>;
    if let Some(Ok(mut v)) = p.as_ref().map(|v| v.try_borrow_mut()) { let v = &mut *v;
        let mut pinta = false; let mut listo = true; if matches!(m, WM_MOUSEFIRST..=WM_MOUSELAST | WM_KEYDOWN | WM_SYSKEYDOWN) { v.mira_teclas(); }
        let xy = |v: &Ventana| ((l.0 as i16) as f32 / v.escala, ((l.0 >> 16) as i16) as f32 / v.escala);
        // una ventanita: todo desde su esquina
        if h != v.hwnd { let Some(i) = v.globo(h) else { return DefWindowProcW(h, m, w, l) }; let e = v.globos[i].escala; let (x, y) = ((l.0 as i16) as f32 / e, ((l.0 >> 16) as i16) as f32 / e); let clase = v.globos[i].clase; match m {
            WM_CLOSE if clase == Clase::Fija => { let de = v.globos[i].de; v.avisa(de, "Closed"); } WM_MOVE if clase == Clase::Fija => v.globos[i].en = ((l.0 as i16) as i32, ((l.0 >> 16) as i16) as i32),
            WM_NCHITTEST if clase == Clase::Fija => { let mut p = POINT { x: (l.0 as i16) as i32, y: ((l.0 >> 16) as i16) as i32 }; let _ = ScreenToClient(h, &mut p); return LRESULT(v.coge(i, p.x as f32 / e, p.y as f32 / e) as isize); }
            WM_ACTIVATE if clase == Clase::Menu => { if w.0 & 0xffff == 0 { v.cierra_menus(); } } WM_KEYDOWN if clase == Clase::Menu => { v.tecla(w.0 as u32); }
            WM_MOUSEMOVE => { let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 }); v.raton_globo(i, x, y); }
            WM_MOUSELEAVE => { if v.arrastre.is_none() { v.menu_en = None; v.raton(-1.0, -1.0); } }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => { v.raton_globo(i, x, y); SetCapture(h); v.boton(true); } WM_LBUTTONUP => { let _ = ReleaseCapture(); v.boton(false); } WM_RBUTTONDOWN => { v.boton_derecho(true); } WM_RBUTTONUP => { v.boton_derecho(false); }
            WM_MOUSEWHEEL => { v.rueda(((w.0 >> 16) as i16) as f32 / 120.0); } WM_MOUSEACTIVATE if clase != Clase::Fija => return LRESULT(MA_NOACTIVATE as isize), WM_SETCURSOR => { SetCursor(LoadCursorW(None, v.cursor()).ok()); return LRESULT(1); } _ => return DefWindowProcW(h, m, w, l),
        } let _ = v.pinta(); return LRESULT(0); }
        match m {
            WM_SIZE => { if w.0 as u32 == SIZE_MINIMIZED { v.visible = false; v.suelta(); } else { v.visible |= IsWindowVisible(h).as_bool(); v.tam = ((l.0 & 0xffff) as u32, ((l.0 >> 16) & 0xffff) as u32); pinta = true; } v.con(|p, v| p.medida(v)); }
            WM_SHOWWINDOW => { v.visible = w.0 != 0; if !v.visible { v.suelta(); } else { /* escondida pudo cambiar de pantalla o de escala */ v.mide_ventana(); } v.con(|p, v| p.medida(v)); listo = false; }
            WM_DPICHANGED => { v.escala = (w.0 & 0xffff) as f32 / 96.0 * v.zoom; v.a.cambia(); v.suelta(); let r = *(l.0 as *const RECT); let hw = v.hwnd; let _ = SetWindowPos(hw, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
                // si el tamaño no cambia no llega otro aviso, y si llega mientras se atiende este se pierde: se mira y se pinta aquí
                let mut r = RECT::default(); if v.visible && GetClientRect(hw, &mut r).is_ok() && r.right > 0 && r.bottom > 0 { v.tam = (r.right as u32, r.bottom as u32); } v.con(|p, v| p.mensaje(v, m, w, l)); pinta = true; }
            WM_PAINT => { let _ = ValidateRect(Some(h), None); if v.tarjeta_perdida() { v.suelta(); } pinta = true; }
            WM_DISPLAYCHANGE => { if v.tarjeta_perdida() { v.suelta(); } v.periodo = periodo(h); v.con(|p, v| p.mensaje(v, m, w, l)); pinta = true; listo = false; }
            WM_ERASEBKGND => return LRESULT(1),
            AL_DIA => { v.al_dia(); pinta = true; }
            PASO => v.paso(), AVISO => { v.con(|p, v| p.aviso(v)); pinta = true; }
            WM_GETMINMAXINFO => { if v.minimo.0 > 0.0 { let i = &mut *(l.0 as *mut MINMAXINFO); i.ptMinTrackSize = POINT { x: (v.minimo.0 * v.escala / v.zoom) as i32, y: (v.minimo.1 * v.escala / v.zoom) as i32 }; } listo = false; }
            WM_CLOSE => { listo = v.con(|p, v| p.cierra(v)) == Some(false); pinta = true; }
            WM_XBUTTONDOWN => { let t = if (w.0 >> 16) & 0xffff == 1 { VK_BROWSER_BACK } else { VK_BROWSER_FORWARD }; v.con(|p, v| p.tecla(v, t.0 as u32)); pinta = true; }
            FOTOS => pinta = v.recoge(),
            // mientras se arrastra la ventana, el bucle es de Windows
            WM_ENTERSIZEMOVE => { SetTimer(Some(h), 1, 10, None); } WM_EXITSIZEMOVE => { v.periodo = periodo(h); let _ = KillTimer(Some(h), 1); v.con(|p, v| p.medida(v)); } WM_TIMER => v.paso(),
            WM_MOUSEMOVE => { let (x, y) = xy(v); if v.encima.is_empty() { let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 }); } pinta = v.raton(x, y); }
            WM_RBUTTONDOWN => { let (x, y) = xy(v); v.raton(x, y); v.boton_derecho(true); pinta = true; } WM_RBUTTONUP => { v.boton_derecho(false); pinta = true; }
            WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => { pinta = v.cierra_menus(); listo = v.con(|p, v| p.mensaje(v, m, w, l)).flatten().is_some(); pinta |= listo; }
            WM_ACTIVATE => { v.activa(w.0 & 0xffff != 0); pinta = true; listo = false; }
            WM_CAPTURECHANGED => { if v.llevando() && l.0 != h.0 as isize { v.tecla(VK_ESCAPE.0 as u32); pinta = true; } else if v.arrastre.is_some() && l.0 != h.0 as isize { v.boton(false); pinta = true; } }
            WM_SETCURSOR if l.0 & 0xffff == HTCLIENT as isize => { SetCursor(LoadCursorW(None, v.cursor()).ok()); return LRESULT(1); }
            WM_CHAR => { v.caracter(w.0 as u16); pinta = true; }
            WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION | WM_IME_ENDCOMPOSITION => { listo = v.ime(m, l); pinta = true; }
            WM_MOUSELEAVE => if v.arrastre.is_none() { pinta = v.raton(-1.0, -1.0); },
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => { let (x, y) = xy(v); v.raton(x, y); SetCapture(h); v.boton(true); pinta = true; }
            WM_LBUTTONUP => { let (x, y) = xy(v); let _ = ReleaseCapture(); v.raton(x, y); v.boton(false); pinta = true; }
            // con Ctrl, el zoom
            WM_MOUSEWHEEL if v.dedo.ctrl && !v.dedo.mayus && !v.dedo.alt && v.con(|p, v| p.mensaje(v, m, w, l)).flatten().is_some() => pinta = true,
            WM_MOUSEWHEEL => { let mut p = POINT { x: (l.0 as i16) as i32, y: ((l.0 >> 16) as i16) as i32 }; let _ = ScreenToClient(h, &mut p); v.raton(p.x as f32 / v.escala, p.y as f32 / v.escala); pinta = v.rueda(((w.0 >> 16) as i16) as f32 / 120.0); }
            WM_KEYDOWN | WM_SYSKEYDOWN => { listo = v.tecla(w.0 as u32) && m == WM_KEYDOWN; pinta = true; }
            _ => match v.con(|p, v| p.mensaje(v, m, w, l)).flatten() { Some(r) => { let _ = v.pinta(); return LRESULT(r); } None => listo = false },
        }
        // tardando en pintar, lo que se teclea o la rueda no esperan a un repintado cada uno: uno al final
        if pinta && v.cuesta > 40.0 && matches!(m, WM_MOUSEMOVE | WM_MOUSEWHEEL | WM_KEYDOWN | WM_CHAR) && GetQueueStatus(QS_INPUT | QS_POSTMESSAGE) >> 16 != 0 { v.toca = Some(v.ahora()); pinta = false; }
        if pinta { let _ = v.pinta(); } if listo { return LRESULT(0); }
    } else if !p.is_null() && matches!(m, WM_SIZE | WM_SHOWWINDOW | WM_DPICHANGED | WM_ACTIVATE) && VENTANAS.with(|l| l.borrow().contains(&h)) { let _ = PostMessageW(Some(h), AL_DIA, WPARAM(0), LPARAM(0)); }
    if m == WM_DESTROY && VENTANAS.with(|l| l.borrow().contains(&h)) { SetWindowLongPtrW(h, GWLP_USERDATA, 0); if VENTANAS.with(|l| { let mut l = l.borrow_mut(); l.retain(|x| *x != h); l.is_empty() }) { PostQuitMessage(0); } return LRESULT(0); }
    DefWindowProcW(h, m, w, l)
} }

/// Atiende las ventanas hasta que se cierre la última. En reposo el hilo está parado (0 % de procesador); con algo moviéndose, va al paso de la pantalla.
pub fn atiende() { unsafe { let mut m = MSG::default(); loop {
    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { if m.message == WM_QUIT { return; } let _ = TranslateMessage(&m); DispatchMessageW(&m); }
    let falta = pasa(); MsgWaitForMultipleObjectsEx(None, falta.map_or(u32::MAX, |f| f.max(0.0).round() as u32), QS_ALLINPUT, MWMO_INPUTAVAILABLE);
} } }
/// Da un paso a las ventanas que lo pidan y dice cuánto falta para el siguiente.
pub fn pasa() -> Option<f64> { unsafe {
    let v = VENTANAS.with(|l| l.borrow().clone()); let mut falta: Option<f64> = None;
    for h in v { SendMessageW(h, PASO, None, None); let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *const RefCell<Ventana>; if let Some(Ok(v)) = p.as_ref().map(|v| v.try_borrow()) { if let Some(t) = v.cuando() { let f = (t - v.ahora()).max(0.0); falta = Some(falta.map_or(f, |x| x.min(f))); } } } falta
} }
