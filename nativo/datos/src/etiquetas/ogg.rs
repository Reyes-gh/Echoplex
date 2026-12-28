//! Ogg con Vorbis u Opus.

use super::lector::{Lector, Zona, bajo, bajo64, en_ms};
use super::{Bloque, Fallo, Que, Sale, xiph};

struct Pagina {
    marcas: u8,
    posicion: i64,
    serie: u32,
    /// Lo que ocupa cada paquete (o trozo de paquete).
    paquetes: Vec<usize>,
    /// El último paquete sigue en la página siguiente.
    sigue: bool,
    datos: u64,
    fin: u64,
}

fn pagina(l: &mut Lector, pos: u64) -> Sale<Pagina> {
    let c: [u8; 27] = l.justo(pos, 27)?.try_into().map_err(|_| Fallo::Danado)?;
    if !c.starts_with(b"OggS") || c[26] == 0 {
        return Err(Fallo::Danado);
    }
    let n = c[26] as usize;
    let t = l.justo(pos + 27, n)?;
    let (mut paquetes, mut van, mut todo) = (Vec::new(), 0, 0);
    for &x in t {
        van += x as usize;
        todo += x as u64;
        if x < 255 {
            paquetes.push(std::mem::take(&mut van));
        }
    }
    if van > 0 {
        paquetes.push(van);
    }
    let datos = pos + 27 + n as u64;
    Ok(Pagina { marcas: c[5], posicion: bajo64(&c[6..14]) as i64, serie: bajo(&c[14..18]), sigue: t.last() == Some(&255), paquetes, datos, fin: datos + todo })
}

enum Codec {
    Vorbis { ritmo: u32 },
    Opus { salto: u32 },
}

struct Pista {
    serie: u32,
    codec: Codec,
    primera: i64,
    a_medias: Option<Vec<u8>>,
    vistos: usize,
    comentarios: Option<Vec<u8>>,
    lista: bool,
}

impl Pista {
    fn paquete(&mut self, p: &[u8]) -> Sale<()> {
        let primero = self.vistos == 0;
        self.vistos += 1;
        let resto = match self.codec {
            Codec::Vorbis { .. } => p.strip_prefix(b"\x03vorbis"),
            Codec::Opus { .. } => p.strip_prefix(b"OpusTags"),
        };
        if let Some(r) = resto {
            self.comentarios = Some(r.to_vec());
            self.lista = true;
        } else if !primero {
            // ni cabecera ni comentarios: ya es audio
            self.lista = true;
        }
        Ok(())
    }
}

pub fn leer(l: &mut Lector, que: Que) -> Sale<(Bloque, i64)> {
    let mut tecnica = super::Tecnica::default();
    let mut pistas: Vec<Pista> = Vec::new();
    let mut pos = 0;
    loop {
        let p = pagina(l, pos)?;
        if p.marcas & 2 != 0 {
            let b = l.ver(p.datos, p.paquetes.first().copied().unwrap_or(0))?;
            let codec = if b.starts_with(b"\x01vorbis") && b.len() >= 28 {
                tecnica = super::Tecnica { kbps: (bajo(&b[20..24]) as i32).max(0) as u32 / 1000, hz: bajo(&b[12..16]), bits: 0, canales: b[11] as u32 };
                Codec::Vorbis { ritmo: bajo(&b[12..16]) }
            } else if b.starts_with(b"OpusHead") && b.len() >= 19 {
                tecnica = super::Tecnica { kbps: 0, hz: bajo(&b[12..16]), bits: 0, canales: b[9] as u32 };
                Codec::Opus { salto: bajo(&b[10..12]) }
            } else {
                return Err(Fallo::Danado);
            };
            pistas.push(Pista { serie: p.serie, codec, primera: p.posicion, a_medias: None, vistos: 0, comentarios: None, lista: false });
        }
        let q = pistas.iter_mut().find(|q| q.serie == p.serie).ok_or(Fallo::Danado)?;
        if !q.lista {
            let mut i = p.datos;
            let ultimo = p.paquetes.len().wrapping_sub(1);
            for (k, n) in p.paquetes.iter().enumerate() {
                let b = l.ver(i, *n)?;
                i += *n as u64;
                let antes = q.a_medias.take().filter(|_| k == 0 && p.marcas & 1 != 0);
                let entero = match antes {
                    Some(mut a) => {
                        a.extend_from_slice(b);
                        a
                    }
                    None => b.to_vec(),
                };
                if k == ultimo && p.sigue {
                    q.a_medias = Some(entero);
                } else {
                    q.paquete(&entero)?;
                    if q.lista {
                        break;
                    }
                }
            }
        }
        pos = p.fin;
        if pistas.iter().all(|p| p.lista) {
            break;
        }
    }
    l.tecnica = tecnica;
    let ultima = l.buscar_final(b"OggS")?.ok_or(Fallo::Danado)?;
    let ultima = pagina(l, ultima)?;
    let q = pistas.iter().find(|q| q.serie == ultima.serie).ok_or(Fallo::Danado)?;
    let muestras = ultima.posicion.wrapping_sub(q.primera);
    let ms = match q.codec {
        Codec::Vorbis { ritmo: 0 } => 0,
        Codec::Vorbis { ritmo } => en_ms(muestras as f64 / ritmo as f64)?,
        Codec::Opus { salto } => en_ms(muestras.wrapping_sub(2 * salto as i64) as f64 / 48_000.0)?,
    };
    let mut b = Bloque::default();
    for c in pistas.into_iter().filter_map(|p| p.comentarios) {
        let mut x = xiph::leer(Zona::Memoria(c), que)?;
        // aquí un título vacío deja pasar al de la pista siguiente
        for t in [&mut x.titulo, &mut x.album, &mut x.letra] {
            if t.as_deref() == Some("") {
                *t = None;
            }
        }
        b.completar(x);
    }
    Ok((b, ms))
}
