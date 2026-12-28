//! Números, fechas y duraciones como los enseña Echoplex (en español, sin depender del idioma de Windows).

use crate::fechas::{DIA, Fecha, SEGUNDO};

const DIAS: [&str; 7] = ["lunes", "martes", "miércoles", "jueves", "viernes", "sábado", "domingo"];
const MESES: [&str; 12] =
    ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"];
const MESES_CORTOS: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic"];

/// 12345 → «12.345».
pub fn miles(n: i64) -> String {
    let c = n.unsigned_abs().to_string();
    let mut s = String::from(if n < 0 { "-" } else { "" });
    for (i, x) in c.chars().enumerate() {
        if i > 0 && (c.len() - i) % 3 == 0 {
            s.push('.');
        }
        s.push(x);
    }
    s
}

/// «1 canción», «1.234 canciones».
pub fn canciones(n: usize) -> String {
    if n == 1 { "1 canción".into() } else { format!("{} canciones", miles(n as i64)) }
}

pub fn dia_semana(f: Fecha) -> &'static str {
    DIAS.get(f.dia_semana() as usize - 1).unwrap_or(&"")
}

fn mes(f: Fecha, de: &[&'static str; 12]) -> &'static str {
    de.get(f.partes().mes as usize - 1).unwrap_or(&"")
}

/// «7 ene 2026».
pub fn dia_mes_ano(f: Fecha) -> String {
    format!("{} {} {}", f.partes().dia, mes(f, &MESES_CORTOS), f.partes().ano)
}

/// «7 de enero de 2026».
pub fn dia_largo(f: Fecha) -> String {
    format!("{} de {} de {}", f.partes().dia, mes(f, &MESES), f.partes().ano)
}

/// «Miércoles, 7 de enero».
pub fn hoy_es(f: Fecha) -> String {
    let d = dia_semana(f);
    let mayus: String = d.chars().take(1).map(crate::texto::mayuscula).chain(d.chars().skip(1)).collect();
    format!("{mayus}, {} de {}", f.partes().dia, mes(f, &MESES))
}

/// «miércoles 7 ene».
pub fn dia_corto(f: Fecha) -> String {
    format!("{} {} {}", dia_semana(f), f.partes().dia, mes(f, &MESES_CORTOS))
}

/// «3 h 20 min», «4 min», «12 s».
pub fn duracion(segundos: f64) -> String {
    let s = segundos.max(0.0) as u64;
    match s {
        3600.. => format!("{} h {} min", s / 3600, s / 60 % 60),
        60.. => format!("{} min", s / 60),
        _ => format!("{s} s"),
    }
}

/// «hace 5 min», «ayer, 21:30», «lunes, 10:00», «7 ene 2026».
pub fn hace(cuando: Fecha, ahora: Fecha) -> String {
    let d = ahora.ticks() - cuando.ticks();
    let hora = || format!("{:02}:{:02}", cuando.partes().hora, cuando.partes().minuto);
    let (hoy, su_dia) = (ahora.dia().ticks(), cuando.dia().ticks());
    if d < 60 * SEGUNDO {
        "ahora mismo".into()
    } else if d < 3600 * SEGUNDO {
        format!("hace {} min", d / (60 * SEGUNDO))
    } else if d < DIA && su_dia == hoy {
        format!("hace {} h", d / (3600 * SEGUNDO))
    } else if su_dia == hoy - DIA {
        format!("ayer, {}", hora())
    } else if d < 7 * DIA {
        format!("{}, {}", dia_semana(cuando), hora())
    } else {
        dia_mes_ano(cuando)
    }
}
