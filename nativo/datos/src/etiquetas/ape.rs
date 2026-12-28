//! Etiquetas APEv2 (también en algunos MP3) y archivos de Monkey's Audio.

use super::lector::{Lector, Zona, bajo, en_ms};
use super::valores::*;
use super::{Bloque, Fallo, Imagen, Que, Sale};
use crate::texto::iguales;

pub struct Pie {
    tam: u32,
    campos: u32,
    marcas: u32,
}

impl Pie {
    pub fn leer(b: &[u8]) -> Option<Self> {
        let b: &[u8; 32] = b.first_chunk()?;
        b.starts_with(b"APETAGEX").then(|| Self { tam: bajo(&b[12..16]), campos: bajo(&b[16..20]), marcas: bajo(&b[20..24]) })
    }

    /// Lo que ocupa todo, con la cabecera si la lleva.
    pub fn entero(&self) -> u64 {
        self.tam as u64 + if self.marcas & 0x8000_0000 != 0 { 32 } else { 0 }
    }

    pub fn es_cabecera(&self) -> bool {
        self.marcas & 0x2000_0000 != 0
    }
}

#[rustfmt::skip]
const IMAGENES: [&str; 22] = [
    "Cover Art (other)", "Cover Art (icon)", "Cover Art (other icon)", "Cover Art (front)", "Cover Art (back)", "Cover Art (leaflet)",
    "Cover Art (media)", "Cover Art (lead)", "Cover Art (artist)", "Cover Art (conductor)", "Cover Art (band)", "Cover Art (composer)",
    "Cover Art (lyricist)", "Cover Art (studio)", "Cover Art (recording)", "Cover Art (performance)", "Cover Art (movie scene)",
    "Cover Art (colored fish)", "Cover Art (illustration)", "Cover Art (band logo)", "Cover Art (publisher logo)", "Embedded Object",
];

const CAMPOS: [&str; 14] = [
    "Title", "Artist", "Album Artist", "AlbumArtist", "Album", "Genre", "Year", "Track", "Disc", "BPM", "Lyrics", "REPLAYGAIN_TRACK_GAIN",
    "REPLAYGAIN_ALBUM_GAIN", "REPLAYGAIN_TRACK_PEAK",
];
const PICO_ALBUM: &str = "REPLAYGAIN_ALBUM_PEAK";

/// Las que tienen su pie (o cabecera) de 32 bytes en `pos`.
pub fn etiquetas(l: &mut Lector, pos: u64, que: Que) -> Sale<Bloque> {
    let pie = Pie::leer(l.ver(pos, 32)?).ok_or(Fallo::Danado)?;
    let largo = pie.tam.checked_sub(32).ok_or(Fallo::Danado)? as usize;
    let ini = if pie.es_cabecera() { pos + 32 } else { (pos + 32).checked_sub(pie.tam as u64).ok_or(Fallo::Danado)? };
    let mut z = Zona::de_archivo(l, ini, largo);

    // un campo repetido sustituye al anterior
    let mut textos: [Option<Vec<String>>; 15] = Default::default();
    let mut imagenes: Vec<Option<Imagen>> = (0..IMAGENES.len()).map(|_| None).collect();
    let mut orden = Vec::new();
    let mut i = 0;
    for _ in 0..pie.campos {
        if i + 11 > z.largo() {
            break;
        }
        let c = z.ver(i, 8 + 256)?;
        let (n, marcas) = (bajo(&c[..4]) as usize, bajo(&c[4..8]));
        let Some(f) = fin_texto(c, 8, 1) else { break };
        let nombre = utf8(&c[8..f]);
        let valor = i + f + 1;
        if n > z.largo().saturating_sub(valor) {
            break;
        }
        i = valor + n;
        let binario = marcas >> 1 & 3 == 1;
        if binario {
            if let Some(k) = IMAGENES.iter().position(|x| iguales(x, &nombre)).filter(|_| que == Que::Todo) {
                let b = z.ver(valor, n)?;
                // el nombre del archivo, un cero y la imagen
                let img = fin_texto(b, 0, 1).map(|f| Imagen { tipo: if k < 21 { k as u32 } else { u32::MAX }, datos: b[f + 1..].to_vec() });
                if !orden.contains(&k) {
                    orden.push(k);
                }
                imagenes[k] = img;
            }
        } else if let Some(k) = CAMPOS.iter().chain([&PICO_ALBUM]).position(|x| iguales(x, &nombre)) {
            textos[k] = Some(z.ver(valor, n)?.split(|b| *b == 0).map(utf8).collect::<Vec<_>>()).map(|mut v: Vec<String>| {
                // un cero al final no es otro valor
                if v.last().is_some_and(String::is_empty) {
                    v.pop();
                }
                v
            });
        }
    }
    let [titulo, artistas, aa, aa2, album, generos, fecha, pista, disco, pulsos, letra, g, ga, p, pa] = textos;
    let uno = |v: Option<Vec<String>>| v.map(|v| v.join(", "));
    let varios = |v: Option<Vec<String>>| v.unwrap_or_default();
    Ok(Bloque {
        titulo: uno(titulo),
        artistas: varios(artistas),
        artistas_album: aa.filter(|v| !v.is_empty()).or(aa2).unwrap_or_default(),
        album: uno(album),
        generos: varios(generos),
        ano: uno(fecha).map_or(0, |t| entero(&t).unwrap_or_else(|| ano(&t))),
        pista: uno(pista).map_or(0, |t| antes_de_barra(&t)),
        disco: uno(disco).map_or(0, |t| antes_de_barra(&t)),
        bpm: uno(pulsos).map_or(0, |t| bpm(&t)),
        letra: uno(letra),
        volumen: [uno(g).and_then(|t| decibelios(&t)), uno(ga).and_then(|t| decibelios(&t)), uno(p).and_then(|t| decimal(&t)), uno(pa).and_then(|t| decimal(&t))],
        imagenes: orden.into_iter().filter_map(|k| imagenes[k].take()).collect(),
    })
}

/// Un `.ape`.
pub fn leer(l: &mut Lector, que: Que) -> Sale<(Bloque, i64)> {
    let r = super::mpeg::Alrededor::leer(l, que, |_, _| Ok(()))?;
    let c = l.justo(r.ini, 76)?;
    if !c.starts_with(b"MAC ") {
        return Err(Fallo::Danado);
    }
    let (por_bloque, ultimo, total, ritmo) = (bajo(&c[56..60]), bajo(&c[60..64]), bajo(&c[64..68]), bajo(&c[72..76]));
    let ms = if ritmo == 0 || total == 0 { 0 } else { en_ms((total - 1).wrapping_mul(por_bloque).wrapping_add(ultimo) as f64 / ritmo as f64)? };
    Ok((r.junto(false), ms))
}
