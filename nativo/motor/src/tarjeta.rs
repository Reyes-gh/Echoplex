//! Qué hacer cuando la tarjeta gráfica falla. Volver a crearla arregla lo normal (la han reiniciado o le han cambiado el
//! controlador), pero si vuelve a fallar en lo mismo la ventana se queda en el último fotograma bueno, a medio moverse. Entonces
//! se sigue con el procesador: es más lento, pero va.
use std::sync::OnceLock;
use windows::{core::*, Win32::Graphics::{Direct3D11::ID3D11Device, Dxgi::*}};

/// Dónde se apuntan los fallos: lo pone la app.
pub static APUNTA: OnceLock<fn(&str)> = OnceLock::new();
/// Un fotograma que tarda más que esto (ms) es que la tarjeta se ha atascado.
pub const ATASCO: f64 = 1000.0;
const MINUTO: f64 = 60_000.0;

/// Los fallos del último minuto.
#[derive(Default)]
pub struct Fallos { veces: Vec<f64>, apuntados: u32 }

impl Fallos {
    /// Uno más. `true`: ya son tres en un minuto, mejor sin tarjeta.
    pub fn otro(&mut self, ahora: f64) -> bool {
        self.veces.retain(|t| ahora - t < MINUTO);
        self.veces.push(ahora);
        self.veces.len() >= 3
    }
    pub fn apunta(&mut self, que: &str) {
        // si falla sin parar, con los primeros basta
        if self.apuntados >= 20 { return; }
        self.apuntados += 1;
        if let Some(f) = APUNTA.get() { f(que); }
    }
}

/// Qué tarjeta es y si Windows la da por perdida.
pub fn cual(sc: &IDXGISwapChain1) -> String { unsafe {
    let Ok(d) = sc.GetDevice::<ID3D11Device>() else { return "?".into() };
    let nombre = d.cast::<IDXGIDevice>().and_then(|x| x.GetAdapter()).and_then(|a| { let v = a.CheckInterfaceSupport(&IDXGIDevice::IID).unwrap_or(0) as u64; a.GetDesc().map(|x| {
        let n = x.Description.iter().position(|c| *c == 0).unwrap_or(x.Description.len());
        format!("{} ({:04x}:{:04x}), controlador {}.{}.{}.{}", String::from_utf16_lossy(&x.Description[..n]), x.VendorId, x.DeviceId, v >> 48, (v >> 32) & 0xffff, (v >> 16) & 0xffff, v & 0xffff)
    }) }).unwrap_or_else(|_| "?".into());
    let perdida = d.GetDeviceRemovedReason().err().map_or(String::new(), |e| format!(", perdida: {:08x}", e.code().0));
    format!("{nombre}, nivel {:x}{perdida}", d.GetFeatureLevel().0)
} }

#[cfg(test)]
mod pruebas {
    #[test]
    fn tres_fallos_en_un_minuto() {
        let mut f = super::Fallos::default();
        assert!(!f.otro(0.0) && !f.otro(30_000.0));
        // el primero ya no cuenta
        assert!(!f.otro(61_000.0));
        assert!(f.otro(62_000.0));
    }
}
