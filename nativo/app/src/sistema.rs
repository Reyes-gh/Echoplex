//! Lo que llega de fuera de la ventana: los atajos globales, los botones de la miniatura de la barra de tareas y si alguien la está viendo.
use crate::app::app;
use crate::mando;
use motor::ventana::Ventana;
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Memory::{GetProcessHeap, HEAP_FLAGS, HeapCompact};
use windows::Win32::System::Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification};
use windows::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, SetProcessWorkingSetSize};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{ITaskbarList3, THB_FLAGS, THB_ICON, THB_TOOLTIP, THBF_ENABLED, THBN_CLICKED, THUMBBUTTON, TaskbarList};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, w};

// ---------- atajos globales ----------

const PRIMERO: i32 = 0xB100;
/// (tecla, cómo se llama, si se repite al mantenerla)
const TECLAS: [(VIRTUAL_KEY, &str, bool); 6] =
    [(VK_SPACE, "Espacio", false), (VK_RIGHT, "→", false), (VK_LEFT, "←", false), (VK_UP, "↑", true), (VK_DOWN, "↓", true), (VK_L, "L", false)];

/// Los pone o los quita, según los ajustes. Da los que ya tenía otro programa.
pub fn atajos(v: &Ventana) -> Vec<String> {
    let (si, mayus) = { let s = app().ajustes.borrow(); (s.global_hotkeys, s.global_hotkey_shift) };
    let mut ocupados = vec![];
    for (i, (k, nombre, repite)) in TECLAS.iter().enumerate() {
        unsafe {
            let n = PRIMERO + i as i32;
            let _ = UnregisterHotKey(Some(v.hwnd), n);
            if !si {
                continue;
            }
            let m = MOD_CONTROL | MOD_ALT | if mayus { MOD_SHIFT } else { HOT_KEY_MODIFIERS(0) } | if *repite { HOT_KEY_MODIFIERS(0) } else { MOD_NOREPEAT };
            if RegisterHotKey(Some(v.hwnd), n, m, k.0 as u32).is_err() {
                ocupados.push(format!("{}{nombre}", if mayus { "Ctrl+Alt+Mayús+" } else { "Ctrl+Alt+" }));
            }
        }
    }
    ocupados
}
fn atajo(v: &mut Ventana, k: VIRTUAL_KEY) {
    let a = app();
    let vol = a.est.borrow().volumen as f64;
    match k {
        VK_SPACE => a.suena_o_para(),
        VK_RIGHT => { a.rep.siguiente(); }
        VK_LEFT => { a.rep.anterior(); }
        VK_UP => a.volumen((vol + 0.05).min(1.0)),
        VK_DOWN => a.volumen((vol - 0.05).max(0.0)),
        _ => if let Some(n) = a.actual.get() { mando::cambia_favorita(v, n) },
    }
    v.a.cambia();
}

// ---------- botones de la barra de tareas ----------

#[derive(Default)]
struct Barra {
    lista: Option<ITaskbarList3>,
    iconos: Vec<HICON>,
    suena: bool,
}
thread_local! {
    static BARRA: RefCell<Barra> = RefCell::default();
    static CREADA: Cell<u32> = const { Cell::new(0) };
}
const ANTERIOR: u32 = 1;
const SUENA: u32 = 2;
const SIGUIENTE: u32 = 3;

