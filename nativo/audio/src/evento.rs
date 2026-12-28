//! Un aviso entre hilos de Windows: quien avisa nunca espera (se puede usar desde el hilo de audio).

use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE};

pub struct Evento(HANDLE);

// SAFETY: un evento de Windows se usa desde cualquier hilo
unsafe impl Send for Evento {}
unsafe impl Sync for Evento {}

impl Evento {
    /// Se baja solo al despertar a uno.
    pub fn nuevo() -> windows::core::Result<Self> {
        Ok(Self(unsafe { CreateEventW(None, false, false, None)? }))
    }

    pub fn avisar(&self) {
        unsafe {
            let _ = SetEvent(self.0);
        }
    }

    pub fn esperar(&self, limite: Option<Duration>) -> bool {
        Self::esperar_uno(&[self], limite).is_some()
    }

    /// Espera a cualquiera de ellos y dice cuál (None: se acabó el tiempo).
    pub fn esperar_uno(eventos: &[&Evento], limite: Option<Duration>) -> Option<usize> {
        let mut h = [HANDLE::default(); 4];
        let n = eventos.len().min(4);
        h.iter_mut().zip(eventos).for_each(|(h, e)| *h = e.0);
        // hacia arriba: con el recorte, un plazo de 0,3 ms daría vueltas sin esperar
        let ms = limite.map_or(INFINITE, |d| d.as_micros().div_ceil(1000).min(u32::MAX as u128 - 1) as u32);
        let r = unsafe { WaitForMultipleObjects(&h[..n], false, ms) };
        let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        (i < n).then_some(i)
    }

    pub(crate) fn handle(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Evento {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
