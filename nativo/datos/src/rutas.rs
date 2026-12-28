//! Rutas de Windows, con las mismas respuestas que `System.IO.Path`. Como texto: así se guardan en los JSON.

use crate::texto::{ancho, iguales, tras_inicio};
use std::path::PathBuf;
use windows::Win32::Storage::FileSystem::GetFullPathNameW;
use windows::core::PCWSTR;

/// Extensiones de audio de la biblioteca (las mismas que en C#).
pub const AUDIO: [&str; 10] = [".mp3", ".flac", ".m4a", ".aac", ".wav", ".ogg", ".opus", ".wma", ".aiff", ".aif"];
/// Extensiones de imagen que valen de carátula.
pub const IMAGEN: [&str; 6] = [".jpg", ".jpeg", ".png", ".webp", ".bmp", ".gif"];

fn barra(c: char) -> bool {
    c == '\\' || c == '/'
}

/// `Path.GetFileName`.
pub fn nombre(ruta: &str) -> &str {
    ruta.rfind(|c| barra(c) || c == ':').and_then(|i| ruta.get(i + 1..)).unwrap_or(ruta)
}

/// `Path.GetFileNameWithoutExtension`.
pub fn sin_extension(ruta: &str) -> &str {
    let n = nombre(ruta);
    n.rfind('.').and_then(|i| n.get(..i)).unwrap_or(n)
}

/// `Path.GetExtension`: con el punto; vacía si no tiene (o si acaba en punto).
pub fn extension(ruta: &str) -> &str {
    let n = nombre(ruta);
    match n.rfind('.').and_then(|i| n.get(i..)) {
        Some(e) if e.len() > 1 => e,
        _ => "",
    }
}

pub fn es_de(ruta: &str, extensiones: &[&str]) -> bool {
    let e = extension(ruta);
    extensiones.iter().any(|x| iguales(x, e))
}

/// Lo que ocupa el principio que no es carpeta: «C:\», «\\servidor\recurso».
fn raiz(ruta: &str) -> usize {
    let b = ruta.as_bytes();
    let es = |i: usize| b.get(i).is_some_and(|c| *c == b'\\' || *c == b'/');
    if es(0) && es(1) {
        // servidor y recurso
        let mut partes = 0;
        for i in 2..b.len() {
            if es(i) {
                partes += 1;
                if partes == 2 {
                    return i;
                }
            }
        }
        return b.len();
    }
    if b.get(1) == Some(&b':') { if es(2) { 3 } else { 2 } } else { es(0) as usize }
}

/// `Path.GetDirectoryName`: `None` en la raíz de un disco.
pub fn padre(ruta: &str) -> Option<&str> {
    let r = raiz(ruta);
    if ruta.len() <= r {
        return None;
    }
    let b = ruta.as_bytes();
    let mut fin = ruta.len();
    while fin > r && !matches!(b.get(fin - 1), Some(b'\\' | b'/')) {
        fin -= 1;
    }
    while fin > r && matches!(b.get(fin - 1), Some(b'\\' | b'/')) {
        fin -= 1;
    }
    ruta.get(..fin)
}

pub fn acaba_en_barra(ruta: &str) -> bool {
    ruta.ends_with(barra)
}

/// La carpeta con la barra del final: una unidad entera como carpeta de música («E:\») ya la lleva.
pub fn con_barra(dir: &str) -> String {
    if acaba_en_barra(dir) { dir.to_string() } else { format!("{dir}\\") }
}

pub fn unir(dir: &str, nombre: &str) -> String {
    let mut r = String::with_capacity(dir.len() + nombre.len() + 1);
    r.push_str(dir);
    if !acaba_en_barra(dir) && !dir.is_empty() {
        r.push('\\');
    }
    r.push_str(nombre);
    r
}

/// ¿Está `ruta` dentro de `dir`? (la propia carpeta no)
pub fn dentro(ruta: &str, dir: &str) -> bool {
    tras_inicio(ruta, dir).is_some_and(|r| if acaba_en_barra(dir) { !r.is_empty() } else { r.starts_with(barra) })
}

/// Ruta completa y sin la barra del final (la de la raíz de un disco se queda).
pub fn normalizar(ruta: &str) -> String {
    let w = ancho(ruta);
    let mut sale = vec![0u16; 300];
    let mut entera = ruta.to_string();
    for _ in 0..2 {
        // SAFETY: `w` acaba en cero y `sale` lleva su longitud.
        let n = unsafe { GetFullPathNameW(PCWSTR(w.as_ptr()), Some(&mut sale), None) } as usize;
        if n == 0 {
            break;
        }
        if n <= sale.len() {
            entera = String::from_utf16_lossy(&sale[..n]);
            break;
        }
        sale.resize(n + 1, 0);
    }
    if entera.len() > raiz(&entera) && acaba_en_barra(&entera) {
        entera.pop();
    }
    entera
}

/// Normaliza, quita duplicados y las carpetas que ya están dentro de otra de la lista.
pub fn limpiar(raices: &[String]) -> Vec<String> {
    let mut l: Vec<String> = Vec::new();
    for r in raices.iter().filter(|r| !r.trim().is_empty()) {
        let n = normalizar(r);
        if !l.iter().any(|o| iguales(o, &n)) {
            l.push(n);
        }
    }
    l.iter().filter(|r| !l.iter().any(|o| dentro(r, o))).cloned().collect()
}

/// Para abrir archivos con rutas de más de 260 letras, que Windows solo admite con este prefijo.
pub fn del_disco(ruta: &str) -> PathBuf {
    let b = ruta.as_bytes();
    if ruta.starts_with(r"\\?\") || ruta.starts_with(r"\\.\") {
        ruta.into()
    } else if let Some(red) = ruta.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{red}").into()
    } else if b.get(1) == Some(&b':') && b.get(2) == Some(&b'\\') {
        format!(r"\\?\{ruta}").into()
    } else {
        ruta.into()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn como_en_net() {
        assert_eq!(padre(r"D:\a\b.mp3"), Some(r"D:\a"));
        assert_eq!(padre(r"D:\b.mp3"), Some(r"D:\"));
        assert_eq!(padre(r"D:\"), None);
        assert_eq!(padre(r"\\s\r\x"), Some(r"\\s\r"));
        assert_eq!(padre(r"\\s\r"), None);
        assert_eq!((nombre(r"D:\a\b.c.mp3"), sin_extension(r"D:\a\b.c.mp3"), extension("a.")), ("b.c.mp3", "b.c", ""));
        assert!(dentro(r"d:\MUSICA\x", r"D:\musica") && !dentro(r"D:\musica2", r"D:\musica") && dentro(r"E:\x", r"E:\"));
        assert_eq!(limpiar(&[r"D:\m\".into(), r"d:\M".into(), r"D:\m\n".into(), " ".into(), r"E:\".into()]), [r"D:\m", r"E:\"]);
    }
}