/// Un dibujo de la letra de iconos, blanco, del tamaño en que lo enseña Windows.
fn icono(letra: u16, lado: i32) -> Option<HICON> {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let i = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: lado, biHeight: -lado, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut p = std::ptr::null_mut();
        let color = CreateDIBSection(Some(dc), &i, DIB_RGB_COLORS, &mut p, None, 0).ok()?;
        let antes = SelectObject(dc, color.into());
        // Windows 11 y, si no está, la de Windows 10
        for tipo in [w!("Segoe Fluent Icons"), w!("Segoe MDL2 Assets")] {
            let f = CreateFontW(-lado * 3 / 4, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_TT_ONLY_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, tipo);
            let otra = SelectObject(dc, f.into());
            let mut n = [0u16; 32];
            let largo = GetTextFaceW(dc, Some(&mut n)).max(1) as usize - 1;
            let es = n[..largo] == *tipo.as_wide();
            if es {
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, COLORREF(0xffffff));
                let mut r = RECT { left: 0, top: 0, right: lado, bottom: lado };
                DrawTextW(dc, &mut [letra], &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOCLIP);
                let _ = GdiFlush();
            }
            SelectObject(dc, otra);
            let _ = DeleteObject(f.into());
            if es {
                break;
            }
        }
        // GDI deja lo tapado en el color: pasa a ser la transparencia
        for x in std::slice::from_raw_parts_mut(p.cast::<u32>(), (lado * lado) as usize) {
            *x = (*x & 0xff) << 24 | 0xffffff;
        }
        SelectObject(dc, antes);
        let mascara = CreateBitmap(lado, lado, 1, 1, None);
        let r = CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmMask: mascara, hbmColor: color, ..Default::default() }).ok();
        let _ = (DeleteObject(mascara.into()), DeleteObject(color.into()), DeleteDC(dc));
        r
    }
}
fn boton(n: u32, i: HICON, texto: &str) -> THUMBBUTTON {
    let mut b = THUMBBUTTON { dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS, iId: n, hIcon: i, dwFlags: THBF_ENABLED, ..Default::default() };
    for (d, c) in b.szTip.iter_mut().zip(texto.encode_utf16()) {
        *d = c;
    }
    b
}
fn botones(b: &Barra) -> [THUMBBUTTON; 3] {
    [boton(ANTERIOR, b.iconos[0], "Anterior"), boton(SUENA, b.iconos[if b.suena { 2 } else { 1 }], "Reproducir / Pausa"), boton(SIGUIENTE, b.iconos[3], "Siguiente")]
}
/// `nuevos`: el botón de la barra de tareas se acaba de crear (también si se reinicia el Explorador).
fn pon_botones(v: &Ventana, nuevos: bool) {
    let lado = 16 * unsafe { GetDpiForWindow(v.hwnd) }.max(96) as i32 / 96;
    let iconos: Vec<HICON> = [0xF8AC, 0xF5B0, 0xF8AE, 0xF8AD].iter().filter_map(|l| icono(*l, lado)).collect();
    BARRA.with_borrow_mut(|b| unsafe {
        if iconos.len() < 4 {
            return;
        }
        let viejos = std::mem::replace(&mut b.iconos, iconos);
        if b.lista.is_none() {
            b.lista = CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER).ok().filter(|l| l.HrInit().is_ok());
        }
        b.suena = app().est.borrow().sonando;
        if let Some(l) = &b.lista {
            let _ = if nuevos { l.ThumbBarAddButtons(v.hwnd, &botones(b)) } else { l.ThumbBarUpdateButtons(v.hwnd, &botones(b)) };
        }
        for i in viejos {
            let _ = DestroyIcon(i);
        }
    });
}
/// Reproducir o pausa, según suene.
pub fn suena(v: &Ventana, si: bool) {
    BARRA.with_borrow_mut(|b| {
        if b.lista.is_some() && std::mem::replace(&mut b.suena, si) != si {
            let _ = unsafe { b.lista.as_ref().unwrap().ThumbBarUpdateButtons(v.hwnd, &botones(b)[1..2]) };
        }
    });
}

// ---------- si alguien la ve ----------

