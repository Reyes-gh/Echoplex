//! Lo que se abre por encima: menús, submenús, ayudas y ventanitas. Cada una es una ventana aparte, transparente por capas, pintada con el
//! procesador (son pequeñas) y creada solo mientras se ve. Sus elementos son del mismo árbol; sus sitios, desde su propia esquina.
use crate::{arbol::{Arbol, Id, V}, entrada::Cita, medir::{Colocador, Rect, Tam}, pintar::{Imagenes, Pintor}, ventana::{Mide, Ventana}, xaml::{Atr, Nodo}};
use std::rc::Rc;
use windows::{core::*, Win32::{Foundation::*, Graphics::{Direct2D::{Common::*, *}, Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, Gdi::*}, System::LibraryLoader::GetModuleHandleW, UI::{HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI}, WindowsAndMessaging::*}}};
use windows_numerics::Matrix3x2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Clase { Suelta, Menu, Ayuda, /** una ventana aparte, que se queda aunque se esconda la principal */ Fija }
/// Dónde se abre un menú.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Donde { Raton, Debajo(Id), Encima(Id), Derecha(Id) }
pub struct Globo { /** el `Popup`, el `ContextMenu` o el `ToolTip` */ pub de: Id, pub raiz: Id, pub hwnd: HWND, pub clase: Clase, donde: Donde, dc: HDC, mapa: HBITMAP, puntos: *mut u8, pub tam: (i32, i32), pub en: (i32, i32), quiere: Option<(i32, i32)>, nacido: f64, raton: (i32, i32), fina: bool, visible: bool, opaco: u8, /** la de su pantalla, que puede no ser la de la ventana grande (con el zoom) */ pub escala: f32, /** el menú de la bandeja: en la pantalla del ratón */ solo: bool }
impl Drop for Globo { fn drop(&mut self) { unsafe { let _ = DestroyWindow(self.hwnd); if !self.dc.is_invalid() { let _ = DeleteDC(self.dc); } if !self.mapa.is_invalid() { let _ = DeleteObject(self.mapa.into()); } } } }
/// Lo que tarda en aparecer (`Popup.AnimationDelay`).
const APARECE: f64 = 150.0;

#[derive(Default)]
pub struct Taller { d: Option<ID2D1DCRenderTarget>, sombras: crate::pintar::Sombras, pinceles: crate::pintar::Pinceles, propios: std::cell::RefCell<crate::propios::Propios>, /** las fotos de las ventanas aparte: las de la principal son de la tarjeta */ pub(crate) album: Option<crate::fotos::Album> }
impl Taller { pub(crate) fn recoge(&self) -> Vec<Id> { let d = self.d.as_ref().and_then(|d| d.cast::<ID2D1RenderTarget>().ok()); self.album.as_ref().map_or(vec![], |a| a.recoge(d.as_ref())) } }
struct Sin; impl Imagenes for Sin { fn natural(&self, _: &V) -> Tam { Tam::default() } fn mapa(&self, _: &ID2D1RenderTarget, _: &V, _: Tam, _: &str, _: Id) -> Option<(ID2D1Bitmap, Tam)> { None } }

impl Arbol {
    /// La raíz de la ventana en la que está: la principal o lo de dentro de un `Popup`.
    pub fn cima(&self, id: Id) -> Id { let mut i = id; while let Some(p) = self.e(i).padre { if self.es(p, "Popup") { break; } i = p; } i }
}

impl Ventana {
    pub fn globo(&self, h: HWND) -> Option<usize> { self.globos.iter().position(|g| g.hwnd == h) }
    fn globo_de(&self, id: Id) -> Option<usize> { let r = self.a.cima(id); self.globos.iter().position(|g| g.raiz == r) }
    /// El sitio de un elemento en la pantalla, en píxeles.
    pub fn en_pantalla(&self, id: Id) -> RECT {
        let mut r = self.cajas.get(&id).map_or(Rect::default(), |c| c.sitio); let mut a = Some(id); while let Some(i) = a { if let Some(c) = self.cajas.get(&i) { if let Some(m) = self.a.gira(i, c.sitio) { r = crate::efectos::envuelve(&m, r); } } a = self.a.e(i).padre.filter(|p| !self.a.es(*p, "Popup")); }
        let (o, k) = match self.globo_de(id) { Some(g) => (self.globos[g].en, self.globos[g].escala), None => { let mut p = POINT::default(); let _ = unsafe { ClientToScreen(self.hwnd, &mut p) }; ((p.x, p.y), self.escala) } }; let e = |v: f32| (v * k).round() as i32;
        RECT { left: o.0 + e(r.x), top: o.1 + e(r.y), right: o.0 + e(r.x + r.w), bottom: o.1 + e(r.y + r.h) }
    }

