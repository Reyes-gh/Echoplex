//! M4A: cajas dentro de cajas; las etiquetas de iTunes van en moov/udta/meta/ilst.

use super::lector::{Lector, alto, alto64, en_ms};
use super::valores::*;
use super::{Bloque, Fallo, Imagen, Que, Sale};
use crate::texto::iguales;

#[derive(Clone, Copy)]
struct Caja {
    tipo: [u8; 4],
    ini: u64,
    /// Donde empieza su contenido.
    datos: u64,
    fin: u64,
}

fn caja(l: &mut Lector, pos: u64) -> Sale<Caja> {
    let quedan = l.largo.saturating_sub(pos);
    let c = l.ver(pos, 16)?;
    if c.len() < 8 {
        return Err(Fallo::Danado);
    }
    let tipo = [c[4], c[5], c[6], c[7]];
    let (mut tam, mut cab) = (alto(&c[..4]) as u64, 8);
    if tam == 1 {
        tam = alto64(c.get(8..16).ok_or(Fallo::Danado)?);
        cab = 16;
    }
    if &tipo == b"uuid" {
        cab += 16;
    }
    if tam > quedan {
        return Err(Fallo::Danado);
    }
    Ok(Caja { tipo, ini: pos, datos: pos + cab, fin: pos + tam })
}

/// Las cajas de dentro, una detrás de otra. Una de tamaño cero es la última.
fn cada(l: &mut Lector, mut pos: u64, fin: u64, mut hacer: impl FnMut(&mut Lector, Caja) -> Sale<()>) -> Sale<()> {
    while pos < fin {
        let c = caja(l, pos)?;
        hacer(l, c)?;
        if c.fin == c.ini {
            break;
        }
        pos = c.fin;
    }
    Ok(())
}

fn hija(l: &mut Lector, ini: u64, fin: u64, tipo: &[u8; 4]) -> Sale<Option<Caja>> {
    let mut es = None;
    cada(l, ini, fin, |_, c| {
        if c.tipo == *tipo {
            es.get_or_insert(c);
        }
        Ok(())
    })?;
    Ok(es)
}

#[derive(Default)]
struct Visto {
    duracion: Option<f64>,
    /// Cada udta: lo hondo que está y su ilst.
    udta: Vec<(usize, Option<Caja>)>,
}

fn recorrer(l: &mut Lector, pos: u64, fin: u64, hondo: usize, v: &mut Visto) -> Sale<()> {
    if hondo > 32 {
        return Err(Fallo::Danado);
    }
    cada(l, pos, fin, |l, c| {
        match &c.tipo {
            b"moov" | b"mdia" | b"minf" | b"stbl" | b"trak" => recorrer(l, c.datos, c.fin, hondo + 1, v)?,
            b"mvhd" if v.duracion.is_none() => {
                let b = l.ver(c.datos, 32.min(c.fin.saturating_sub(c.datos)) as usize)?;
                let (escala, dura) = if b.first() == Some(&1) {
                    (alto(b.get(20..24).unwrap_or(&[])), alto64(b.get(24..32).unwrap_or(&[])))
                } else {
                    (alto(b.get(12..16).unwrap_or(&[])), alto(b.get(16..20).unwrap_or(&[])) as u64)
                };
                v.duracion = Some(dura as f64 / escala as f64);
            }
            // la primera pista de sonido: canales, bits y frecuencia; dentro, en `esds`, los bits por segundo de media
            b"stsd" if l.tecnica.hz == 0 => {
                let b = l.ver(c.datos, 512.min(c.fin.saturating_sub(c.datos)) as usize)?;
                if b.len() >= 44 && matches!(&b[12..16], b"mp4a" | b"alac") {
                    let dos = |i: usize| (b[i] as u32) << 8 | b[i + 1] as u32;
                    let mut t = super::Tecnica { kbps: 0, hz: dos(40), bits: dos(34), canales: dos(32) };
                    if let Some(i) = b.windows(4).position(|x| x == b"esds") {
                        // tras versión y marcas, descriptores: tipo, largo de 1 a 4 bytes, datos
                        let mut p = i + 8;
                        let mut cabeza = |tipo: u8| {
                            let ok = b.get(p) == Some(&tipo);
                            p += 1;
                            while b.get(p).is_some_and(|x| x & 0x80 != 0) {
                                p += 1;
                            }
                            p += 1;
                            if tipo == 3 { p += 3 }
                            ok.then_some(p)
                        };
                        if let (Some(_), Some(d)) = (cabeza(3), cabeza(4)) {
                            t.kbps = b.get(d + 9..d + 13).map_or(0, alto) / 1000;
                        }
                    }
                    l.tecnica = t;
                }
            }
            b"udta" => {
                let ilst = match hija(l, c.datos, c.fin, b"meta")? {
                    Some(m) => hija(l, m.datos + 4, m.fin, b"ilst")?,
                    None => None,
                };
                v.udta.push((hondo, ilst));
            }
            _ => {}
        }
        Ok(())
    })
}

