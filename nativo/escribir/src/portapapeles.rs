use std::{cell::RefCell, rc::Rc};
use windows::Win32::{Foundation::*, System::{DataExchange::*, Memory::*}};

pub trait Portapapeles {
    fn lee(&self) -> Option<String>;
    fn pon(&self, t: &str);
}

/// El de Windows (CF_UNICODETEXT), a nombre de la ventana dada.
pub struct PortapapelesWindows(pub HWND);
const TEXTO: u32 = 13;

struct Abierto;
impl Abierto {
    fn abre(h: HWND) -> Option<Abierto> {
        // otro programa puede tenerlo cogido un momento
        for _ in 0..10 {
            if unsafe { OpenClipboard(Some(h)) }.is_ok() { return Some(Abierto); }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        None
    }
}
impl Drop for Abierto { fn drop(&mut self) { let _ = unsafe { CloseClipboard() }; } }

impl Portapapeles for PortapapelesWindows {
    fn lee(&self) -> Option<String> { unsafe {
        let _a = Abierto::abre(self.0)?;
        let g = HGLOBAL(GetClipboardData(TEXTO).ok()?.0);
        let p = GlobalLock(g) as *const u16;
        if p.is_null() { return None; }
        let max = GlobalSize(g) / 2;
        let u = std::slice::from_raw_parts(p, max);
        let t = String::from_utf16_lossy(&u[..u.iter().position(|&c| c == 0).unwrap_or(max)]);
        let _ = GlobalUnlock(g);
        Some(t)
    } }
    fn pon(&self, t: &str) { unsafe {
        let Some(_a) = Abierto::abre(self.0) else { return };
        let u: Vec<u16> = t.encode_utf16().chain([0]).collect();
        if EmptyClipboard().is_err() { return; }
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2) else { return };
        let p = GlobalLock(g) as *mut u16;
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
            let _ = GlobalUnlock(g);
            if SetClipboardData(TEXTO, Some(HANDLE(g.0))).is_ok() { return; }
        }
        let _ = GlobalFree(Some(g));
    } }
}

/// Para pruebas: un texto compartido.
#[derive(Clone, Default)]
pub struct PortapapelesFalso(pub Rc<RefCell<String>>);
impl Portapapeles for PortapapelesFalso {
    fn lee(&self) -> Option<String> { Some(self.0.borrow().clone()) }
    fn pon(&self, t: &str) { *self.0.borrow_mut() = t.into(); }
}
