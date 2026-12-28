//! Dónde empieza cada carácter visible y cada palabra. Posiciones en unidades UTF-16, como en WPF.

/// (letra, unidades que ocupa) en `i`; una pareja suelta cuenta como una.
pub(crate) fn letra(u: &[u16], i: usize) -> (u32, usize) {
    let a = u[i] as u32;
    match u.get(i + 1) {
        Some(&b) if (0xD800..0xDC00).contains(&a) && (0xDC00..0xE000).contains(&b) => (0x10000 + ((a - 0xD800) << 10) + (b as u32 - 0xDC00), 2),
        _ => (a, 1),
    }
}

/// Se pega a la letra anterior (tildes sueltas, selectores, tonos de piel, unión de emojis).
fn pegada(c: u32) -> bool {
    matches!(c, 0x300..=0x36F | 0x483..=0x489 | 0x591..=0x5BD | 0x610..=0x61A | 0x64B..=0x65F | 0x900..=0x903 | 0x93A..=0x93C | 0x93E..=0x94F
        | 0xE31 | 0xE34..=0xE3A | 0xE47..=0xE4E | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x200C..=0x200D | 0x20D0..=0x20FF | 0x3099..=0x309A
        | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F | 0xE0100..=0xE01EF)
}

/// Límites de carácter visible: 0, …, u.len().
pub(crate) fn cortes(u: &[u16], v: &mut Vec<usize>) {
    v.clear();
    v.push(0);
    let (mut i, mut antes, mut banderas) = (0, 0u32, 0);
    while i < u.len() {
        let (c, n) = letra(u, i);
        let bandera = (0x1F1E6..=0x1F1FF).contains(&c);
        let junta = pegada(c) || antes == 0x200D || (antes == 13 && c == 10) || (bandera && banderas % 2 == 1);
        if i > 0 && !junta { v.push(i); }
        banderas = if bandera { banderas + 1 } else { 0 };
        antes = c;
        i += n;
    }
    if !u.is_empty() { v.push(u.len()); }
}

#[derive(PartialEq, Clone, Copy)]
enum Clase { Linea, Tab, Hueco, Han, Hira, Kata, Palabra, Signo }

fn clase(c: u32) -> Clase {
    match c {
        10 | 13 => Clase::Linea,
        9 => Clase::Tab,
        0x3400..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF => Clase::Han,
        0x3040..=0x309F => Clase::Hira,
        0x30A0..=0x30FF | 0xFF66..=0xFF9F => Clase::Kata,
        _ => match char::from_u32(c) {
            Some(c) if c.is_whitespace() => Clase::Hueco,
            Some(c) if c.is_alphanumeric() => Clase::Palabra,
            _ => Clase::Signo,
        },
    }
}

/// Dónde empieza cada palabra (y el final), como para Ctrl+flecha y el doble clic de WPF:
/// los espacios van con lo que les precede.
pub(crate) fn palabras(u: &[u16], cortes: &[usize]) -> Vec<usize> {
    let mut v = vec![0];
    let mut antes = None;
    for (k, &i) in cortes.iter().enumerate() {
        if i >= u.len() { break; }
        let mut c = clase(letra(u, i).0);
        // don't, l'été: el apóstrofo entre letras no parte la palabra
        if matches!(letra(u, i).0, 0x27 | 0x2019) && antes == Some(Clase::Palabra) && cortes.get(k + 1).is_some_and(|&j| j < u.len() && clase(letra(u, j).0) == Clase::Palabra) { c = Clase::Palabra; }
        if let Some(a) = antes {
            let sigue = (c == Clase::Hueco && !matches!(a, Clase::Linea | Clase::Tab)) || (c == a && !matches!(c, Clase::Han | Clase::Linea));
            if !sigue { v.push(i); }
        }
        // tras un hueco que sigue a una palabra, la clase pasa a ser hueco: lo siguiente empieza otra
        antes = Some(c);
    }
    if !u.is_empty() { v.push(u.len()); }
    v
}
