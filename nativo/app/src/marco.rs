//! El marco de la ventana: tamaño guardado, icono, colores de la barra de título y la barra de arriba de Neoplex, que la sustituye.
use crate::app::app;
use crate::mando::{id, pon};
use crate::modelos::t;
use datos::ajustes::Ajustes;
use motor::arbol::{Id, V};
use motor::ventana::Ventana;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

/// La barra de título la pinta la app.
static PROPIA: AtomicBool = AtomicBool::new(false);
const ALTO: f64 = 48.0;

/// El tamaño guardado, en el centro de la pantalla principal.
pub fn sitio(s: &Ajustes) -> (i32, i32, i32, i32) {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let k = GetDpiForSystem().max(96) as f64 / 96.0;
        let mut z = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut z as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let (w, h) = (((s.width.max(1000.0) * k) as i32).min(z.right - z.left), ((s.height.max(640.0) * k) as i32).min(z.bottom - z.top));
        (z.left + (z.right - z.left - w) / 2, z.top + (z.bottom - z.top - h) / 2, w, h)
    }
}
pub fn estilo(_s: &Ajustes) -> WINDOW_STYLE {
    WS_OVERLAPPEDWINDOW
}

pub fn monta(v: &mut Ventana, s: &Ajustes, prueba: bool) {
    v.minimo = (1000.0, 640.0);
    unsafe {
        if let Ok(h) = GetModuleHandleW(None) {
            for (cual, m) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
                let n = GetSystemMetrics(m);
                if let Ok(i) = LoadImageW(Some(h.into()), PCWSTR(1 as _), IMAGE_ICON, n, n, LR_DEFAULTCOLOR) {
                    SendMessageW(v.hwnd, WM_SETICON, Some(WPARAM(cual as usize)), Some(LPARAM(i.0 as isize)));
                }
            }
        }
        let _ = SetWindowSubclass(v.hwnd, Some(recibe), 1, 0);
    }
    if s.zoom != 1.0 {
        crate::mando::zoom(v, s.zoom, false);
    }
    if let Some(p) = id(v, "RightPanel") {
        pon(v, p, "Width", V::Num(s.right_panel_width.clamp(180.0, 640.0)));
    }
    lateral(v, s, Some(s.sidebar_width));
    if !prueba {
        barra(v);
        marco(v);
    } else if app().arriba() {
        alto_de_barra(v, true);
    }
    v.a.cambia();
}

