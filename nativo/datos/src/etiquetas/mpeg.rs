//! MP3 y AAC sueltos: etiquetas delante y detrás, y la duración sacada de la primera trama.

use super::lector::{Lector, alto, en_ms};
use super::{Bloque, Fallo, Que, Sale, ape, id3v1, id3v2};

/// Los formatos sin contenedor: el audio en medio y etiquetas de varias clases en las puntas.
pub struct Alrededor {
    pub ini: u64,
    pub fin: u64,
    delante: Vec<Bloque>,
    detras: Vec<Bloque>,
    con_id3v2: bool,
}

impl Alrededor {
    /// `mirar` comprueba el principio del audio antes de ir al final del archivo.
    pub fn leer(l: &mut Lector, que: Que, mirar: impl FnOnce(&mut Lector, u64) -> Sale<()>) -> Sale<Self> {
        let mut r = Self { ini: 0, fin: l.largo, delante: Vec::new(), detras: Vec::new(), con_id3v2: false };
        loop {
            let b = l.ver(r.ini, 32)?;
            if let Some(p) = ape::Pie::leer(b) {
                r.delante.push(ape::etiquetas(l, r.ini, que)?);
                r.ini += p.entero();
            } else if let Some(c) = id3v2::Cabecera::leer(b, b"ID3") {
                r.delante.push(id3v2::leer(l, r.ini, que)?);
                r.con_id3v2 = true;
                r.ini += c.entero();
            } else {
                break;
            }
        }
        mirar(l, r.ini)?;
        if r.ini == l.largo {
            return Ok(r);
        }
        while r.fin >= 128 {
            let Ok(b) = l.justo(r.fin - 128, 128)?.try_into() else { break };
            let b: [u8; 128] = b;
            // el más cercano al audio, primero
            if let Some(p) = ape::Pie::leer(&b[96..]) {
                if p.entero() == 0 || p.es_cabecera() || p.entero() > r.fin {
                    break;
                }
                match ape::etiquetas(l, r.fin - 32, que) {
                    Ok(e) => r.detras.insert(0, e),
                    Err(Fallo::Danado) => break,
                    Err(e) => return Err(e),
                }
                r.fin -= p.entero();
            } else if b[118..].starts_with(b"3DI") {
                let Some(ini) = id3v2::Cabecera::leer(&b[118..], b"3DI").and_then(|c| r.fin.checked_sub(c.entero().max(20))) else { break };
                match id3v2::leer(l, ini, que) {
                    Ok(e) => r.detras.insert(0, e),
                    Err(Fallo::Danado) => break,
                    Err(e) => return Err(e),
                }
                r.con_id3v2 = true;
                r.fin = ini;
            } else if let Some(e) = id3v1::leer(&b) {
                r.detras.insert(0, e);
                r.fin -= 128;
            } else {
                break;
            }
        }
        Ok(r)
    }

    /// Todo junto. A los MP3 y AAC sin ID3v2 TagLibSharp les inventaba uno con lo de las demás, y eso traduce los géneros.
    pub fn junto(self, inventa_id3v2: bool) -> Bloque {
        let traduce = inventa_id3v2 && !self.con_id3v2;
        let de_delante = self.delante.iter().any(|b| !b.generos.is_empty());
        let mut b = Bloque::juntar(self.delante.into_iter().chain(self.detras));
        if traduce && !de_delante {
            let n = id3v2::con_nombre(b.generos.clone());
            if !n.is_empty() {
                b.generos = n;
            }
        }
        b
    }
}

/// Cuánto se busca la primera trama.
const HASTA: usize = 16_384;

