//! «Descargar» como en los servicios de streaming, sobre OneDrive: marcar archivos como «Mantener siempre en este dispositivo»
//! o «Liberar espacio». OneDrive hace el trabajo.

use crate::escaneo::solo_en_la_nube;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, GetFileAttributesW, INVALID_FILE_ATTRIBUTES, SetFileAttributesW};
use windows::core::PCWSTR;

const ANCLADO: u32 = 0x80000;
const SUELTO: u32 = 0x100000;

fn atributos(w: &[u16]) -> Option<u32> {
    // SAFETY: acaba en cero.
    let a = unsafe { GetFileAttributesW(PCWSTR(w.as_ptr())) };
    (a != INVALID_FILE_ATTRIBUTES).then_some(a)
}

fn ancha(ruta: &Path) -> Vec<u16> {
    ruta.as_os_str().encode_wide().chain([0]).collect()
}

/// Dejarla siempre en el dispositivo, o que OneDrive pueda quitarla de él.
pub fn mantener(ruta: &Path, si: bool) -> bool {
    let w = ancha(ruta);
    let Some(a) = atributos(&w) else { return false };
    let a = if si { (a | ANCLADO) & !SUELTO } else { (a | SUELTO) & !ANCLADO };
    // SAFETY: acaba en cero.
    unsafe { SetFileAttributesW(PCWSTR(w.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(a)) }.is_ok()
}

/// Está solo en la nube: leerla la descargaría.
pub fn en_la_nube(ruta: &Path) -> bool {
    atributos(&ancha(ruta)).is_some_and(solo_en_la_nube)
}
