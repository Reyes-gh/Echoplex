//! FLAC: etiquetas Xiph y, si las lleva, las de las puntas (ID3v2 delante, ID3v1 o APE detrás).

use super::lector::{Lector, Zona, alto, en_ms};
use super::mpeg::Alrededor;
use super::{Bloque, Fallo, Que, Sale, xiph};

pub fn leer(l: &mut Lector, que: Que) -> Sale<(Bloque, i64)> {
    let (mut suyas, mut imagenes) = (Vec::new(), Vec::new());
    let (mut audio, mut muestras, mut ritmo) = (0, 0u64, 0);
    let r = Alrededor::leer(l, que, |l, ini| {
        let mut i = l.buscar(b"fLaC", ini)?.ok_or(Fallo::Danado)? + 4;
        let mut hay_info = false;
        loop {
            let c = l.justo(i, 4)?;
            let (tipo, ultimo, n) = (c[0] & 0x7f, c[0] & 0x80 != 0, alto(&c[1..4]) as usize);
            i += 4;
            match tipo {
                0 if !hay_info => {
                    let b = l.justo(i, 18)?;
                    let (marcas, bajas) = (alto(&b[10..14]), alto(&b[14..18]));
                    ritmo = marcas >> 12;
                    l.tecnica = super::Tecnica { kbps: 0, hz: ritmo, bits: (marcas >> 4 & 31) + 1, canales: (marcas >> 9 & 7) + 1 };
                    muestras = (marcas as u64 & 15) << 32 | bajas as u64;
                    hay_info = true;
                }
                // antes que nada tiene que decir qué audio lleva
                4 | 6 if !hay_info => return Err(Fallo::Danado),
                4 if n > 0 => suyas.push(xiph::leer(Zona::de_archivo(l, i, n), que)?),
                6 if n > 0 && que == Que::Todo => imagenes.extend(xiph::dibujo(&l.copia(i, n)?)),
                _ => {}
            }
            i += n as u64;
            if ultimo {
                break;
            }
        }
        if !hay_info {
            return Err(Fallo::Danado);
        }
        audio = i;
        Ok(())
    })?;
    let ms = if ritmo == 0 || r.fin <= audio { 0 } else { en_ms(muestras as f64 / ritmo as f64)? };
    l.tecnica.kbps = super::kbps(r.fin.saturating_sub(audio), ms);
    let mut b = Bloque { imagenes, ..Default::default() };
    suyas.into_iter().for_each(|x| b.completar(x));
    b.completar(r.junto(false));
    Ok((b, ms))
}
