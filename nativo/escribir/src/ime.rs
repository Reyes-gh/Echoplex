//! WM_IME_*: la composición se ve subrayada dentro de la caja y las candidatas salen junto al cursor.
use crate::Editor;
use windows::Win32::{Foundation::*, UI::Input::Ime::*};

impl Editor {
    /// WM_IME_STARTCOMPOSITION. Con `true`, no llamar a DefWindowProc.
    pub fn ime_empieza(&mut self, h: HWND) -> bool {
        if self.op.contrasena || self.op.solo_lectura { return false; }
        self.compone(&[], 0);
        self.ime_coloca(h);
        true
    }
    /// WM_IME_COMPOSITION. Con `true`, no llamar a DefWindowProc (llegaría repetido por WM_CHAR).
    pub fn ime_composicion(&mut self, h: HWND, lparam: LPARAM) -> bool {
        if self.op.contrasena || self.op.solo_lectura { return false; }
        let que = lparam.0 as u32;
        unsafe {
            let c = ImmGetContext(h);
            if c.is_invalid() { return false; }
            let lee = |i: IME_COMPOSITION_STRING| {
                let n = ImmGetCompositionStringW(c, i, None, 0).max(0) as usize;
                let mut v = vec![0u16; n / 2];
                if n > 0 { ImmGetCompositionStringW(c, i, Some(v.as_mut_ptr().cast()), n as u32); }
                v
            };
            if que & GCS_RESULTSTR.0 != 0 { self.confirma(&lee(GCS_RESULTSTR)); }
            if que & GCS_COMPSTR.0 != 0 {
                let cursor = ImmGetCompositionStringW(c, GCS_CURSORPOS, None, 0).max(0) as usize;
                self.compone(&lee(GCS_COMPSTR), cursor);
            } else if que == 0 { self.compone(&[], 0); }
            let _ = ImmReleaseContext(h, c);
        }
        self.ime_coloca(h);
        true
    }
    /// WM_IME_ENDCOMPOSITION. Devolver siempre a DefWindowProc.
    pub fn ime_termina(&mut self) { self.fin_composicion(); }

    fn ime_coloca(&mut self, h: HWND) {
        let (x, y, alto) = self.cursor_en_ventana();
        unsafe {
            let c = ImmGetContext(h);
            if c.is_invalid() { return; }
            let p = POINT { x, y };
            let _ = ImmSetCompositionWindow(c, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: p, rcArea: RECT::default() });
            let _ = ImmSetCandidateWindow(c, &CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: POINT { x, y: y + alto }, rcArea: RECT { left: x, top: y, right: x + 1, bottom: y + alto } });
            let _ = ImmReleaseContext(h, c);
        }
    }
}
