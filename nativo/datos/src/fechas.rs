//! Fechas como las de C#: décimas de microsegundo desde el año 1, en hora local, y escritas en los JSON con su desfase.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Time::{SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime};

pub const SEGUNDO: i64 = 10_000_000;
pub const DIA: i64 = 86_400 * SEGUNDO;
/// De las fechas de los archivos de Windows (desde 1601) a las de .NET.
pub const DESDE_1601: i64 = 504_911_232_000_000_000;

const LOCAL: i64 = 0;
const UTC: i64 = 1;
const SIN_DECIR: i64 = 2;

/// Un momento, con la hora del reloj de pared. Los dos bits de abajo dicen cómo se escribe (con desfase, «Z» o sin nada).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Fecha(i64);

impl Default for Fecha {
    fn default() -> Self {
        Self::NUNCA
    }
}

impl PartialOrd for Fecha {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Fecha {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.ticks().cmp(&o.ticks())
    }
}

/// Año, mes, día, hora, minuto y segundo.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Partes {
    pub ano: i32,
    pub mes: u32,
    pub dia: u32,
    pub hora: u32,
    pub minuto: u32,
    pub segundo: u32,
}

/// Días desde el 1-1-1 hasta esa fecha.
pub fn dias_de(ano: i32, mes: u32, dia: u32) -> i64 {
    let (a, m) = if mes <= 2 { (ano as i64 - 1, mes as i64 + 9) } else { (ano as i64, mes as i64 - 3) };
    let era = a.div_euclid(400);
    let ae = a.rem_euclid(400);
    era * 146_097 + ae * 365 + ae / 4 - ae / 100 + (153 * m + 2) / 5 + dia as i64 - 1 - 306
}

/// Al revés que [`dias_de`].
pub fn fecha_de(dias: i64) -> (i32, u32, u32) {
    let z = dias + 306;
    let era = z.div_euclid(146_097);
    let d = z.rem_euclid(146_097);
    let ae = (d - d / 1460 + d / 36_524 - d / 146_096) / 365;
    let da = d - (365 * ae + ae / 4 - ae / 100);
    let m = (5 * da + 2) / 153;
    let mes = if m < 10 { m + 3 } else { m - 9 };
    ((ae + era * 400 + (mes <= 2) as i64) as i32, mes as u32, (da - (153 * m + 2) / 5 + 1) as u32)
}

fn a_sistema(ticks: i64) -> SYSTEMTIME {
    let (a, m, d) = fecha_de(ticks.div_euclid(DIA));
    let s = ticks.rem_euclid(DIA) / SEGUNDO;
    SYSTEMTIME {
        wYear: a.clamp(1601, 30_000) as u16,
        wMonth: m as u16,
        wDay: d as u16,
        wHour: (s / 3600) as u16,
        wMinute: (s / 60 % 60) as u16,
        wSecond: (s % 60) as u16,
        ..Default::default()
    }
}

fn de_sistema(s: &SYSTEMTIME) -> i64 {
    dias_de(s.wYear as i32, s.wMonth as u32, s.wDay as u32) * DIA + (s.wHour as i64 * 3600 + s.wMinute as i64 * 60 + s.wSecond as i64) * SEGUNDO
}

/// Lo que hay que sumar a la hora universal para tener la de aquí, en ese momento.
fn desfase_de_utc(ticks: i64) -> i64 {
    let (u, mut l) = (a_sistema(ticks), SYSTEMTIME::default());
    // SAFETY: las dos estructuras son nuestras; sin zona, la del sistema.
    if ticks < DIA || unsafe { SystemTimeToTzSpecificLocalTime(None, &u, &mut l) }.is_err() { 0 } else { de_sistema(&l) - de_sistema(&u) }
}

fn desfase_de_local(ticks: i64) -> i64 {
    let (l, mut u) = (a_sistema(ticks), SYSTEMTIME::default());
    // SAFETY: igual.
    if ticks < DIA || unsafe { TzSpecificLocalTimeToSystemTime(None, &l, &mut u) }.is_err() { 0 } else { de_sistema(&l) - de_sistema(&u) }
}

impl Fecha {
    /// `default(DateTime)`: nunca.
    pub const NUNCA: Fecha = Fecha(SIN_DECIR);

    fn con(ticks: i64, tipo: i64) -> Self {
        Self(ticks << 2 | tipo)
    }

    pub fn local(ticks: i64) -> Self {
        Self::con(ticks, LOCAL)
    }

    pub fn ahora() -> Self {
        Self::de_utc(ahora_utc())
    }

    /// De hora universal (la de los archivos) a la de aquí.
    pub fn de_utc(ticks: i64) -> Self {
        Self::con(ticks + desfase_de_utc(ticks), LOCAL)
    }

    pub fn ticks(self) -> i64 {
        self.0 >> 2
    }

    /// Hora universal de esta fecha.
    pub fn utc(self) -> i64 {
        if self.0 & 3 == UTC { self.ticks() } else { self.ticks() - desfase_de_local(self.ticks()) }
    }

    pub fn es_nunca(self) -> bool {
        self.ticks() == 0
    }

    /// La medianoche de ese día.
    pub fn dia(self) -> Self {
        Self::con(self.ticks().div_euclid(DIA) * DIA, self.0 & 3)
    }

    pub fn mas_dias(self, dias: i64) -> Self {
        self.mas(dias.saturating_mul(DIA))
    }

    pub fn mas(self, ticks: i64) -> Self {
        Self::con(self.ticks().saturating_add(ticks).clamp(0, 3_155_378_975_999_999_999), self.0 & 3)
    }

