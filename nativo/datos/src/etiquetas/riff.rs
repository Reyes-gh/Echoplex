//! WAV y AIFF.

use super::lector::{Lector, Zona, alto, bajo, en_ms, en_ticks};
use super::valores::{entero, utf8};
use super::{Bloque, Fallo, Que, Sale, id3v2};

pub fn wav(l: &mut Lector, que: Que) -> Sale<(Bloque, i64)> {
    let c = l.justo(0, 12)?;
    if !c.starts_with(b"RIFF") {
        return Err(Fallo::Danado);
    }
    let es_wave = &c[8..12] == b"WAVE";
    let (mut id3, mut info, mut mid) = (None, None, None);
    let mut por_segundo = None;
    let mut ticks = 0;
    let mut pos = 12;
    loop {
        // los trozos empiezan en par
        pos += pos & 1;
        let c = l.ver(pos, 12)?;
        let tam = bajo(c.get(4..8).unwrap_or(&[]));
        match c.get(..4).unwrap_or(&[]) {
            b"fmt " if es_wave => {
                let f = l.justo(pos + 8, 16)?;
                let n = bajo(&f[8..12]);
                let t = super::Tecnica { kbps: (n as f64 * 8.0 / 1000.0).round_ties_even() as u32, hz: bajo(&f[4..8]), bits: bajo(&f[14..16]), canales: bajo(&f[2..4]) };
                por_segundo = Some(n);
                l.tecnica = t;
            }
            b"data" if es_wave => {
                if let Some(n) = por_segundo {
                    ticks += en_ticks(tam as f64 / n as f64)?;
                }
            }
            b"LIST" => match c.get(8..12).unwrap_or(&[]) {
                b"INFO" if info.is_none() => info = Some(lista(l, pos + 12, tam, false)?),
                b"MID " if mid.is_none() => mid = Some(lista(l, pos + 12, tam, true)?),
                _ => {}
            },
            b"id3 " | b"ID3 " | b"ID32" if id3.is_none() => id3 = Some(id3v2::leer(l, pos + 8, que)?),
            _ => {}
        }
        pos += 8 + tam as u64;
        if pos + 8 >= l.largo {
            break;
        }
    }
    if por_segundo.is_none() {
        return Err(Fallo::Danado);
    }
    let sin_id3 = id3.is_none();
    let mut b = Bloque::juntar([id3, info, mid].into_iter().flatten());
    if sin_id3 {
        // como en los MP3: sin ID3v2 se inventaba uno, que traduce los géneros
        let n = id3v2::con_nombre(b.generos.clone());
        if !n.is_empty() {
            b.generos = n;
        }
    }
    Ok((b, ticks / 10_000))
}

/// Un LIST de tipo INFO o MID: nombre de cuatro letras, tamaño y texto.
fn lista(l: &mut Lector, pos: u64, tam: u32, mid: bool) -> Sale<Bloque> {
    let largo = tam.checked_sub(4).ok_or(Fallo::Danado)? as usize;
    if pos + largo as u64 > l.largo {
        return Err(Fallo::Danado);
    }
    let mut z = Zona::de_archivo(l, pos, largo);
    let mut campos: Vec<([u8; 4], String)> = Vec::new();
    let mut i = 0;
    while i + 8 < largo {
        let c = z.justo(i, 8)?;
        let id = [c[0], c[1], c[2], c[3]];
        let n = bajo(&c[4..8]) as usize;
        let b = z.justo(i + 8, n)?;
        let fin = b.iter().rposition(|x| *x != 0).map_or(0, |f| f + 1);
        campos.push((id, utf8(&b[..fin])));
        i += 8 + n + (n & 1);
    }
    let todos = |id: &[u8; 4]| campos.iter().filter(|c| c.0 == *id).map(|c| c.1.clone()).collect::<Vec<_>>();
    let uno = |id| todos(id).into_iter().find(|t| !t.is_empty());
    let num = |id| todos(id).iter().find_map(|t| entero(t)).unwrap_or(0);
    Ok(if mid {
        Bloque { titulo: uno(b"TITL"), artistas: todos(b"IART"), generos: todos(b"GENR"), pista: num(b"PRT1"), ..Default::default() }
    } else {
        Bloque {
            titulo: uno(b"INAM"),
            artistas: todos(b"ISTR"),
            artistas_album: todos(b"IART"),
            album: uno(b"DIRC"),
            generos: todos(b"IGNR"),
            ano: num(b"ICRD"),
            pista: num(b"IPRT"),
            ..Default::default()
        }
    })
}

pub fn aiff(l: &mut Lector, que: Que) -> Sale<(Bloque, i64)> {
    let c = l.justo(0, 12)?;
    if !c.starts_with(b"FORM") || &c[8..12] != b"AIFF" {
        return Err(Fallo::Danado);
    }
    let (mut comun, mut id3, mut sonido) = (None, None, false);
    let mut pos = 12;
    while pos < l.largo {
        let c = l.ver(pos, 8)?;
        let tam = alto(c.get(4..8).unwrap_or(&[]));
        match c.get(..4).unwrap_or(&[]) {
            b"COMM" => {
                comun.get_or_insert(pos);
            }
            b"ID3 " => {
                id3.get_or_insert(pos);
            }
            b"SSND" => sonido = true,
            _ => {}
        }
        pos += 8 + tam as u64;
    }
    let b: [u8; 26] = l.justo(comun.ok_or(Fallo::Danado)?, 26)?.try_into().map_err(|_| Fallo::Danado)?;
    if !sonido {
        return Err(Fallo::Danado);
    }
    let tramas = alto(&b[10..14]);
    // muestras por segundo, en coma flotante de 80 bits
    let exp = ((b[16] as i32 & 0x7f) << 8 | b[17] as i32) - 16_383;
    let hz = (alto(&b[18..22]) as f64 * 2f64.powi(exp - 31) + alto(&b[22..26]) as f64 * 2f64.powi(exp - 63)).trunc();
    let ms = if b[16] & 0x80 == 0 && hz >= 1.0 { en_ms(tramas as f64 / hz)? } else { 0 };
    let (canales, bits) = ((b[8] as u32) << 8 | b[9] as u32, (b[14] as u32) << 8 | b[15] as u32);
    l.tecnica = super::Tecnica { kbps: super::kbps(tramas as u64 * canales as u64 * bits.div_ceil(8) as u64, ms), hz: hz as u32, bits, canales };
    let b = match id3 {
        Some(p) => id3v2::leer(l, p + 8, que)?,
        None => Bloque::default(),
    };
    Ok((b, ms))
}
