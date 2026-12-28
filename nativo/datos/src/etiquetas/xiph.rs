//! Comentarios de FLAC, Vorbis y Opus: «CLAVE=valor».

use super::lector::{Zona, alto, bajo};
use super::valores::*;
use super::{Bloque, Fallo, Imagen, Que, Sale};
use crate::texto::mayuscula;

const CAMPOS: [&str; 20] = [
    "TITLE", "ARTIST", "ALBUMARTIST", "ALBUM ARTIST", "ENSEMBLE", "ALBUM", "GENRE", "DATE", "TRACKNUMBER", "DISCNUMBER", "TEMPO", "BPM", "LYRICS",
    "REPLAYGAIN_TRACK_GAIN", "REPLAYGAIN_ALBUM_GAIN", "REPLAYGAIN_TRACK_PEAK", "REPLAYGAIN_ALBUM_PEAK", "COVERART", "METADATA_BLOCK_PICTURE", "",
];
const IMAGENES: std::ops::Range<usize> = 17..19;

pub fn leer(mut z: Zona, que: Que) -> Sale<Bloque> {
    let mut v: [Vec<String>; 19] = Default::default();
    let mut i = 4 + bajo(z.justo(0, 4)?) as usize;
    let cuantos = bajo(z.justo(i, 4)?);
    i += 4;
    for _ in 0..cuantos {
        let n = bajo(z.justo(i, 4)?) as usize;
        i += 4;
        if n > z.largo().saturating_sub(i) {
            return Err(Fallo::Danado);
        }
        // primero la clave: una carátula en base64 no se lee si no hace falta
        let c = z.ver(i, n.min(64))?;
        let campo = c.iter().position(|b| *b == b'=').and_then(|p| {
            let k: String = utf8(&c[..p]).chars().map(mayuscula).collect();
            CAMPOS[..19].iter().position(|x| *x == k).map(|k| (k, p + 1))
        });
        if let Some((k, p)) = campo.filter(|(k, _)| que == Que::Todo || !IMAGENES.contains(k)) {
            let t = String::from_utf8_lossy(z.justo(i + p, n - p)?).into_owned();
            // una clave que empieza en blanco no cuenta; detrás de otra, sí
            if !t.trim().is_empty() || !v[k].is_empty() {
                v[k].push(t);
            }
        }
        i += n;
    }
    let [titulo, artistas, aa, aa2, aa3, album, generos, fecha, pista, disco, tempo, pulsos, letra, g, ga, p, pa, caratulas, dibujos] = v;
    let uno = |v: Vec<String>| v.into_iter().next();
    let mut imagenes: Vec<Imagen> = caratulas.iter().filter_map(|t| base64(t)).map(|datos| Imagen { tipo: 3, datos }).collect();
    imagenes.extend(dibujos.iter().filter_map(|t| dibujo(&base64(t)?)));
    let (tempo, pulsos) = (uno(tempo), uno(pulsos));
    // TEMPO manda si es un número a secas; si no, el BPM como lo escriben Mp3tag, Picard, Mixed In Key…
    let solo_cifras = |t: &&String| t.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let mut ritmo = tempo.as_ref().filter(|t| !t.is_empty()).or(pulsos.as_ref()).filter(solo_cifras).and_then(|t| decimal(t)).map_or(0, |v| v.round_ties_even() as u32);
    if ritmo == 0 {
        ritmo = pulsos.or(tempo).and_then(|t| decimal(t.trim().replace(',', ".").as_str())).filter(|v| *v > 0.0 && *v < 1000.0).map_or(0, |v| v.round_ties_even() as u32);
    }
    Ok(Bloque {
        titulo: uno(titulo),
        artistas,
        artistas_album: [aa, aa2, aa3].into_iter().find(|v| !v.is_empty()).unwrap_or_default(),
        album: uno(album),
        generos,
        ano: uno(fecha).map_or(0, |t| entero(&t.chars().take(4).collect::<String>()).unwrap_or(0)),
        pista: uno(pista).map_or(0, |t| antes_de_barra(&t)),
        disco: uno(disco).map_or(0, |t| antes_de_barra(&t)),
        bpm: ritmo,
        letra: uno(letra),
        volumen: [uno(g).and_then(|t| decibelios(&t)), uno(ga).and_then(|t| decibelios(&t)), uno(p).and_then(|t| decimal(&t)), uno(pa).and_then(|t| decimal(&t))],
        imagenes,
    })
}

/// Un bloque PICTURE de FLAC.
pub fn dibujo(b: &[u8]) -> Option<Imagen> {
    let num = |i: usize| b.get(i..i + 4).map(alto);
    let mut i = 8 + num(4)? as usize;
    i = i.checked_add(4 + num(i)? as usize)?.checked_add(16)?;
    let n = num(i)? as usize;
    Some(Imagen { tipo: num(0)?, datos: b.get(i + 4..)?.get(..n)?.to_vec() })
}

fn base64(t: &str) -> Option<Vec<u8>> {
    let mut v = Vec::with_capacity(t.len() / 4 * 3);
    let (mut a, mut n) = (0u32, 0);
    for c in t.bytes() {
        let x = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        a = a << 6 | x as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            v.push((a >> n) as u8);
        }
    }
    Some(v)
}