const TAPADA: u32 = WM_APP + 41;
const PANTALLA: GUID = GUID::from_u128(0x2B84C20E_AD23_4DDF_93DB_05FFBD7EFCA5);
thread_local! {
    /// (otro escritorio, sesión bloqueada, pantalla apagada)
    static FUERA: Cell<(bool, bool, bool)> = const { Cell::new((false, false, false)) };
    static MIA: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

pub fn engancha(v: &Ventana) {
    MIA.set(v.hwnd);
    unsafe {
        CREADA.set(RegisterWindowMessageW(w!("TaskbarButtonCreated")));
        let _ = WTSRegisterSessionNotification(v.hwnd, NOTIFY_FOR_THIS_SESSION);
        // Windows manda el estado actual nada más apuntarse
        let _ = RegisterPowerSettingNotification(HANDLE(v.hwnd.0), &PANTALLA, DEVICE_NOTIFY_WINDOW_HANDLE);
        SetWinEventHook(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, None, Some(otro_escritorio), GetCurrentProcessId(), 0, WINEVENT_OUTOFCONTEXT);
    }
    let ocupados = atajos(v);
    crate::opciones_datos::atajos_ocupados(&ocupados);
}
extern "system" fn otro_escritorio(_: HWINEVENTHOOK, que: u32, h: HWND, objeto: i32, hijo: i32, _: u32, _: u32) {
    if h == MIA.get() && objeto == 0 && hijo == 0 {
        let _ = unsafe { PostMessageW(Some(h), TAPADA, WPARAM((que == EVENT_OBJECT_CLOAKED) as usize), LPARAM(0)) };
    }
}
/// Si ha cambiado quién la ve: `Some(true)`, nadie.
pub fn aparte(m: u32, w: WPARAM, l: LPARAM) -> Option<bool> {
    let (mut otro, mut bloqueada, mut apagada) = FUERA.get();
    match m {
        TAPADA => otro = w.0 != 0,
        WM_WTSSESSION_CHANGE => match w.0 as u32 {
            WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => bloqueada = true,
            WTS_SESSION_UNLOCK => bloqueada = false,
            // otra pantalla: la de antes ya no cuenta
            WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => (bloqueada, apagada) = (false, false),
            _ => return None,
        },
        WM_POWERBROADCAST if w.0 as u32 == PBT_POWERSETTINGCHANGE && l.0 != 0 => {
            // SAFETY: con ese aviso, Windows manda aquí un POWERBROADCAST_SETTING.
            let x = unsafe { &*(l.0 as *const POWERBROADCAST_SETTING) };
            if x.PowerSetting != PANTALLA {
                return None;
            }
            // 0 apagada, 1 encendida, 2 atenuada (se sigue viendo)
            apagada = x.Data[0] == 0;
        }
        _ => return None,
    }
    FUERA.set((otro, bloqueada, apagada));
    Some(otro || bloqueada || apagada)
}
/// Lleva un rato sin verse: se devuelve la memoria que sobra.
pub fn reposo(v: &Ventana) {
    if v.a_la_vista_ya() {
        return;
    }
    unsafe {
        if let Ok(h) = GetProcessHeap() {
            HeapCompact(h, HEAP_FLAGS(0));
        }
        // sonando, no: lo del reproductor tiene que seguir en memoria
        if !app().est.borrow().sonando {
            let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        }
    }
}

/// Dice si era suyo.
pub fn mensaje(v: &mut Ventana, m: u32, w: WPARAM) -> bool {
    match m {
        WM_HOTKEY => match TECLAS.get((w.0 as i32).wrapping_sub(PRIMERO) as usize) { Some(k) => atajo(v, k.0), None => return false },
        WM_COMMAND if (w.0 >> 16) as u32 == THBN_CLICKED => match (w.0 & 0xffff) as u32 {
            ANTERIOR => { app().rep.anterior(); }
            SUENA => app().suena_o_para(),
            _ => { app().rep.siguiente(); }
        },
        WM_DPICHANGED if BARRA.with_borrow(|b| b.lista.is_some()) => { pon_botones(v, false); return false }
        _ if m != 0 && m == CREADA.get() => pon_botones(v, true),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod pruebas {
    use super::*;
    #[test]
    fn iconos() {
        for l in [0xF8AC, 0xF5B0, 0xF8AE, 0xF8AD] {
            let i = icono(l, 20).unwrap();
            unsafe {
                let mut x = ICONINFO::default();
                GetIconInfo(i, &mut x).unwrap();
                let mut p = vec![0u32; 400];
                let dc = CreateCompatibleDC(None);
                let mut b = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: 20, biHeight: -20, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
                GetDIBits(dc, x.hbmColor, 0, 20, Some(p.as_mut_ptr().cast()), &mut b, DIB_RGB_COLORS);
                let llenos = p.iter().filter(|x| **x >> 24 > 128).count();
                for f in p.chunks(20) { println!("{}", f.iter().map(|x| [' ', '░', '▒', '█'][(*x >> 30) as usize]).collect::<String>()); }
                assert!((20..300).contains(&llenos), "{l:x}: {llenos}");
            }
        }
    }
}