    /// Abre un menú con esos elementos (`Header`, `Tag`, `InputGestureText`, `IsEnabled`, `IsChecked`, `Items`; los de tipo `Separator`, una raya).
    pub fn abre_menu(&mut self, cosas: V, donde: Donde) {
        self.cierra_menus(); let n = self.nodo_suelto("ContextMenu", Some(("ItemsSource", crate::listas::enlaza("")))); let id = self.a.crea(&n, None, Some(cosas)); self.abre(id, id, Clase::Menu, donde);
    }
    /// Un menú sin la ventana delante (el del icono de la bandeja): se activa él, para que un clic en cualquier otro sitio lo cierre.
    pub fn abre_menu_solo(&mut self, cosas: V) { self.abre_menu(cosas, Donde::Raton); if let Some(g) = self.globos.last_mut() { g.solo = true; } let _ = self.pinta(); if let Some(g) = self.globos.last() { let _ = unsafe { SetForegroundWindow(g.hwnd) }; } }
    /// Una ventana pequeña aparte, con esa esquina en la pantalla. Se arrastra por donde no haya nada que pulsar; al pedir que se cierre, `Closed`.
    pub fn abre_ventanita(&mut self, n: &Rc<Nodo>, datos: V, titulo: &str, en: (i32, i32)) -> Id {
        let id = self.a.crea(n, None, Some(datos)); self.abre(id, id, Clase::Fija, Donde::Raton); if let Some(g) = self.globos.last_mut().filter(|g| g.de == id) { g.en = en; unsafe { let _ = SetWindowTextW(g.hwnd, &HSTRING::from(titulo)); } } id
    }
    /// La escala de la pantalla en la que está ese punto, con el zoom.
    pub fn escala_en(&self, (x, y): (i32, i32)) -> f32 { let (mut a, mut b) = (96, 96); let _ = unsafe { GetDpiForMonitor(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut a, &mut b) }; a.max(96) as f32 / 96.0 * self.zoom }
    // la esquina no se mueve al cambiar de tamaño: si se mirara el centro, entre dos pantallas podría ir y venir. Lo que se abre desde otra va con la suya
    fn escala_de(&self, g: &Globo) -> f32 {
        if g.clase == Clase::Fija { let en = g.quiere.unwrap_or(g.en); return self.escala_en((en.0 + 40, en.1 + 40)); } if g.solo { return self.escala_en(g.raton); }
        let de = match g.donde { Donde::Debajo(q) | Donde::Encima(q) | Donde::Derecha(q) => Some(q), Donde::Raton => self.a.e(g.de).padre.or(self.ayuda.filter(|_| g.clase == Clase::Ayuda)) };
        de.filter(|q| self.a.vale(*q)).and_then(|q| self.globo_de(q)).map_or(self.escala, |i| self.globos[i].escala)
    }
    pub fn ventanita(&self, id: Id) -> Option<&Globo> { self.globos.iter().find(|g| g.de == id) }
    pub fn mueve_ventanita(&mut self, id: Id, en: (i32, i32)) { if let Some(g) = self.globos.iter_mut().find(|g| g.de == id) { g.quiere = Some(en); } }
    pub fn cierra_ventanita(&mut self, id: Id) { if let Some(i) = self.globos.iter().position(|g| g.de == id) { self.cierra_globo(i); } }
    /// Lo que hay bajo el ratón en una ventana aparte: algo que pulsar o por donde arrastrarla.
    pub(crate) fn coge(&self, i: usize, x: f32, y: f32) -> u32 { let v = self.debajo_de(self.globos[i].raiz, x, y); if v.is_empty() || v.iter().any(|i| ["Button", "Thumb", "TextBox"].iter().any(|t| self.a.es(*i, t))) { HTCLIENT } else { HTCAPTION } }
    fn nodo_suelto(&mut self, tipo: &str, atr: Option<(&str, Atr)>) -> Rc<Nodo> { let n = &mut self.a.nombres; Rc::new(Nodo { tipo: n.de(tipo), atrs: atr.into_iter().map(|(k, v)| (n.de(k), v)).collect(), hijos: vec![], texto: None, linea: 0 }) }
    pub(crate) fn abre_ayuda(&mut self, de: Id) {
        if !self.a.vale(de) || !self.a.visible(de) { return; } let v = self.a.nombres.busca("ToolTip").map_or(V::Nada, |n| self.a.valor(de, n)); if v.vacio() { return; }
        let id = match v { V::Nodo(n) => { let d = self.a.datos(de); self.a.crea(&n, None, Some(d)) } v => { let n = self.nodo_suelto("ToolTip", Some(("Content", Atr::Texto(v.texto())))); self.a.crea(&n, None, None) } };
        self.cierra_ayuda(); self.ayuda = Some(de); self.abre(id, id, Clase::Ayuda, Donde::Raton);
    }
    pub(crate) fn cierra_ayuda(&mut self) { self.ayuda = None; if let Some(i) = self.globos.iter().position(|g| g.clase == Clase::Ayuda) { let g = self.globos.remove(i); self.a.quita(g.de); self.ayuda_cerrada = self.ahora(); } self.limpia_taller(); }
    /// Cierra los menús y las ventanitas que se cierran solas.
    pub fn cierra_menus(&mut self) -> bool {
        let hay = self.hay_menus(); self.citas.retain(|c| !matches!(c.1, Cita::Submenu(..)));
        while let Some(i) = self.globos.iter().rposition(|g| !matches!(g.clase, Clase::Ayuda | Clase::Fija) && !self.se_queda(g.de)) { self.cierra_globo(i); } hay
    }
    pub fn hay_menus(&self) -> bool { self.globos.iter().any(|g| !matches!(g.clase, Clase::Ayuda | Clase::Fija) && !self.se_queda(g.de)) }
    fn se_queda(&self, id: Id) -> bool { self.a.es(id, "Popup") && self.a.e(id).dueno.is_none() && self.a.nombres.busca("StaysOpen").is_none_or(|n| self.a.valor(id, n).texto().as_ref() != "False") }
    pub(crate) fn cierra_globo(&mut self, i: usize) {
        let g = self.globos.remove(i); if !self.a.vale(g.de) { return; }
        // lo que había abierto desde dentro, también
        while let Some(j) = self.globos.iter().position(|x| self.a.vale(x.de) && self.a.e(x.de).padre.is_some() && self.a.cima(x.de) == g.raiz) { self.cierra_globo(j); }
        if g.clase == Clase::Menu { if self.a.es(g.de, "Popup") { if let Some(d) = self.a.e(g.de).dueno { self.a.cambia_estado(d, "IsSubmenuOpen", |e| e.abierto = false); self.a.toca(d); } self.a.vacia(g.de); } else { self.a.quita(g.de); } }
        else if g.clase == Clase::Fija { self.a.quita(g.de); }
        else { let n = self.a.nombres.de("IsOpen"); self.a.pon(g.de, n, V::Si(false)); self.avisa(g.de, "Closed"); }
        self.limpia_taller();
    }
    fn limpia_taller(&mut self) { if self.globos.is_empty() { self.taller = Default::default(); } }