/// La escala del menú de la izquierda (Neoplex) y lo que puede medir. Sin `ancho`, el que tiene: crece o mengua con la escala.
pub fn lateral(v: &mut Ventana, s: &Ajustes, ancho: Option<f64>) {
    thread_local! { static ANTES: std::cell::Cell<f64> = const { std::cell::Cell::new(1.0) }; }
    let k = if s.neoplex && s.neo_big_sidebar { s.neo_sidebar_scale } else { 1.0 };
    let antes = ANTES.replace(k);
    if let Some(d) = id(v, "SidebarDock") {
        let x = format!(r#"<ScaleTransform xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" ScaleX="{k}" ScaleY="{k}"/>"#);
        if let Ok(n) = motor::xaml::leer(&x, &mut v.a.nombres) {
            pon(v, d, "LayoutTransform", V::Nodo(std::rc::Rc::new(n)));
        }
    }
    let Some(r) = rejilla(v) else { return };
    let sin_cortar = s.neoplex && s.neo_sidebar_fit;
    let min = if sin_cortar { (210.0 * k).max((lo_que_ocupa(v) * k).ceil() + 1.0) } else { 210.0 * k };
    let max = (if sin_cortar { 560.0 } else { 440.0 } * k).max(min);
    let w = ancho.unwrap_or_else(|| v.lee_pista(r, true, 0, "Width") * k / antes);
    v.pon_pista(r, true, 0, "MinWidth", min);
    v.pon_pista(r, true, 0, "MaxWidth", max);
    v.pon_pista(r, true, 0, "Width", w.clamp(min, max));
    cabe(v);
}
/// Con la ventana pequeña o mucho zoom no caben el menú, el centro y el panel: se saldrían por la derecha, con el buscador debajo de
/// los botones de la ventana. Mientras falte sitio, primero cede el panel y luego el centro; lo que se guarda no cambia.
pub fn cabe(v: &mut Ventana) {
    let (Some(r), Some(p)) = (rejilla(v), id(v, "RightPanel")) else { return };
    if v.tam.0 == 0 { return; }
    let queda = v.tam.0 as f64 / v.escala as f64 - v.lee_pista(r, true, 0, "Width");
    let max = (queda - 480.0).clamp(180.0, 640.0);
    let n = v.a.nombres.de("MaxWidth");
    if v.a.valor(p, n).num() != Some(max) {
        pon(v, p, "MaxWidth", V::Num(max));
        v.a.toca(p);
    }
    let panel = if v.a.visible(p) { ancho_del_panel(v).unwrap_or(330.0).min(max) } else { 0.0 };
    let medio = (queda - panel).clamp(160.0, 480.0);
    if v.lee_pista(r, true, 1, "MinWidth") != medio {
        v.pon_pista(r, true, 1, "MinWidth", medio);
    }
}
/// El que se ha elegido, aunque ahora no quepa.
fn ancho_del_panel(v: &Ventana) -> Option<f64> {
    v.a.valor(id(v, "RightPanel")?, v.a.nombres.busca("Width")?).num()
}
/// El acceso más largo del menú de los que se ven, sin cortarse, con la barra de desplazamiento (a escala 1).
fn lo_que_ocupa(v: &Ventana) -> f64 {
    let lados = |i: Id, p: &str| v.a.nombres.busca(p).and_then(|n| motor::valor::cuatro(&v.a.valor(i, n).texto())).map_or(0.0, |c| (c.0 + c.2) as f64);
    let accesos = ["NavHomeButton", "NavSearchButton", "NavFavButton", "NavHistoryButton", "NavRecentButton", "LastNavButton", "NavArtistsButton", "NavAlbumsButton", "NavGenresButton", "NavFoldersButton"];
    accesos.iter().filter_map(|n| id(v, n)).filter(|b| v.a.visible(*b)).filter_map(|b| Some((b, v.dentro(b, "DockPanel")?))).map(|(b, p)| {
        let cosas: Vec<Id> = v.a.e(p).hijos.iter().copied().filter(|i| v.a.visible(*i)).collect();
        let w: f64 = cosas.iter().map(|i| lados(*i, "Margin") + v.a.nombres.busca("Width").and_then(|n| v.a.valor(*i, n).num()).filter(|w| w.is_finite()).unwrap_or_else(|| v.ancho_en_negrita(*i).ceil() + 2.0)).sum();
        // «Buscar … Ctrl+K»: algo de aire entre el nombre y lo de la derecha
        w + 12.0 * cosas.len().saturating_sub(2) as f64 + lados(b, "Padding") + lados(b, "Margin")
    }).fold(0.0, f64::max) + 12.0
}
/// El ancho de serie del menú, con su escala.
pub fn lateral_de_serie(v: &mut Ventana) {
    let s = app().ajustes.borrow().clone();
    let k = if s.neoplex && s.neo_big_sidebar { s.neo_sidebar_scale } else { 1.0 };
    lateral(v, &s, Some(260.0 * k));
    v.a.cambia();
}
/// La que lleva la barra de arriba y las columnas.
fn rejilla(v: &Ventana) -> Option<motor::arbol::Id> {
    v.a.e(id(v, "SidebarSplitter")?).padre
}
fn alto_de_barra(v: &mut Ventana, si: bool) {
    if let Some(r) = rejilla(v) {
        v.pon_pista(r, false, 0, "Height", if si { ALTO } else { 0.0 });
    }
    if let Some(b) = id(v, "CaptionButtons") {
        pon(v, b, "Visibility", t(if si { "Visible" } else { "Collapsed" }));
    }
    v.a.cambia();
}

/// Pone o quita la barra de Windows, según Neoplex.
pub fn barra(v: &mut Ventana) {
    // a toda la pantalla no lleva ninguna: se pondrá al volver
    if app().completa.pantalla.get() {
        return;
    }
    let si = app().arriba();
    PROPIA.store(si, Relaxed);
    alto_de_barra(v, si);
    unsafe {
        // un píxel de cristal abajo: Windows sigue dibujando la sombra
        let m = MARGINS { cyBottomHeight: si as i32, ..Default::default() };
        let _ = DwmExtendFrameIntoClientArea(v.hwnd, &m);
        let _ = SetWindowPos(v.hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let mut r = RECT::default();
        if GetClientRect(v.hwnd, &mut r).is_ok() {
            v.tam = (r.right as u32, r.bottom as u32);
        }
    }
}

/// Los colores del tema en la barra de título.
pub fn marco(v: &mut Ventana) {
    let x = datos::temas::tema(&app().ajustes.borrow().theme);
    let oscuro = x.oscuro as i32;
    let c = ((x.barra & 0xff) << 16) | (x.barra & 0xff00) | (x.barra >> 16 & 0xff);
    unsafe {
        let _ = DwmSetWindowAttribute(v.hwnd, DWMWINDOWATTRIBUTE(20), &oscuro as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(v.hwnd, DWMWINDOWATTRIBUTE(35), &c as *const _ as _, 4);
    }
}

/// Sin marco y en toda la pantalla (tapa también la barra de tareas), o como estaba antes.
pub fn pantalla(v: &mut Ventana, si: bool) {
    thread_local! { static ANTES: std::cell::Cell<Option<(isize, WINDOWPLACEMENT)>> = const { std::cell::Cell::new(None) }; }
    unsafe {
        if si {
            let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let e = GetWindowLongPtrW(v.hwnd, GWL_STYLE);
            if GetWindowPlacement(v.hwnd, &mut p).is_err() || !GetMonitorInfoW(MonitorFromWindow(v.hwnd, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
                return;
            }
            ANTES.set(Some((e, p)));
            PROPIA.store(false, Relaxed);
            SetWindowLongPtrW(v.hwnd, GWL_STYLE, (e & !(WS_OVERLAPPEDWINDOW.0 as isize) & !(WS_MAXIMIZE.0 as isize)) | WS_POPUP.0 as isize);
            let r = m.rcMonitor;
            let _ = SetWindowPos(v.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE);
            alto_de_barra(v, false);
        } else if let Some((e, p)) = ANTES.take() {
            SetWindowLongPtrW(v.hwnd, GWL_STYLE, e);
            let _ = SetWindowPlacement(v.hwnd, &p);
            if e as u32 & WS_CAPTION.0 == WS_CAPTION.0 { barra(v); marco(v) } else { alto_de_barra(v, app().arriba()) }
            cambia_estado(v);
        }
        let mut r = RECT::default();
        if GetClientRect(v.hwnd, &mut r).is_ok() {
            v.tam = (r.right as u32, r.bottom as u32);
        }
    }
}

/// Enseña la ventana como estaba (también si estaba minimizada) y la pone delante.
pub fn ensena(v: &mut Ventana) {
    unsafe {
        let _ = ShowWindowAsync(v.hwnd, if IsIconic(v.hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
        if std::env::var_os("ECHOPLEX_VENTANA").is_none() {
            let _ = SetForegroundWindow(v.hwnd);
        }
    }
}
/// Desde la bandeja o al abrir Echoplex otra vez: vuelve la ventana o, si está abierto, el mini reproductor.
pub fn trae(v: &mut Ventana) {
    if !crate::mini::trae(v) {
        ensena(v);
    }
}
static SALE: AtomicBool = AtomicBool::new(false);
/// Cerrar de verdad, aunque la X solo la esconda.
pub fn sal(v: &mut Ventana) {
    SALE.store(true, Relaxed);
    let _ = unsafe { PostMessageW(Some(v.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}
/// La X la esconde junto al reloj y la música sigue.
pub fn se_esconde() -> bool {
    !SALE.load(Relaxed) && crate::bandeja::puesto() && app().ajustes.borrow().close_to_tray
}

pub fn maximiza(v: &mut Ventana) {
    let _ = unsafe { ShowWindowAsync(v.hwnd, if IsZoomed(v.hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }) };
}
pub fn cambia_estado(v: &mut Ventana) {
    if let Some(b) = id(v, "MaxButton") {
        let max = unsafe { IsZoomed(v.hwnd) }.as_bool();
        pon(v, b, "Content", t(if max { "\u{E923}" } else { "\u{E922}" }));
        pon(v, b, "ToolTip", t(if max { "Restaurar" } else { "Maximizar" }));
        v.a.toca(b);
    }
}
/// Guarda el tamaño de la ventana y de sus partes.
pub fn apunta(v: &mut Ventana) {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    if unsafe { GetWindowPlacement(v.hwnd, &mut p) }.is_err() || unsafe { GetWindowLongW(v.hwnd, GWL_STYLE) } as u32 & WS_CAPTION.0 != WS_CAPTION.0 {
        return;
    }
    let k = unsafe { GetDpiForWindow(v.hwnd) }.max(96) as f64 / 96.0;
    let (r, max) = (p.rcNormalPosition, p.showCmd == SW_SHOWMAXIMIZED.0 as u32 || p.flags.contains(WPF_RESTORETOMAXIMIZED));
    let lado = rejilla(v).map(|r| v.lee_pista(r, true, 0, "Width"));
    let der = ancho_del_panel(v).filter(|w| *w >= 180.0);
    let (w, h) = ((r.right - r.left) as f64 / k, (r.bottom - r.top) as f64 / k);
    let igual = { let s = app().ajustes.borrow(); s.width == w && s.height == h && s.maximized == max && lado.is_none_or(|l| l == s.sidebar_width) && der.is_none_or(|d| d == s.right_panel_width) };
    if !igual {
        app().cambia_ajustes(|s| {
            (s.width, s.height, s.maximized) = (w, h, max);
            s.sidebar_width = lado.unwrap_or(s.sidebar_width);
            s.right_panel_width = der.unwrap_or(s.right_panel_width);
        });
    }
}

/// Cómo se ve el botón de maximizar: Windows cree que es suyo, así que el ratón no llega como a los demás.
fn aspecto_max(v: &mut Ventana, x: &str) {
    if let Some(b) = id(v, "MaxButton") {
        let n = v.a.nombres.de("Tag");
        if &*v.a.valor(b, n).texto() != x {
            pon(v, b, "Tag", t(x));
            v.a.toca(b);
        }
    }
}
/// Dónde está el ratón en la barra de arriba: arrastra la ventana si no hay nada que pulsar.
pub fn mensaje(v: &mut Ventana, m: u32, w: WPARAM, l: LPARAM) -> Option<isize> {
    thread_local! { static PULSADO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    // a toda la pantalla, y la pantalla ha cambiado de tamaño
    if m == WM_DISPLAYCHANGE && app().completa.pantalla.get() {
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            if GetMonitorInfoW(MonitorFromWindow(v.hwnd, MONITOR_DEFAULTTONEAREST), &mut i).as_bool() {
                let r = i.rcMonitor;
                let _ = SetWindowPos(v.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        return None;
    }
    if !PROPIA.load(Relaxed) {
        return None;
    }
    let max = w.0 as u32 == HTMAXBUTTON;
    match m {
        WM_NCHITTEST => {}
        WM_NCMOUSEMOVE if max => {
            aspecto_max(v, if PULSADO.get() { "press" } else { "hover" });
            let _ = unsafe { TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: v.hwnd, dwHoverTime: 0 }) };
            let _ = v.pinta();
            return None;
        }
        WM_NCMOUSEMOVE | WM_NCMOUSELEAVE => {
            PULSADO.set(false);
            aspecto_max(v, "");
            let _ = v.pinta();
            return None;
        }
        // sin el bucle de Windows, que pintaría su botón antiguo
        WM_NCLBUTTONDOWN if max => {
            PULSADO.set(true);
            aspecto_max(v, "press");
            return Some(0);
        }
        WM_NCLBUTTONUP if max => {
            let si = PULSADO.replace(false);
            aspecto_max(v, "");
            if si {
                maximiza(v);
            }
            return Some(0);
        }
        _ => return None,
    }
    let mut p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
    unsafe {
        let _ = ScreenToClient(v.hwnd, &mut p);
        // los botones mandan sobre el borde que cambia el tamaño, y con el de maximizar Windows 11 enseña sus diseños
        let (x, y) = (p.x as f32 / v.escala, p.y as f32 / v.escala);
        if y as f64 <= ALTO && !crate::mando::hay_dialogo() && !crate::inteligente::abierta() && !crate::origen::abierta() && let Some(c) = id(v, "CaptionButtons").filter(|c| v.a.visible(*c)) {
            let d = v.debajo(x, y);
            if d.contains(&c) {
                return Some(if id(v, "MaxButton").is_some_and(|b| d.contains(&b)) { HTMAXBUTTON } else { HTCLIENT } as isize);
            }
        }
        if !IsZoomed(v.hwnd).as_bool() {
            let mut r = RECT::default();
            let _ = GetClientRect(v.hwnd, &mut r);
            let b = 6 * GetDpiForWindow(v.hwnd).max(96) as i32 / 96;
            let (iz, de, ar, ab) = (p.x < b, p.x >= r.right - b, p.y < b, p.y >= r.bottom - b);
            let q = match (ar, ab, iz, de) {
                (true, _, true, _) => HTTOPLEFT, (true, _, _, true) => HTTOPRIGHT, (_, true, true, _) => HTBOTTOMLEFT, (_, true, _, true) => HTBOTTOMRIGHT,
                (true, ..) => HTTOP, (_, true, ..) => HTBOTTOM, (_, _, true, _) => HTLEFT, (_, _, _, true) => HTRIGHT, _ => 0,
            };
            if q != 0 {
                return Some(q as isize);
            }
        }
    }
    let (x, y) = (p.x as f32 / v.escala, p.y as f32 / v.escala);
    if y as f64 >= ALTO || crate::mando::hay_dialogo() || crate::inteligente::abierta() || crate::origen::abierta() {
        return Some(HTCLIENT as isize);
    }
    let n = v.a.nombres.de("WindowChrome.IsHitTestVisibleInChrome");
    let pulsa = v.debajo(x, y).iter().any(|i| v.a.valor(*i, n).si() || matches!(v.a.nombres.texto(v.a.e(*i).nodo.tipo), "Button" | "TextBox"));
    Some(if pulsa { HTCLIENT } else { HTCAPTION } as isize)
}

unsafe extern "system" fn recibe(h: HWND, m: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    unsafe {
        if m == WM_NCCALCSIZE && w.0 != 0 && PROPIA.load(Relaxed) {
            if IsZoomed(h).as_bool() {
                // la pantalla del sitio al que va, no la de la ventana: al volver de minimizada, Windows aún da la principal, y
                // lo de dentro acababa en otra pantalla (la ventana se quedaba en blanco o en negro)
                let r = &mut (*(l.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0];
                let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                if GetMonitorInfoW(MonitorFromRect(r, MONITOR_DEFAULTTONEAREST), &mut i).as_bool() {
                    *r = i.rcWork;
                }
            }
            return LRESULT(0);
        }
        DefSubclassProc(h, m, w, l)
    }
}

/// Al bajar por el menú, el menú fijo aparece cuando el último acceso de arriba (de los que se ven) sale de la vista.
pub fn menu_fijo(v: &mut Ventana) {
    let (Some(s), Some(fijo)) = (id(v, "SidebarScroll"), id(v, "StickyNav")) else { return };
    let ultimo = ["LastNavButton", "NavRecentButton", "NavHistoryButton", "NavFavButton", "NavSearchButton", "NavHomeButton"].iter().filter_map(|n| id(v, n)).find(|i| v.a.visible(*i));
    let fuera = match (ultimo.and_then(|i| v.cajas.get(&i)), v.cajas.get(&s)) {
        (Some(b), Some(s)) => b.sitio.y + b.sitio.h <= s.sitio.y,
        _ => false,
    };
    let n = v.a.nombres.de("Visibility");
    let x = if fuera { "Visible" } else { "Collapsed" };
    if &*v.a.valor(fijo, n).texto() != x {
        pon(v, fijo, "Visibility", t(x));
        v.a.cambia();
    }
}
