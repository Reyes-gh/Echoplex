//! Textos con las reglas de .NET (de ellas dependen los nombres de las cachés y qué títulos se dan por iguales), huellas y
//! fechas.

use crate::tables::{ENTITIES, LETTER_OR_DIGIT, NON_SPACING};
use std::cmp::Ordering;
use windows::Win32::Globalization::{NormalizationD, NormalizeString};
use windows::Win32::Security::Cryptography::{
    BCRYPT_HASH_HANDLE, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData,
    BCRYPT_ALG_HANDLE, BCRYPT_MD5_ALG_HANDLE, BCRYPT_SHA1_ALG_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptHash,
};

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

// ---------- letras ----------

fn in_table(table: &[(u16, u16)], c: char) -> bool {
    let Ok(c) = u16::try_from(c as u32) else { return false };
    table.binary_search_by(|&(a, b)| if c < a { Ordering::Greater } else if c > b { Ordering::Less } else { Ordering::Equal }).is_ok()
}

/// `char.IsLetterOrDigit`. Los de fuera del plano básico no cuentan, como en C# (mira medio carácter cada vez).
pub(crate) fn is_letter_or_digit(c: char) -> bool {
    if c.is_ascii() { c.is_ascii_alphanumeric() } else { in_table(&LETTER_OR_DIGIT, c) }
}

fn lower_char(c: char) -> char {
    let mut l = c.to_lowercase();
    // «İ» daría dos caracteres: .NET la deja como está
    match (l.next(), l.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

fn upper_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }
    let mut u = c.to_uppercase();
    match (u.next(), u.next()) {
        (Some(x), None) if c != 'ı' => x,
        _ => c,
    }
}

/// `ToLowerInvariant`: carácter a carácter (sin la sigma final ni otras reglas del texto entero).
pub(crate) fn lower(s: &str) -> String {
    if s.is_ascii() { s.to_ascii_lowercase() } else { s.chars().map(lower_char).collect() }
}

/// Solo letras y números, en minúsculas.
pub(crate) fn letters(s: &str) -> String {
    s.chars().map(lower_char).filter(|&c| is_letter_or_digit(c)).collect()
}

