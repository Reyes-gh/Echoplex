//! El icono junto al reloj: un clic trae la ventana; el botón derecho, su menú.
use crate::app::app;
use crate::menus::Menu;
use motor::ventana::Ventana;
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

// NIN_KEYSELECT: no viene en el crate
const CON_TECLA: u32 = NIN_SELECT | 1;
const AVISO: u32 = WM_APP + 40;
thread_local! {
    static PUESTO: Cell<bool> = const { Cell::new(false) };
    static ICONO: Cell<HICON> = const { Cell::new(HICON(std::ptr::null_mut())) };
    static TEXTO: RefCell<String> = const { RefCell::new(String::new()) };
    // el Explorador lo manda a todas las ventanas al arrancar: la bandeja empieza vacía
    static BARRA: Cell<u32> = const { Cell::new(0) };
}

/// Está en la bandeja: sin él no habría forma de volver a la ventana.
pub fn puesto() -> bool {
    PUESTO.get()
}

fn datos(h: HWND, que: NOTIFY_ICON_DATA_FLAGS) -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 1, uFlags: que, uCallbackMessage: AVISO, hIcon: ICONO.get(), ..Default::default() };
    TEXTO.with_borrow(|t| {
        let v: Vec<u16> = t.encode_utf16().collect();
        // caben 127
        let n = if v.len() > 127 { 126 } else { v.len() };
        d.szTip[..n].copy_from_slice(&v[..n]);
        if n < v.len() {
            d.szTip[n] = '…' as u16;
        }
    });
    d
}
fn mete(h: HWND) {
    let mut d = datos(h, NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP);
    unsafe {
        PUESTO.set(Shell_NotifyIconW(NIM_ADD, &d).as_bool());
        d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
    }
}
pub fn pon(v: &Ventana) {
    unsafe {
        BARRA.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let n = GetSystemMetrics(SM_CXSMICON);
        if let Ok(i) = GetModuleHandleW(None).and_then(|h| LoadImageW(Some(h.into()), PCWSTR(1 as _), IMAGE_ICON, n, n, LR_DEFAULTCOLOR)) {
            ICONO.set(HICON(i.0));
        }
    }
    TEXTO.set("Echoplex".into());
    mete(v.hwnd);
}
/// Lo que sale al pasar el ratón: la canción, como en el título de la ventana.
pub fn texto(v: &Ventana, t: &str) {
    TEXTO.set(t.into());
    if puesto() {
        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &datos(v.hwnd, NIF_TIP | NIF_SHOWTIP)) };
    }
}
pub fn quita(v: &Ventana) {
    if PUESTO.replace(false) {
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &datos(v.hwnd, NOTIFY_ICON_DATA_FLAGS(0))) };
    }
}

pub fn mensaje(v: &mut Ventana, m: u32, l: LPARAM) -> Option<isize> {
    if m == AVISO {
        // versión 4: lo que ha pasado va en la parte baja
        match (l.0 & 0xffff) as u32 {
            NIN_SELECT | CON_TECLA => crate::marco::trae(v),
            WM_CONTEXTMENU => menu(v),
            _ => {}
        }
        return Some(0);
    }
    if m != 0 && m == BARRA.get() {
        // también llega con el icono puesto (al cambiar la escala de la pantalla): entonces hay que quitarlo antes
        quita(v);
        mete(v.hwnd);
    }
    None
}
fn menu(v: &mut Ventana) {
    let a = app();
    let (suena, hay) = (a.est.borrow().sonando, a.actual.get().is_some());
    let mut m = Menu::nuevo();
    m.pon("Mostrar Echoplex", "\u{E8A7}", crate::marco::trae);
    m.raya();
    m.pon(if suena { "Pausar" } else { "Reproducir" }, if suena { "\u{E769}" } else { "\u{E768}" }, |_| app().suena_o_para());
    m.con("Siguiente", "\u{E893}", "", hay, |_| { app().rep.siguiente(); });
    m.con("Anterior", "\u{E892}", "", hay, |_| { app().rep.anterior(); });
    m.raya();
    m.pon("Salir", "\u{E7E8}", crate::marco::sal);
    m.abre_solo(v);
}