#[rustfmt::skip]
const KBPS: [[[u32; 15]; 3]; 2] = [
    [
        [0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
        [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
        [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
    ],
    [
        [0, 32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    ],
];

fn vale(b: &[u8]) -> bool {
    b[0] == 0xff && b[1] & 0xe6 > 0xe0 && b[1] & 0x18 != 8 && b[2] >> 4 != 15 && b[2] >> 2 & 3 != 3
}

/// Dura lo que diga la cabecera Xing o VBRI; sin ella, se supone el mismo ritmo en todo el archivo.
fn duracion(l: &mut Lector, pos: u64, largo: u64) -> Sale<i64> {
    let c = alto(l.justo(pos, 4)?);
    let version = match c >> 19 & 3 {
        0 => 2, // 2.5
        2 => 1,
        _ => 0,
    };
    let capa = match c >> 17 & 3 {
        1 => 3,
        2 => 2,
        _ => 1,
    };
    let hz = [[44100, 48000, 32000], [22050, 24000, 16000], [11025, 12000, 8000]][version][(c >> 10 & 3) as usize % 3] as u32;
    let muestras = match capa {
        1 => 384.0,
        3 if version > 0 => 576.0,
        _ => 1152.0,
    };
    let trama = muestras / hz as f64;
    let mono = c >> 6 & 3 == 3;
    let xing = match (version, mono) {
        (0, false) => 36,
        (0, true) | (_, false) => 21,
        _ => 13,
    };
    let ritmo = KBPS[(version > 0) as usize][capa - 1][(c >> 12 & 15) as usize % 15];
    l.tecnica = super::Tecnica { kbps: ritmo, hz, bits: 0, canales: if mono { 1 } else { 2 } };
    let x = l.ver(pos + xing, 16)?;
    if x.len() == 16 && x.starts_with(b"Xing") {
        let tramas = if x[7] & 1 != 0 { alto(&x[8..12]) } else { 0 };
        let bytes = if x[7] & 3 == 3 { alto(&x[12..16]) } else { 0 };
        if tramas > 0 {
            let dura = trama * tramas as f64;
            if bytes > 0 {
                l.tecnica.kbps = (bytes as f64 * 8.0 / dura / 1000.0).round_ties_even() as u32;
            }
            return en_ms(dura);
        }
    } else {
        let v = l.ver(pos + 36, 24)?;
        if v.len() == 24 && v.starts_with(b"VBRI") {
            let (bytes, tramas) = (alto(&v[10..14]), alto(&v[14..18]));
            if tramas > 0 {
                if bytes > 0 {
                    l.tecnica.kbps = (bytes as f64 * 8.0 / (trama * tramas as f64) / 1000.0).round_ties_even() as u32;
                }
                return en_ms((trama * tramas as f64).round_ties_even());
            }
        }
    }
    let kbps = ritmo;
    let relleno = c >> 9 & 1;
    let bytes = match capa {
        1 => 48_000 * kbps / hz + relleno * 4,
        3 if version > 0 => 72_000 * kbps / hz + relleno,
        _ => 144_000 * kbps / hz + relleno,
    } as u64;
    if bytes == 0 || kbps == 0 {
        return Ok(0);
    }
    en_ms((bytes * largo.div_ceil(bytes)) as f64 / (kbps * 125) as f64)
}

pub fn mp3(l: &mut Lector, que: Que) -> Sale<(Bloque, i64)> {
    let mut trama = 0;
    let r = Alrededor::leer(l, que, |l, ini| {
        let b = l.ver(ini, HASTA + 3)?;
        let i = b.windows(4).position(vale).ok_or(Fallo::Danado)?;
        trama = ini + i as u64;
        Ok(())
    })?;
    let ms = duracion(l, trama, r.fin.saturating_sub(r.ini))?;
    Ok((r.junto(true), ms))
}

pub fn aac(l: &mut Lector, que: Que) -> Sale<(Bloque, i64)> {
    const HZ: [u64; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
    let mut bps = 0;
    let r = Alrededor::leer(l, que, |l, ini| {
        let b = l.ver(ini, HASTA + 7)?;
        let c = b.windows(7).take(HASTA).find(|b| b[0] == 0xff && b[1] >= 0xf0).ok_or(Fallo::Danado)?;
        let hz = *HZ.get((c[2] >> 2 & 15) as usize).ok_or(Fallo::Danado)?;
        let bytes = (c[3] as u64 & 3) << 11 | (c[4] as u64) << 3 | c[5] as u64 >> 5;
        if bytes < 7 {
            return Err(Fallo::Danado);
        }
        bps = bytes * 8 * hz / ((c[6] as u64 & 3) + 1) / 1024;
        let canales = (c[2] as u32 & 1) << 2 | c[3] as u32 >> 6;
        l.tecnica = super::Tecnica { kbps: (bps / 1000) as u32, hz: hz as u32, bits: 0, canales };
        Ok(())
    })?;
    let ms = en_ms(r.fin.saturating_sub(r.ini) as f64 * 8.0 / bps as f64)?;
    Ok((r.junto(true), ms))
}