    fn abre(&mut self, de: Id, raiz: Id, clase: Clase, donde: Donde) {
        let fija = clase == Clase::Fija; let ex = WS_EX_LAYERED | WS_EX_TOPMOST | if fija { WS_EX_APPWINDOW } else { WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE } | if clase == Clase::Ayuda { WS_EX_TRANSPARENT } else { WINDOW_EX_STYLE(0) };
        let Ok(hwnd) = (unsafe { GetModuleHandleW(None).and_then(|m| CreateWindowExW(ex, w!("Echoplex.Ventana"), None, WS_POPUP, 0, 0, 1, 1, (!fija).then_some(self.hwnd), None, Some(m.into()), None)) }) else { return };
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, GetWindowLongPtrW(self.hwnd, GWLP_USERDATA)); } let mut p = POINT::default(); let _ = unsafe { GetCursorPos(&mut p) };
        // letra fina de colores solo donde el diseño dice que el fondo es opaco
        let fina = clase != Clase::Ayuda && { let k = self.a.nombres.busca("RenderOptions.ClearTypeHint"); let mut v = vec![raiz]; let mut hay = false; while let Some(i) = v.pop() { if k.is_some_and(|k| self.a.e(i).nodo.atr(k).is_some()) { hay = true; break; } v.extend(&self.a.e(i).hijos); } hay };
        self.globos.push(Globo { de, raiz, hwnd, clase, donde, dc: HDC::default(), mapa: HBITMAP::default(), puntos: std::ptr::null_mut(), tam: (0, 0), en: (0, 0), quiere: None, nacido: self.ahora(), raton: (p.x, p.y), fina, visible: false, opaco: 0, escala: self.escala, solo: false });
    }
    // las que el diseño abre y cierra (`IsOpen`)
    fn mira_popups(&mut self) {
        let Some(k) = self.a.nombres.busca("IsOpen") else { return }; self.a.popups.retain(|_| true); let v: Vec<Id> = self.a.popups.iter().copied().filter(|i| self.a.vale(*i)).collect(); self.a.popups.clone_from(&v);
        for id in v { let si = self.a.valor(id, k).si(); let ya = self.globos.iter().position(|g| g.de == id);
            if si && ya.is_none() { self.a.llena_popup(id); let Some(r) = self.a.e(id).hijos.first().copied() else { continue }; let sub = self.a.e(id).dueno.is_some_and(|d| self.a.es(d, "MenuItem")); let q = self.destino(id); let d = match self.a.nombres.busca("Placement").map(|n| self.a.valor(id, n).texto()).as_deref() { Some("Top") => Donde::Encima(q), Some("Right") => Donde::Derecha(q), Some("Mouse" | "MousePoint") => Donde::Raton, _ => Donde::Debajo(q) }; self.abre(id, r, if sub { Clase::Menu } else { Clase::Suelta }, d); }
            else if let (false, Some(i)) = (si, ya) { self.cierra_globo(i); } }
    }
    // a qué se pega: `PlacementTarget="{Binding ElementName=…}"` o su padre
    fn destino(&self, id: Id) -> Id {
        if let Some(Atr::Ext(x)) = self.a.nombres.busca("PlacementTarget").and_then(|n| self.a.e(id).nodo.atr(n)) { if let Some(Atr::Texto(t)) = x.clave("ElementName") { if let Some(q) = self.a.con_nombre(id, t) { return q; } } } self.a.e(id).padre.unwrap_or(id)
    }

    /// Coloca y pinta las que estén abiertas. Devuelve cuánto falta para el siguiente fotograma de alguna.
    pub(crate) fn pinta_globos(&mut self, ahora: f64, movidos: &[Id]) -> Result<Option<f64>> {
        self.mira_popups(); let mut falta = None; let mut i = 0;
        while i < self.globos.len() {
            if !self.a.vale(self.globos[i].de) { self.globos.remove(i); continue; }
            let raiz = self.globos[i].raiz; if !self.a.vale(raiz) { self.cierra_globo(i); continue; } let zona_max = self.pantalla(&self.globos[i]); let e = self.escala_de(&self.globos[i]); let otra = std::mem::replace(&mut self.globos[i].escala, e) != e; if otra { self.a.cambia(); } let max = Tam { w: (zona_max.right - zona_max.left) as f32 / e, h: (zona_max.bottom - zona_max.top) as f32 / e };
            let mut zona: Option<Rect> = None; let mut mas = |r: Rect| if !r.vacio() { zona = Some(zona.map_or(r, |z| z.une(r))); }; for m in movidos { if self.a.vale(*m) && self.a.cima(*m) == raiz { if let Some(r) = self.a.e(*m).pintada.get() { mas(r); } mas(self.a.huella(&self.cajas, *m)); } }
            let mide = Mide(&self.letras, &self.album); let mut c = Colocador::nuevo(&mut self.a, &mide, e); c.cajas = std::mem::take(&mut self.cajas); c.bajado = std::mem::take(&mut self.bajado); let q = c.suelto(raiz, max); if let Some(z) = c.zona { mas(z); } if otra { mas(Rect { x: 0.0, y: 0.0, w: q.w, h: q.h }); } self.cajas = std::mem::take(&mut c.cajas); self.bajado = std::mem::take(&mut c.bajado); drop(c);
            let tam = (((q.w * e).ceil() as i32).max(1), ((q.h * e).ceil() as i32).max(1)); let todo = Rect { x: 0.0, y: 0.0, w: q.w, h: q.h };
            if tam != self.globos[i].tam { self.lienzo(i, tam)?; zona = Some(todo); }
            if let Some(z) = zona { let z = z.corta(todo); if !z.vacio() { self.pinta_globo(i, z)?; } }
            let en = self.coloca_globo(i); let animado = self.a.animaciones; let g = &mut self.globos[i]; let k = if animado && g.clase != Clase::Fija { ((ahora - g.nacido) / APARECE).clamp(0.0, 1.0) } else { 1.0 }; let op = (k * 255.0).round() as u8; if k < 1.0 { falta = Some(0.0); }
            if zona.is_some() || en != g.en || op != g.opaco { g.en = en; g.quiere = None; g.opaco = op; unsafe {
                let b = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: op, AlphaFormat: AC_SRC_ALPHA as u8 };
                UpdateLayeredWindow(g.hwnd, None, Some(&POINT { x: en.0, y: en.1 }), Some(&SIZE { cx: tam.0, cy: tam.1 }), Some(g.dc), Some(&POINT::default()), COLORREF(0), Some(&b), ULW_ALPHA)?; if !g.visible { g.visible = true; if !self.a_oscuras { let _ = ShowWindow(g.hwnd, SW_SHOWNOACTIVATE); } }
            } }
            i += 1;
        }
        Ok(falta)
    }
    fn lienzo(&mut self, i: usize, tam: (i32, i32)) -> Result<()> { unsafe {
        let g = &mut self.globos[i]; if g.dc.is_invalid() { g.dc = CreateCompatibleDC(None); }
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: tam.0, biHeight: -tam.1, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() }; let mut p = std::ptr::null_mut();
        let m = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut p, None, 0)?; SelectObject(g.dc, m.into()); if !g.mapa.is_invalid() { let _ = DeleteObject(g.mapa.into()); } g.mapa = m; g.puntos = p as *mut u8; g.tam = tam; Ok(())
    } }
    fn pinta_globo(&mut self, i: usize, z: Rect) -> Result<()> { unsafe {
        let g = &self.globos[i]; let e = g.escala; let dpi = 96.0 * e;
        if self.taller.d.is_none() { let d = self.f2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: dpi, dpiY: dpi, ..Default::default() })?; self.letras.como_wpf(&d)?; self.taller.d = Some(d); }
        if g.clase == Clase::Fija && self.taller.album.is_none() { self.taller.album = self.album.otro(self.hwnd).ok(); } let fotos: &dyn Imagenes = match &self.taller.album { Some(a) if g.clase == Clase::Fija => a, _ => &Sin };
        let d = self.taller.d.clone().unwrap(); d.BindDC(g.dc, &RECT { left: 0, top: 0, right: g.tam.0, bottom: g.tam.1 })?; d.SetDpi(dpi, dpi); d.SetTextAntialiasMode(if g.fina { D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE } else { D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE });
        // en píxeles enteros
        let f = |v: f32| (v * e).floor() / e; let c = |v: f32| (v * e).ceil() / e; let z = Rect { x: f(z.x), y: f(z.y), w: c(z.x + z.w) - f(z.x), h: c(z.y + z.h) - f(z.y) };
        let rt: ID2D1RenderTarget = d.cast()?; rt.BeginDraw(); rt.SetTransform(&Matrix3x2::identity()); rt.PushAxisAlignedClip(&D2D_RECT_F { left: z.x, top: z.y, right: z.x + z.w, bottom: z.y + z.h }, D2D1_ANTIALIAS_MODE_ALIASED); rt.Clear(None);
        let hecho = Pintor { a: &self.a, cajas: &self.cajas, letras: &self.letras, d: &rt, imagenes: fotos, zona: z, sombras: &self.taller.sombras, pinceles: &self.taller.pinceles, propios: &self.taller.propios, capas: &Default::default(), editores: &self.editores }.pinta(g.raiz); rt.PopAxisAlignedClip(); let fin = rt.EndDraw(None, None); if fin.is_err() { self.taller = Default::default(); } fin?; hecho
    } }
    /// Copia de lo pintado en una ventanita, para las pruebas.
    pub fn copia_globo(&self, i: usize) -> (i32, i32, Vec<u8>) { let g = &self.globos[i]; unsafe { let _ = GdiFlush(); (g.tam.0, g.tam.1, std::slice::from_raw_parts(g.puntos, (g.tam.0 * g.tam.1 * 4) as usize).to_vec()) } }

    // los menús y las ayudas no tapan la barra de tareas
    fn pantalla(&self, g: &Globo) -> RECT { unsafe { let p = match g.donde { Donde::Raton => POINT { x: g.raton.0, y: g.raton.1 }, Donde::Debajo(q) | Donde::Encima(q) | Donde::Derecha(q) => { let r = if self.a.vale(q) { self.en_pantalla(q) } else { RECT::default() }; POINT { x: r.left, y: r.top } } }; let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }; let _ = GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut m); if g.clase == Clase::Suelta { m.rcMonitor } else { m.rcWork } } }
    fn coloca_globo(&self, i: usize) -> (i32, i32) {
        let g = &self.globos[i]; if g.clase == Clase::Fija { return g.quiere.unwrap_or(g.en); } let m = self.pantalla(g); let (w, h) = g.tam; let k = |p: &str| (self.a.nombres.busca(p).and_then(|n| self.a.valor(g.de, n).num()).unwrap_or(0.0) as f32 * g.escala).round() as i32; let (ox, oy) = if self.a.es(g.de, "Popup") { (k("HorizontalOffset"), k("VerticalOffset")) } else { (0, 0) };
        sitio(g.donde, match g.donde { Donde::Raton => { let alto = if g.clase == Clase::Ayuda { (20.0 * g.escala) as i32 } else { 0 }; RECT { left: g.raton.0, top: g.raton.1, right: g.raton.0, bottom: g.raton.1 + alto } } Donde::Debajo(q) | Donde::Encima(q) | Donde::Derecha(q) => if self.a.vale(q) { self.en_pantalla(q) } else { return g.en } }, (w, h), (ox, oy), m)
    }
}
/// Como WPF: donde se pide y, si no cabe, al otro lado; y nunca fuera de la pantalla.
fn sitio(donde: Donde, d: RECT, (w, h): (i32, i32), (ox, oy): (i32, i32), m: RECT) -> (i32, i32) {
    let (mut x, mut y) = match donde { Donde::Raton | Donde::Debajo(_) => (d.left + ox, d.bottom + oy), Donde::Encima(_) => (d.left + ox, d.top - h + oy), Donde::Derecha(_) => (d.right + ox, d.top + oy) };
    match donde {
        Donde::Raton | Donde::Debajo(_) => { if y + h > m.bottom && d.top - h - oy >= m.top { y = d.top - h - oy; } if donde == Donde::Raton && x + w > m.right && d.left - w >= m.left { x = d.left - w; } }
        Donde::Encima(_) => if y < m.top && d.bottom - oy + h <= m.bottom { y = d.bottom - oy; },
        Donde::Derecha(_) => if x + w > m.right && d.left - w - ox >= m.left { x = d.left - w - ox; },
    }
    (x.min(m.right - w).max(m.left), y.min(m.bottom - h).max(m.top))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn se_dan_la_vuelta_si_no_caben() {
        let m = RECT { left: 0, top: 0, right: 1000, bottom: 800 }; let b = RECT { left: 100, top: 700, right: 200, bottom: 740 }; let id = Id(0);
        assert_eq!(sitio(Donde::Debajo(id), b, (300, 200), (0, 0), m), (100, 500)); assert_eq!(sitio(Donde::Encima(id), b, (300, 200), (-150, -4), m), (0, 496));
        assert_eq!(sitio(Donde::Derecha(id), RECT { left: 700, top: 10, right: 950, bottom: 40 }, (260, 100), (-4, -10), m), (444, 0)); assert_eq!(sitio(Donde::Raton, RECT { left: 900, top: 100, right: 900, bottom: 100 }, (260, 100), (0, 0), m), (640, 100));
    }
}
