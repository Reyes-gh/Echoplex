//! Fechas como las guarda .NET: «ticks» (décimas de microsegundo desde el año 1, en UTC) y su texto en el JSON.

use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::System::SystemInformation::GetLocalTime;

const UNIX_TICKS: i64 = 621_355_968_000_000_000;
pub(crate) const SECOND: i64 = 10_000_000;
pub(crate) const DAY: i64 = 86_400 * SECOND;

pub(crate) fn ticks_of(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => UNIX_TICKS + (d.as_nanos() / 100) as i64,
        Err(e) => UNIX_TICKS - (e.duration().as_nanos() / 100) as i64,
    }
}

pub(crate) fn now() -> i64 {
    ticks_of(SystemTime::now())
}

/// Segundos Unix de unos ticks.
pub(crate) fn unix_seconds(ticks: i64) -> i64 {
    (ticks - UNIX_TICKS).div_euclid(SECOND)
}

pub(crate) fn unix_ms() -> i64 {
    (now() - UNIX_TICKS).div_euclid(10_000)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// «2026-01-02T03:04:05.1234567Z» (los decimales, solo si los hay y sin ceros de más, como .NET).
pub(crate) fn to_iso(ticks: i64) -> String {
    let t = ticks - UNIX_TICKS;
    let (y, m, d) = civil_from_days(t.div_euclid(DAY));
    let r = t.rem_euclid(DAY);
    let s = r / SECOND;
    let mut out = format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    if r % SECOND != 0 {
        out.push_str(format!(".{:07}", r % SECOND).trim_end_matches('0'));
    }
    out.push('Z');
    out
}

/// Lee una fecha ISO 8601 (con «Z», con su diferencia horaria o sin nada, que se toma como UTC).
pub(crate) fn from_iso(s: &str) -> Option<i64> {
    let s = s.trim();
    let b = s.as_bytes();
    let num = |a: usize, z: usize| s.get(a..z)?.parse::<i64>().ok();
    let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    if b[4] != b'-' || b[7] != b'-' || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let mut t = UNIX_TICKS + days_from_civil(y, m, d) * DAY;
    if b.len() == 10 {
        return Some(t);
    }
    t += num(11, 13)? * 3600 * SECOND + num(14, 16)? * 60 * SECOND;
    let mut rest = s.get(16..)?;
    if let Some(r) = rest.strip_prefix(':') {
        t += r.get(..2)?.parse::<i64>().ok()? * SECOND;
        rest = r.get(2..)?;
    }
    if let Some(r) = rest.strip_prefix('.') {
        let n = r.bytes().take_while(u8::is_ascii_digit).count();
        let digits: String = r[..n].chars().chain("0000000".chars()).take(7).collect();
        t += digits.parse::<i64>().ok()?;
        rest = &r[n..];
    }
    if let Some(sign) = rest.chars().next().filter(|c| matches!(c, '+' | '-')) {
        let (h, mi) = (rest.get(1..3)?.parse::<i64>().ok()?, rest.get(4..6).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0));
        let off = (h * 60 + mi) * 60 * SECOND;
        t += if sign == '+' { -off } else { off };
    }
    Some(t)
}

/// Fecha de una cabecera HTTP («Wed, 21 Oct 2026 07:28:00 GMT»).
pub(crate) fn from_http(s: &str) -> Option<i64> {
    let mut p = s.split_once(',')?.1.split_whitespace();
    let d: i64 = p.next()?.parse().ok()?;
    let name = p.next()?;
    let m = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|x| *x == name)? as i64 + 1;
    let y: i64 = p.next()?.parse().ok()?;
    let mut h = p.next()?.split(':').map(|x| x.parse::<i64>().ok());
    let (h, mi, se) = (h.next()??, h.next()??, h.next()??);
    Some(UNIX_TICKS + days_from_civil(y, m, d) * DAY + (h * 3600 + mi * 60 + se) * SECOND)
}

/// Hora local para los registros: año, mes, día, hora, minuto, segundo y milésimas.
pub(crate) fn local() -> [u16; 7] {
    let t = unsafe { GetLocalTime() };
    [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds]
}
