//! ID3v1: los 128 últimos bytes de un MP3.

use super::Bloque;
use super::valores::{entero, genero_n, latin1};

pub fn leer(b: &[u8]) -> Option<Bloque> {
    let b: &[u8; 128] = b.first_chunk()?;
    if !b.starts_with(b"TAG") {
        return None;
    }
    let t = |r: std::ops::Range<usize>| {
        let s = latin1(&b[r]);
        let s = s.trim();
        s.split('\0').next().unwrap_or("").to_string()
    };
    let con = |s: String| Some(s).filter(|s| !s.is_empty());
    Some(Bloque {
        titulo: con(t(3..33)),
        artistas: con(t(33..63)).map(|a| a.split(';').map(str::to_string).collect()).unwrap_or_default(),
        album: con(t(63..93)),
        ano: entero(&t(93..97)).unwrap_or(0),
        pista: if b[125] == 0 { b[126] as u32 } else { 0 },
        generos: genero_n(b[127]).map(|g| vec![g.to_string()]).unwrap_or_default(),
        ..Default::default()
    })
}