    /// 1 = lunes … 7 = domingo.
    pub fn dia_semana(self) -> u32 {
        (self.ticks().div_euclid(DIA)).rem_euclid(7) as u32 + 1
    }

    pub fn dia_del_ano(self) -> u32 {
        let p = self.partes();
        (dias_de(p.ano, p.mes, p.dia) - dias_de(p.ano, 1, 1)) as u32 + 1
    }

    pub fn partes(self) -> Partes {
        let t = self.ticks();
        let (ano, mes, dia) = fecha_de(t.div_euclid(DIA));
        let s = (t.rem_euclid(DIA) / SEGUNDO) as u32;
        Partes { ano, mes, dia, hora: s / 3600, minuto: s / 60 % 60, segundo: s % 60 }
    }

    /// «2026-05-31»: la clave de los segundos por día y de las copias.
    pub fn clave_dia(self) -> String {
        let p = self.partes();
        format!("{:04}-{:02}-{:02}", p.ano, p.mes, p.dia)
    }

    /// Como la escribe System.Text.Json.
    pub fn iso(self) -> String {
        let p = self.partes();
        let mut s = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", p.ano, p.mes, p.dia, p.hora, p.minuto, p.segundo);
        let f = self.ticks().rem_euclid(SEGUNDO);
        if f > 0 {
            s.push_str(format!(".{f:07}").trim_end_matches('0'));
        }
        match self.0 & 3 {
            UTC => s.push('Z'),
            LOCAL => {
                let m = desfase_de_local(self.ticks()) / (60 * SEGUNDO);
                s.push_str(&format!("{}{:02}:{:02}", if m < 0 { '-' } else { '+' }, m.abs() / 60, m.abs() % 60));
            }
            _ => {}
        }
        s
    }

    /// Lee una fecha ISO 8601; `None` si no lo es.
    pub fn de_iso(s: &str) -> Option<Self> {
        let b = s.as_bytes();
        let num = |i: usize, n: usize| -> Option<i64> {
            let t = b.get(i..i + n)?;
            t.iter().all(u8::is_ascii_digit).then(|| t.iter().fold(0, |a, c| a * 10 + (c - b'0') as i64))
        };
        let es = |i: usize, c: u8| b.get(i) == Some(&c);
        let (a, m, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
        if !es(4, b'-') || !es(7, b'-') || a == 0 || !(1..=12).contains(&m) || d == 0 {
            return None;
        }
        let dias = dias_de(a as i32, m as u32, d as u32);
        if fecha_de(dias) != (a as i32, m as u32, d as u32) {
            return None;
        }
        if b.len() == 10 {
            return Some(Self::con(dias * DIA, SIN_DECIR));
        }
        let (h, mi) = (num(11, 2)?, num(14, 2)?);
        if !es(10, b'T') || !es(13, b':') || h > 23 || mi > 59 {
            return None;
        }
        let (mut i, mut seg, mut frac) = (16, 0, 0);
        if es(16, b':') {
            seg = num(17, 2).filter(|s| *s < 60)?;
            i = 19;
            if es(19, b'.') {
                i = 20;
                let mut peso = SEGUNDO / 10;
                while let Some(c) = b.get(i).filter(|c| c.is_ascii_digit()) {
                    frac += (c - b'0') as i64 * peso;
                    peso /= 10;
                    i += 1;
                }
            }
        }
        let t = dias * DIA + (h * 3600 + mi * 60 + seg) * SEGUNDO + frac;
        match b.get(i) {
            None => Some(Self::con(t, SIN_DECIR)),
            Some(b'Z') if b.len() == i + 1 => Some(Self::con(t, UTC)),
            Some(s @ (b'+' | b'-')) => {
                let min = num(i + 1, 2)? * 60 + if b.len() > i + 3 { num(i + 4, 2)? } else { 0 };
                Some(Self::de_utc(if *s == b'-' { t + min * 60 * SEGUNDO } else { t - min * 60 * SEGUNDO }))
            }
            _ => None,
        }
    }
}

/// Ahora, en hora universal.
pub fn ahora_utc() -> i64 {
    // SAFETY: no recibe nada.
    let f = unsafe { GetSystemTimeAsFileTime() };
    ((f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64) + DESDE_1601
}

impl Serialize for Fecha {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.iso())
    }
}

impl<'de> Deserialize<'de> for Fecha {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Fecha::de_iso(&s).ok_or_else(|| serde::de::Error::custom("fecha"))
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn ida_y_vuelta() {
        assert_eq!((dias_de(1, 1, 1), dias_de(1601, 1, 1)), (0, 584_388));
        for d in (0..3_600_000).step_by(37) {
            let (a, m, dd) = fecha_de(d);
            assert_eq!(dias_de(a, m, dd), d);
        }
        for s in ["0001-01-01T00:00:00", "2026-02-03T04:05:06.12Z", "2024-02-29T10:00:00"] {
            assert_eq!(Fecha::de_iso(s).map(Fecha::iso).as_deref(), Some(s));
        }
        assert!(["2025-02-29T00:00:00", "2025-1-1", "x", "2025-01-01T25:00:00"].iter().all(|s| Fecha::de_iso(s).is_none()));
        // 31-5-2026 fue domingo
        assert_eq!(Fecha::de_iso("2026-05-31").map(|f| (f.dia_semana(), f.dia_del_ano())), Some((7, 151)));
        let a = Fecha::ahora();
        assert_eq!(Fecha::de_iso(&a.iso()), Some(a));
    }
}