/// Minúsculas, sin tildes ni signos, «&» como «and» y espacios simples: para comparar títulos y artistas.
pub(crate) fn normalize(s: &str) -> String {
    let s = lower(&s.replace('&', " and "));
    let mut out = String::with_capacity(s.len());
    let mut push = |c: char| {
        if in_table(&NON_SPACING, c) {
            return;
        }
        if is_letter_or_digit(c) {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    };
    if s.is_ascii() { s.chars().for_each(&mut push) } else { decompose(&s).chars().for_each(&mut push) }
    out.truncate(out.trim_end().len());
    out
}

/// Cada letra separada de sus tildes (forma D de Unicode), con la función de Windows.
fn decompose(s: &str) -> String {
    let src: Vec<u16> = s.encode_utf16().collect();
    unsafe {
        let guess = NormalizeString(NormalizationD, &src, None);
        if guess <= 0 {
            return s.to_owned();
        }
        let mut dst = vec![0u16; guess as usize + 16];
        for _ in 0..4 {
            let n = NormalizeString(NormalizationD, &src, Some(&mut dst));
            if n > 0 {
                return String::from_utf16_lossy(&dst[..n as usize]);
            }
            let len = dst.len() * 2;
            dst.resize(len, 0);
        }
    }
    s.to_owned()
}

/// `\s+` → un espacio, y sin los de los extremos.
pub(crate) fn squeeze(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

/// Quita (cambia por `with`) lo que va entre paréntesis y demás. `pairs`: qué abre y qué lo cierra (cualquiera de ellos).
pub(crate) fn strip_brackets(s: &str, pairs: &[(&str, &str)], with: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let end = pairs.iter().find(|(open, _)| open.contains(c)).and_then(|(_, close)| rest.find(|x: char| close.contains(x)));
        match end {
            Some(e) => {
                out.push_str(with);
                rest = &rest[e + 1..]; // los que cierran son de un byte
            }
            None => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    out
}

/// Sin mirar mayúsculas (`OrdinalIgnoreCase`).
pub(crate) fn eq_ic(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    a.chars().map(upper_char).eq(b.chars().map(upper_char))
}

pub(crate) fn starts_ic(s: &str, prefix: &str) -> bool {
    let mut a = s.chars();
    prefix.chars().all(|p| a.next().is_some_and(|c| c == p || upper_char(c) == upper_char(p)))
}

pub(crate) fn ends_ic(s: &str, suffix: &str) -> bool {
    let mut a = s.chars().rev();
    suffix.chars().rev().all(|p| a.next().is_some_and(|c| upper_char(c) == upper_char(p)))
}

pub(crate) fn cmp_ic(a: &str, b: &str) -> Ordering {
    let mut x = a.chars().flat_map(|c| utf16(upper_char(c)));
    let mut y = b.chars().flat_map(|c| utf16(upper_char(c)));
    loop {
        match (x.next(), y.next()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(p), Some(q)) if p != q => return p.cmp(&q),
            _ => {}
        }
    }
}

fn utf16(c: char) -> impl Iterator<Item = u16> {
    let mut b = [0u16; 2];
    let n = c.encode_utf16(&mut b).len();
    b.into_iter().take(n)
}

/// Huella de un texto sin mirar mayúsculas (para buscar rutas sin guardar cada una entera otra vez).
pub(crate) fn hash_ic(s: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for c in s.chars() {
        h = (h ^ upper_char(c) as u64).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h ^ (h >> 29)
}

pub(crate) fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// Como mucho `max` caracteres de los de C# (sin partir ninguno por la mitad).
pub(crate) fn cut_utf16(s: &str, max: usize) -> &str {
    let mut n = 0;
    for (i, c) in s.char_indices() {
        n += c.len_utf16();
        if n > max {
            return &s[..i];
        }
    }
    s
}

// ---------- direcciones ----------

const HEX: &[u8; 16] = b"0123456789ABCDEF";

pub(crate) fn push_percent(out: &mut String, b: u8) {
    out.push('%');
    out.push(HEX[(b >> 4) as usize] as char);
    out.push(HEX[(b & 15) as usize] as char);
}

/// `Uri.EscapeDataString`.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { out.push(b as char) } else { push_percent(&mut out, b) }
    }
    out
}

pub(crate) fn hex_at(b: &[u8], i: usize) -> Option<u8> {
    let d = |x: u8| (x as char).to_digit(16);
    Some((d(*b.get(i + 1)?)? * 16 + d(*b.get(i + 2)?)?) as u8)
}

/// `Uri.UnescapeDataString`: lo que no sea UTF-8 bien puesto se queda con su «%».
pub fn unescape(s: &str) -> String {
    if !s.contains('%') {
        return s.to_owned();
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && hex_at(b, i).is_some() {
            // toda la tira de %XX seguida: puede ser un carácter de varios bytes
            let start = i;
            let mut raw = Vec::new();
            while i < b.len() && b[i] == b'%' {
                let Some(x) = hex_at(b, i) else { break };
                raw.push(x);
                i += 3;
            }
            let mut at = 0;
            for chunk in raw.utf8_chunks() {
                out.push_str(chunk.valid());
                at += chunk.valid().len();
                let bad = chunk.invalid().len();
                out.push_str(&s[start + at * 3..start + (at + bad) * 3]);
                at += bad;
            }
        } else {
            let c = s[i..].chars().next().unwrap_or('\u{fffd}');
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

/// `WebUtility.HtmlDecode`.
pub(crate) fn html_decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let decoded = rest[1..].find([';', '&']).filter(|&e| rest.as_bytes()[e + 1] == b';').and_then(|e| {
            let name = &rest[1..e + 1];
            let c = if let Some(n) = name.strip_prefix('#') {
                let v = match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16),
                    None => n.parse(),
                };
                v.ok().and_then(char::from_u32)
            } else {
                ENTITIES.binary_search_by(|(k, _)| (*k).cmp(name)).ok().and_then(|i| char::from_u32(ENTITIES[i].1 as u32))
            };
            c.map(|c| (c, e + 2))
        });
        match decoded {
            Some((c, used)) => {
                out.push(c);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

// ---------- rutas (de Windows, aunque no existan en el disco) ----------

fn last_sep(p: &str) -> Option<usize> {
    p.rfind(['\\', '/', ':'])
}

pub(crate) fn file_name(p: &str) -> &str {
    last_sep(p).map_or(p, |i| &p[i + 1..])
}

/// Con el punto, tal cual está escrita («» si no tiene).
pub(crate) fn extension(p: &str) -> &str {
    let n = file_name(p);
    match n.rfind('.') {
        Some(i) if i + 1 < n.len() => &n[i..],
        _ => "",
    }
}

pub(crate) fn file_stem(p: &str) -> &str {
    let n = file_name(p);
    n.rfind('.').map_or(n, |i| &n[..i])
}

pub(crate) fn parent(p: &str) -> Option<&str> {
    p.rfind(['\\', '/']).map(|i| &p[..i])
}

// ---------- huellas ----------

fn digest<const N: usize>(alg: BCRYPT_ALG_HANDLE, data: &[u8]) -> [u8; N] {
    let mut out = [0u8; N];
    // con los proveedores de serie de Windows 10 y un tamaño correcto no falla
    let _ = unsafe { BCryptHash(alg, None, data, &mut out) };
    out
}

pub(crate) fn sha1(data: &[u8]) -> [u8; 20] {
    digest(BCRYPT_SHA1_ALG_HANDLE, data)
}
pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    digest(BCRYPT_SHA256_ALG_HANDLE, data)
}
pub(crate) fn md5(data: &[u8]) -> [u8; 16] {
    digest(BCRYPT_MD5_ALG_HANDLE, data)
}

/// SHA-256 de algo que llega por trozos.
pub(crate) struct Sha256(BCRYPT_HASH_HANDLE);

impl Sha256 {
    pub fn new() -> Self {
        let mut h = BCRYPT_HASH_HANDLE::default();
        let _ = unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, None, None, 0) };
        Sha256(h)
    }
    pub fn update(&mut self, data: &[u8]) {
        let _ = unsafe { BCryptHashData(self.0, data, 0) };
    }
    /// Si algo falló, sale una huella que no coincide con ninguna.
    pub fn finish(self) -> [u8; 32] {
        let mut out = [0u8; 32];
        let _ = unsafe { BCryptFinishHash(self.0, &mut out, 0) };
        out
    }
}

impl Drop for Sha256 {
    fn drop(&mut self) {
        let _ = unsafe { BCryptDestroyHash(self.0) };
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(HEX[(b >> 4) as usize].to_ascii_lowercase() as char);
        s.push(HEX[(b & 15) as usize].to_ascii_lowercase() as char);
    }
    s
}

/// Base64 de direcciones (con «-» y «_», sin relleno).
pub(crate) fn base64_url(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len() * 4 / 3 + 3);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(A[(n >> (18 - 6 * i)) as usize & 63] as char);
        }
    }
    out
}
