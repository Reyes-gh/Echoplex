//! Lo que se le pide a Windows (huellas, azar, orden natural, hora local) y las mayúsculas y rutas como en C#.

use std::cmp::Ordering;
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Security::Cryptography::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime};
use windows::Win32::UI::Shell::StrCmpLogicalW;
use windows::core::PCWSTR;

fn huella<const N: usize>(algoritmo: BCRYPT_ALG_HANDLE, datos: &[u8]) -> [u8; N] {
    let mut h = [0; N];
    // solo falla sin memoria; una huella a ceros no coincide con nada
    let _ = unsafe { BCryptHash(algoritmo, None, datos, &mut h) };
    h
}

pub fn md5(datos: &[u8]) -> [u8; 16] {
    huella(BCRYPT_MD5_ALG_HANDLE, datos)
}

pub fn sha1(datos: &[u8]) -> [u8; 20] {
    huella(BCRYPT_SHA1_ALG_HANDLE, datos)
}

pub fn sha256(datos: &[u8]) -> [u8; 32] {
    huella(BCRYPT_SHA256_ALG_HANDLE, datos)
}

pub fn aleatorio(salida: &mut [u8]) {
    let r = unsafe { BCryptGenRandom(None, salida, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(r.is_ok(), "sin generador de azar");
}

/// Un número de 0 a `n-1`.
pub fn al_azar(n: usize) -> usize {
    let mut b = [0; 8];
    aleatorio(&mut b);
    (u64::from_le_bytes(b) % n.max(1) as u64) as usize
}

pub fn hex(b: &[u8]) -> String {
    b.iter().flat_map(|x| [x >> 4, x & 15]).map(|d| char::from_digit(d.into(), 16).unwrap_or('0')).collect()
}

pub fn ancha(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// El orden del Explorador (2 < 10), de cadenas ya con [`ancha`].
pub fn natural_anchas(a: &[u16], b: &[u16]) -> Ordering {
    // SAFETY: las dos acaban en cero
    unsafe { StrCmpLogicalW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr())) }.cmp(&0)
}

pub fn natural(a: &str, b: &str) -> Ordering {
    natural_anchas(&ancha(a), &ancha(b))
}

/// Ordena (estable) por el orden natural de la clave de cada uno, sacándola una sola vez.
pub fn por_natural<T>(v: &mut Vec<T>, clave: impl Fn(&T) -> Vec<u16>) {
    let mut c: Vec<(Vec<u16>, T)> = std::mem::take(v).into_iter().map(|x| (clave(&x), x)).collect();
    c.sort_by(|a, b| natural_anchas(&a.0, &b.0));
    v.extend(c.into_iter().map(|x| x.1));
}

fn una(c: char, mut i: impl Iterator<Item = char>) -> char {
    match (i.next(), i.next()) {
        (Some(x), None) => x,
        _ => c,
    }
}

/// `ToLowerInvariant`.
pub fn minusculas(s: &str) -> String {
    if s.is_ascii() { s.to_ascii_lowercase() } else { s.chars().map(|c| una(c, c.to_lowercase())).collect() }
}

pub fn mayuscula(c: char) -> char {
    una(c, c.to_uppercase())
}

/// `OrdinalIgnoreCase`.
pub fn igual(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || (!(a.is_ascii() && b.is_ascii()) && a.chars().map(mayuscula).eq(b.chars().map(mayuscula)))
}

/// La clave para juntar lo que solo cambia en mayúsculas.
pub fn clave(s: &str) -> String {
    if s.is_ascii() { s.to_ascii_uppercase() } else { s.chars().map(mayuscula).collect() }
}

pub fn empieza(s: &str, prefijo: &str) -> bool {
    s.get(..prefijo.len()).is_some_and(|i| i.eq_ignore_ascii_case(prefijo))
}

fn barra(c: char) -> bool {
    c == '\\' || c == '/'
}

pub fn nombre(ruta: &str) -> &str {
    ruta.rsplit(|c| barra(c) || c == ':').next().unwrap_or(ruta)
}

/// Con el punto.
pub fn extension(ruta: &str) -> &str {
    let n = nombre(ruta);
    n.rfind('.').filter(|i| i + 1 < n.len()).map_or("", |i| &n[i..])
}

/// `Path.GetDirectoryName`: nada en la raíz de una unidad o de un recurso de red.
pub fn padre(ruta: &str) -> Option<&str> {
    let unidad = ruta.as_bytes().get(1) == Some(&b':');
    let raiz = if unidad {
        if ruta.as_bytes().get(2).is_some_and(|b| barra(*b as char)) { 3 } else { 2 }
    } else if ruta.starts_with(r"\\") {
        let mut barras = ruta.match_indices(barra).skip(2).map(|x| x.0);
        barras.nth(1).unwrap_or(ruta.len())
    } else {
        0
    };
    if ruta.len() <= raiz {
        return None;
    }
    Some(&ruta[..ruta.rfind(barra).unwrap_or(0).max(raiz.min(ruta.len()))])
}

/// ¿Está `ruta` dentro de `raiz`?
pub fn dentro(ruta: &str, raiz: &str) -> bool {
    let base = raiz.trim_end_matches(barra);
    let (mut r, mut b) = (ruta.chars(), base.chars());
    for x in b.by_ref() {
        if r.next().is_none_or(|y| mayuscula(y) != mayuscula(x)) {
            return false;
        }
    }
    r.next().is_some_and(barra) && ruta.len() > raiz.len()
}

// ---------- fechas ----------

/// Ticks entre el año 1 y 1601 (FILETIME).
const A_1601: i64 = 504_911_232_000_000_000;
const UNIX: i64 = 621_355_968_000_000_000;

fn a_filetime(t: i64) -> FILETIME {
    let f = (t - A_1601) as u64;
    FILETIME { dwLowDateTime: f as u32, dwHighDateTime: (f >> 32) as u32 }
}

fn de_filetime(f: FILETIME) -> i64 {
    ((u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime)) as i64) + A_1601
}