pub fn leer(l: &mut Lector, que: Que) -> Sale<(Bloque, i64)> {
    let c = caja(l, 0)?;
    if &c.tipo != b"ftyp" {
        return Err(Fallo::Danado);
    }
    let mut v = Visto::default();
    let largo = l.largo;
    // cortado o con una caja rota: vale lo que se haya entendido hasta ahí
    match recorrer(l, c.fin, largo, 0, &mut v) {
        Err(Fallo::Io(e)) => return Err(Fallo::Io(e)),
        _ => {}
    }
    let ms = en_ms(v.duracion.ok_or(Fallo::Danado)?)?;
    // de varios udta, el de más arriba que tenga etiquetas
    let ilst = v.udta.iter().filter(|u| u.1.is_some()).min_by_key(|u| u.0).and_then(|u| u.1);
    let b = match ilst {
        Some(c) => match etiquetas(l, c, que) {
            Err(Fallo::Danado) => Bloque::default(),
            b => b?,
        },
        None => Bloque::default(),
    };
    Ok((b, ms))
}

fn etiquetas(l: &mut Lector, ilst: Caja, que: Que) -> Sale<Bloque> {
    let mut b = Bloque::default();
    let mut por_numero = None;
    let mut letra = None;
    cada(l, ilst.datos, ilst.fin, |l, c| {
        if &c.tipo == b"----" {
            return propia(l, c, &mut b);
        }
        let interesa = matches!(&c.tipo, b"\xa9nam" | b"\xa9ART" | b"aART" | b"\xa9alb" | b"\xa9gen" | b"gnre" | b"\xa9day" | b"trkn" | b"disk" | b"\xa9lyr" | b"tmpo");
        if !interesa && !(&c.tipo == b"covr" && que == Que::Todo) {
            return Ok(());
        }
        cada(l, c.datos, c.fin, |l, d| {
            if &d.tipo != b"data" {
                return Ok(());
            }
            let marcas = alto(l.justo(d.datos, 4)?) & 0xff_ffff;
            let n = d.fin.saturating_sub(d.datos + 8) as usize;
            if &c.tipo == b"covr" {
                b.imagenes.push(Imagen { tipo: 3, datos: l.copia(d.datos + 8, n)? });
                return Ok(());
            }
            let v = l.ver(d.datos + 8, n)?;
            let texto = || (marcas & 1 != 0).then(|| utf8(v));
            let textos = || texto().map(|t| t.split(';').map(|t| t.trim().to_string()).collect::<Vec<_>>()).unwrap_or_default();
            let par = |x: &mut u32| {
                if *x == 0 && marcas == 0 && v.len() >= 4 {
                    *x = (v[2] as u32) << 8 | v[3] as u32;
                }
            };
            match &c.tipo {
                b"\xa9nam" if b.titulo.is_none() => b.titulo = textos().into_iter().next(),
                b"\xa9alb" if b.album.is_none() => b.album = textos().into_iter().next(),
                b"\xa9ART" => b.artistas.extend(textos()),
                b"aART" => b.artistas_album.extend(textos()),
                b"\xa9gen" => b.generos.extend(textos()),
                b"gnre" if marcas == 0 && por_numero.is_none() => {
                    let n = alto(v.get(..2).unwrap_or(v));
                    if n > 0 {
                        por_numero = Some(genero_n((n - 1) as u8));
                    }
                }
                b"\xa9day" if b.ano == 0 => {
                    b.ano = texto().map_or(0, |t| entero(&t).or_else(|| entero(&t.chars().take(4).collect::<String>())).unwrap_or(0));
                }
                b"trkn" => par(&mut b.pista),
                b"disk" => par(&mut b.disco),
                b"\xa9lyr" => {
                    letra.get_or_insert_with(texto);
                }
                b"tmpo" if marcas == 21 && b.bpm == 0 => b.bpm = alto(v),
                _ => {}
            }
            Ok(())
        })
    })?;
    if b.generos.is_empty() {
        b.generos.extend(por_numero.flatten().map(str::to_string));
    }
    b.letra = letra.flatten();
    Ok(b)
}

/// Las de otros programas («----»): aquí van las de ReplayGain.
fn propia(l: &mut Lector, c: Caja, b: &mut Bloque) -> Sale<()> {
    let mut texto = |tipo| -> Sale<Option<String>> {
        let Some(d) = hija(l, c.datos, c.fin, tipo)? else { return Ok(None) };
        let n = d.fin.saturating_sub(d.datos + 4).min(256) as usize;
        Ok(Some(latin1(l.ver(d.datos + 4, n)?).trim_start_matches('\0').to_string()))
    };
    if texto(b"mean")?.as_deref() != Some("com.apple.iTunes") {
        return Ok(());
    }
    const NOMBRES: [&str; 4] = ["REPLAYGAIN_TRACK_GAIN", "REPLAYGAIN_ALBUM_GAIN", "REPLAYGAIN_TRACK_PEAK", "REPLAYGAIN_ALBUM_PEAK"];
    let Some(nombre) = texto(b"name")? else { return Ok(()) };
    let Some(i) = NOMBRES.iter().position(|n| iguales(n, &nombre)) else { return Ok(()) };
    let Some(d) = hija(l, c.datos, c.fin, b"data")? else { return Ok(()) };
    if b.volumen[i].is_none() && l.justo(d.datos, 4)?[3] & 1 != 0 {
        let t = utf8(l.ver(d.datos + 8, d.fin.saturating_sub(d.datos + 8) as usize)?);
        b.volumen[i] = if i < 2 { decibelios(&t) } else { decimal(&t) };
    }
    Ok(())
}
