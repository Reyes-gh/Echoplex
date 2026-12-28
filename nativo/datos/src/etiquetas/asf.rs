//! WMA (ASF): objetos con un GUID y su tamaño.

use super::lector::{Lector, bajo, bajo64};
use super::valores::*;
use super::{Bloque, Fallo, Imagen, Que, Sale};

/// Un GUID tal como va en el archivo.
const fn guid(a: u32, b: u16, c: u16, d: [u8; 8]) -> [u8; 16] {
    let (a, b, c) = (a.to_le_bytes(), b.to_le_bytes(), c.to_le_bytes());
    [a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]]
}

const MS: [u8; 8] = [0xa6, 0xd9, 0x00, 0xaa, 0x00, 0x62, 0xce, 0x6c];
const CC: [u8; 8] = [0x8e, 0xe4, 0x00, 0xc0, 0x0c, 0x20, 0x53, 0x65];
const CABECERA: [u8; 16] = guid(0x75b22630, 0x668e, 0x11cf, MS);
const DESCRIPCION: [u8; 16] = guid(0x75b22633, 0x668e, 0x11cf, MS);
const AMPLIADA: [u8; 16] = guid(0xd2d0a440, 0xe307, 0x11d2, [0x97, 0xf0, 0x00, 0xa0, 0xc9, 0x5e, 0xa8, 0x50]);
const ARCHIVO: [u8; 16] = guid(0x8cabdca1, 0xa947, 0x11cf, CC);
const PISTA: [u8; 16] = guid(0xb7dc0791, 0xa9b7, 0x11cf, [0x8e, 0xe6, 0x00, 0xc0, 0x0c, 0x20, 0x53, 0x65]);
const SONIDO: [u8; 16] = guid(0xf8699e40, 0x5b4d, 0x11cf, [0xa8, 0xfd, 0x00, 0x80, 0x5f, 0x5c, 0x44, 0x2b]);
const EXTENSION: [u8; 16] = guid(0x5fbf03b5, 0xa92e, 0x11cf, [0x8e, 0xe3, 0x00, 0xc0, 0x0c, 0x20, 0x53, 0x65]);
const BIBLIOTECA: [u8; 16] = guid(0x44231c94, 0x9498, 0x49d1, [0xa1, 0x41, 0x1d, 0x13, 0x4e, 0x45, 0x70, 0x54]);

/// Objeto en `pos`: su GUID y su tamaño, con los 24 bytes de cabecera.
fn objeto(l: &mut Lector, pos: u64) -> Sale<([u8; 16], u64)> {
    let c = l.justo(pos, 24)?;
    let tam = bajo64(&c[16..24]);
    if tam < 24 || tam > i64::MAX as u64 {
        return Err(Fallo::Danado);
    }
    Ok((c[..16].try_into().map_err(|_| Fallo::Danado)?, tam))
}

enum Valor {
    Numero(u64),
    Texto(String),
    /// Dónde están (una carátula no se lee si no se pide).
    Bytes(u64, usize),
}

struct Campo {
    nombre: String,
    valor: Valor,
}

#[derive(Default)]
struct Visto {
    titulo: Option<String>,
    autor: Option<String>,
    campos: Vec<Campo>,
    aparte: Vec<Campo>,
    /// Décimas de microsegundo.
    dura: i64,
    con_extension: bool,
}

/// Un valor en `pos`. Devuelve también lo que ocupa.
fn valor(l: &mut Lector, pos: u64, tipo: u32, n: usize) -> Sale<(Valor, u64)> {
    Ok(match tipo {
        0 => (Valor::Texto(hasta_cero(utf16(l.ver(pos, n)?, false))), n as u64),
        1 => (Valor::Bytes(pos, n), n as u64),
        2 | 3 => (Valor::Numero(bajo(l.ver(pos, 4)?) as u64), 4),
        4 => (Valor::Numero(bajo64(l.ver(pos, 8)?)), 8),
        5 => (Valor::Numero(bajo(l.ver(pos, 2)?) as u64), 2),
        6 => (Valor::Bytes(pos, 0), 16),
        _ => return Err(Fallo::Danado),
    })
}