pub fn ahora_utc() -> i64 {
    de_filetime(unsafe { GetSystemTimeAsFileTime() })
}

/// Cuánto adelanta la hora local a la UTC en ese momento. `de_local`: `t` es hora local.
fn desfase(t: i64, de_local: bool) -> i64 {
    let segundo = t - t.rem_euclid(10_000_000);
    if segundo < A_1601 {
        return desfase(A_1601 + 864_000_000_000, de_local);
    }
    let (mut a, mut b, mut f) = (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
    let bien = unsafe {
        FileTimeToSystemTime(&a_filetime(segundo), &mut a).is_ok()
            && if de_local { TzSpecificLocalTimeToSystemTime(None, &a, &mut b) } else { SystemTimeToTzSpecificLocalTime(None, &a, &mut b) }.is_ok()
            && SystemTimeToFileTime(&b, &mut f).is_ok()
    };
    match bien {
        true if de_local => segundo - de_filetime(f),
        true => de_filetime(f) - segundo,
        false => 0,
    }
}

/// `ToUniversalTime` de una hora local.
pub fn a_utc(local: i64) -> i64 {
    (local - desfase(local, true)).max(0)
}

pub fn a_local(utc: i64) -> i64 {
    utc + desfase(utc, false)
}

pub fn unix_ms(utc: i64) -> i64 {
    (utc - UNIX).div_euclid(10_000)
}

fn civil(dias: i64) -> (i64, i64, i64) {
    // días desde el 0000-03-01 (algoritmo de Howard Hinnant)
    let z = dias + 306;
    let era = z.div_euclid(146_097);
    let d = z - era * 146_097;
    let a = (d - d / 1460 + d / 36524 - d / 146_096) / 365;
    let resto = d - (365 * a + a / 4 - a / 100);
    let m = (5 * resto + 2) / 153;
    let mes = if m < 10 { m + 3 } else { m - 9 };
    (a + era * 400 + i64::from(mes <= 2), mes, resto - (153 * m + 2) / 5 + 1)
}

fn dias_de(a: i64, m: i64, d: i64) -> i64 {
    let a = a - i64::from(m <= 2);
    let era = a.div_euclid(400);
    let y = a - era * 400;
    let dia = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + y * 365 + y / 4 - y / 100 + dia - 306
}

fn partes(t: i64) -> (i64, i64, i64, i64, i64, i64) {
    let s = t.max(0) / 10_000_000;
    let (a, m, d) = civil(s / 86_400);
    (a, m, d, s / 3600 % 24, s / 60 % 60, s % 60)
}

/// `yyyy-MM-ddTHH:mm:ss.fffZ` de una fecha en UTC.
pub fn iso(utc: i64) -> String {
    let (a, m, d, h, n, s) = partes(utc);
    format!("{a:04}-{m:02}-{d:02}T{h:02}:{n:02}:{s:02}.{:03}Z", utc.max(0) / 10_000 % 1000)
}

/// Como escribe .NET una hora local en JSON: con siete decimales (sin ceros de sobra) y su desfase.
pub fn iso_local(utc: i64) -> String {
    let local = a_local(utc);
    let (a, m, d, h, n, s) = partes(local);
    let mut frac = format!(".{:07}", local % 10_000_000);
    frac.truncate(frac.trim_end_matches('0').trim_end_matches('.').len());
    let dif = (local - utc) / 600_000_000;
    format!("{a:04}-{m:02}-{d:02}T{h:02}:{n:02}:{s:02}{frac}{}{:02}:{:02}", if dif < 0 { '-' } else { '+' }, dif.abs() / 60, dif.abs() % 60)
}

/// De vuelta a UTC (sin desfase ni «Z», es hora local).
pub fn de_iso(s: &str) -> Option<i64> {
    let num = |i: usize, n: usize| s.get(i..i + n)?.parse::<i64>().ok();
    let base = (dias_de(num(0, 4)?, num(5, 2)?, num(8, 2)?) * 86_400 + num(11, 2)? * 3600 + num(14, 2)? * 60 + num(17, 2)?) * 10_000_000;
    let mut resto = s.get(19..)?;
    let mut frac = 0;
    if let Some(r) = resto.strip_prefix('.') {
        let n = r.bytes().take_while(u8::is_ascii_digit).count();
        frac = format!("{:0<7}", &r[..n.min(7)]).parse().ok()?;
        resto = &r[n..];
    }
    let t = base + frac;
    Some(match resto.as_bytes().first() {
        Some(b'Z') => t,
        Some(c @ (b'+' | b'-')) => {
            let dif = (resto.get(1..3)?.parse::<i64>().ok()? * 60 + resto.get(4..6)?.parse::<i64>().ok()?) * 600_000_000;
            if *c == b'+' { t - dif } else { t + dif }
        }
        _ => a_utc(t),
    })
}

/// `yyyy-MM-dd HH:mm:ss` de ahora, para el registro.
pub fn ahora_texto() -> String {
    let (a, m, d, h, n, s) = partes(a_local(ahora_utc()));
    format!("{a:04}-{m:02}-{d:02} {h:02}:{n:02}:{s:02}")
}
