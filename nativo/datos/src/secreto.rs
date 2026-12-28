//! Claves y sesiones (Last.fm, ListenBrainz, acceso desde el móvil) cifradas con la cuenta de Windows (DPAPI): en settings.json
//! solo se ve un texto ilegible que no sirve en otro usuario ni en otro PC.

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData};
use windows::core::w;

/// `None` si está vacío o Windows no pudo.
pub fn cifrar(texto: &str) -> Option<String> {
    (!texto.is_empty()).then(|| pasar(texto.as_bytes(), true)).flatten().map(|b| en_base64(&b))
}

/// `None` si es de otro usuario u otro PC: como si no hubiera.
pub fn descifrar(guardado: &str) -> Option<String> {
    let b = pasar(&de_base64(guardado).filter(|b| !b.is_empty())?, false)?;
    Some(String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

fn pasar(dato: &[u8], cifrar: bool) -> Option<Vec<u8>> {
    let entra = CRYPT_INTEGER_BLOB { cbData: u32::try_from(dato.len()).ok()?, pbData: dato.as_ptr().cast_mut() };
    let mut sale = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `entra` solo se lee; `sale` la pide Windows y se suelta aquí abajo.
    unsafe {
        if cifrar {
            CryptProtectData(&entra, w!("Echoplex"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut sale)
        } else {
            CryptUnprotectData(&entra, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut sale)
        }
        .ok()?;
        let v = if sale.pbData.is_null() { Vec::new() } else { std::slice::from_raw_parts(sale.pbData, sale.cbData as usize).to_vec() };
        LocalFree(Some(HLOCAL(sale.pbData.cast())));
        Some(v)
    }
}

const LETRAS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn en_base64(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for t in b.chunks(3) {
        let n = t.iter().fold(0u32, |n, x| n << 8 | *x as u32) << (8 * (3 - t.len()));
        for i in 0..4 {
            s.push(if i <= t.len() { LETRAS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

fn de_base64(s: &str) -> Option<Vec<u8>> {
    let s: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    if s.len() % 4 != 0 {
        return None;
    }
    let fin = s.len() - s.iter().rev().take(2).take_while(|c| **c == b'=').count();
    let mut v = Vec::with_capacity(s.len() / 4 * 3);
    for t in s.get(..fin)?.chunks(4) {
        let mut n = 0u32;
        for c in t {
            n = n << 6 | LETRAS.iter().position(|x| x == c)? as u32;
        }
        n <<= 6 * (4 - t.len());
        v.extend_from_slice(n.to_be_bytes().get(1..t.len())?);
    }
    Some(v)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn ida_y_vuelta() {
        for n in 0..9u8 {
            let b: Vec<u8> = (0..n).map(|i| i.wrapping_mul(77).wrapping_add(200)).collect();
            assert_eq!(de_base64(&en_base64(&b)), Some(b));
        }
        assert_eq!(en_base64(b"hola"), "aG9sYQ==");
        assert_eq!(cifrar(""), None);
        assert_eq!(cifrar("clave ñ").and_then(|c| descifrar(&c)).as_deref(), Some("clave ñ"));
        assert_eq!(descifrar("no es nada!"), None);
    }
}