fn mirar(l: &mut Lector, pos: u64, id: &[u8; 16], tam: u64, v: &mut Visto) -> Sale<()> {
    let ini = pos + 24;
    match *id {
        DESCRIPCION => {
            let c = l.justo(ini, 10)?;
            let (t, a) = (bajo(&c[..2]) as usize, bajo(&c[2..4]) as usize);
            v.titulo = Some(hasta_cero(utf16(l.ver(ini + 10, t)?, false)));
            v.autor = Some(hasta_cero(utf16(l.ver(ini + 10 + t as u64, a)?, false)));
        }
        AMPLIADA => {
            v.campos.clear();
            let cuantos = bajo(l.justo(ini, 2)?);
            let mut p = ini + 2;
            for _ in 0..cuantos {
                let n = bajo(l.justo(p, 2)?) as usize;
                let nombre = hasta_cero(utf16(l.ver(p + 2, n)?, false));
                p += 2 + n as u64;
                let c = l.justo(p, 4)?;
                let (tipo, n) = (bajo(&c[..2]), bajo(&c[2..4]) as usize);
                // aquí no hay GUID
                let (valor, ocupa) = valor(l, p + 4, if tipo == 6 { 99 } else { tipo }, n)?;
                p += 4 + ocupa;
                v.campos.push(Campo { nombre, valor });
            }
        }
        BIBLIOTECA => {
            v.aparte.clear();
            let cuantos = bajo(l.justo(ini, 2)?);
            let mut p = ini + 2;
            for _ in 0..cuantos {
                let c = l.justo(p, 12)?;
                let general = c[..4] == [0; 4];
                let (n, tipo, largo) = (bajo(&c[4..6]) as usize, bajo(&c[6..8]), bajo(&c[8..12]) as usize);
                let nombre = hasta_cero(utf16(l.ver(p + 12, n)?, false));
                p += 12 + n as u64;
                let (valor, ocupa) = valor(l, p, tipo, largo)?;
                p += ocupa;
                if general {
                    v.aparte.push(Campo { nombre, valor });
                }
            }
        }
        ARCHIVO => {
            if tam < 104 {
                return Err(Fallo::Danado);
            }
            let c = l.justo(ini, 64)?;
            let (dura, antes) = (bajo64(&c[40..48]) as i64, bajo64(&c[56..64]) as i64);
            v.dura = dura.wrapping_sub(antes.wrapping_mul(10_000));
        }
        // la pista de sonido: su WAVEFORMATEX va detrás
        PISTA if l.tecnica.hz == 0 => {
            let c = l.ver(ini, 70)?;
            if c.len() == 70 && c[..16] == SONIDO {
                let t = super::Tecnica { kbps: (bajo(&c[62..66]) as f64 * 8.0 / 1000.0).round_ties_even() as u32, hz: bajo(&c[58..62]), bits: bajo(&c[68..70]), canales: bajo(&c[56..58]) };
                l.tecnica = t;
            }
        }
        EXTENSION => {
            v.con_extension = true;
            let mut quedan = bajo(l.justo(ini + 18, 4)?);
            let mut p = pos + 46;
            while quedan != 0 {
                let (id, tam) = objeto(l, p)?;
                if id != EXTENSION {
                    mirar(l, p, &id, tam, v)?;
                }
                p = p.checked_add(tam).ok_or(Fallo::Danado)?;
                quedan = quedan.wrapping_sub(tam as u32);
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn leer(l: &mut Lector, que: Que) -> Sale<(Bloque, i64)> {
    let (id, tam) = objeto(l, 0)?;
    if id != CABECERA || tam < 26 {
        return Err(Fallo::Danado);
    }
    let cuantos = bajo(l.justo(24, 6)?);
    let mut v = Visto::default();
    let mut pos = 30u64;
    for _ in 0..cuantos {
        let (id, tam) = objeto(l, pos)?;
        mirar(l, pos, &id, tam, &mut v)?;
        pos = pos.checked_add(tam).ok_or(Fallo::Danado)?;
    }
    // sin ella no es un WMA de verdad (y TagLibSharp lo daba por dañado)
    if !v.con_extension {
        return Err(Fallo::Danado);
    }
    let campos = |nombre: &'static str| v.campos.iter().filter(move |c| c.nombre == nombre);
    let texto = |nombres: &[&'static str]| {
        nombres.iter().flat_map(|n| campos(n)).find_map(|c| if let Valor::Texto(t) = &c.valor { Some(t.clone()) } else { None })
    };
    let numero = |nombre| {
        campos(nombre)
            .map(|c| match &c.valor {
                Valor::Numero(n) => *n as u32,
                Valor::Texto(t) => entero(t).unwrap_or(0),
                Valor::Bytes(..) => 0,
            })
            .find(|n| *n > 0)
            .unwrap_or(0)
    };
    let partes = |t: Option<String>| match t {
        Some(t) if !t.trim().is_empty() => t.split(';').map(|t| t.trim().to_string()).collect(),
        _ => Vec::new(),
    };
    let mut b = Bloque {
        titulo: v.titulo.clone(),
        artistas: partes(v.autor.clone()),
        artistas_album: partes(texto(&["WM/AlbumArtist", "AlbumArtist"])),
        album: texto(&["WM/AlbumTitle", "Album"]),
        generos: partes(texto(&["WM/Genre", "WM/GenreID", "Genre"])),
        ano: texto(&["WM/Year"]).map_or(0, |t| ano(&t)),
        pista: numero("WM/TrackNumber"),
        disco: texto(&["WM/PartOfSet"]).map_or(0, |t| antes_de_barra(&t)),
        bpm: numero("WM/BeatsPerMinute"),
        letra: texto(&["WM/Lyrics"]),
        volumen: [
            texto(&["ReplayGain/Track"]).and_then(|t| decibelios(&t)),
            texto(&["ReplayGain/Album"]).and_then(|t| decibelios(&t)),
            texto(&["ReplayGain/Track Peak"]).and_then(|t| decimal(&t)),
            texto(&["ReplayGain/Album Peak"]).and_then(|t| decimal(&t)),
        ],
        imagenes: Vec::new(),
    };
    for g in &mut b.generos {
        // «(17)» es Rock; un número suelto no se toca
        let n = g.strip_prefix('(').and_then(|r| r.split_once(')')).and_then(|(n, _)| entero(n)).and_then(|n| u8::try_from(n).ok());
        if let Some(n) = n {
            *g = genero_n(n).unwrap_or("").to_string();
        }
    }
    if que == Que::Todo {
        let sitios: Vec<(u64, usize)> = campos("WM/Picture")
            .chain(v.aparte.iter().filter(|c| c.nombre == "WM/Picture"))
            .filter_map(|c| if let Valor::Bytes(p, n) = c.valor { Some((p, n)) } else { None })
            .collect();
        for (p, n) in sitios {
            let d = l.ver(p, n)?;
            if d.len() < 9 {
                continue;
            }
            let largo = bajo(&d[1..5]) as usize;
            let Some(i) = fin_texto(d, 5, 2).and_then(|f| fin_texto(d, f + 2, 2)) else { continue };
            if let Some(datos) = d.get(i + 2..).and_then(|r| r.get(..largo)) {
                b.imagenes.push(Imagen { tipo: d[0] as u32, datos: datos.to_vec() });
            }
        }
    }
    Ok((b, v.dura / 10_000))
}
