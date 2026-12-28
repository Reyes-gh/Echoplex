//! COM en modo multihilo para todos los hilos de este crate (y cualquiera que use sus lectores).

use std::sync::OnceLock;
use windows::Win32::System::Com::{CoIncrementMTAUsage, CO_MTA_USAGE_COOKIE};

/// Deja abierto el modo multihilo de COM en todo el proceso: los hilos que no hayan elegido otro (todos menos el de la
/// interfaz) quedan dentro sin tener que apuntarse uno a uno.
pub fn asegurar() {
    struct Cookie(#[allow(dead_code)] Option<CO_MTA_USAGE_COOKIE>);
    unsafe impl Send for Cookie {}
    unsafe impl Sync for Cookie {}
    static MTA: OnceLock<Cookie> = OnceLock::new();
    MTA.get_or_init(|| Cookie(unsafe { CoIncrementMTAUsage() }.ok()));
}
