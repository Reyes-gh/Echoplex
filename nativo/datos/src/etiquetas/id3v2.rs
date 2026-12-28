//! ID3v2.2, 2.3 y 2.4.

use super::lector::{Lector, Zona, alto};
use super::valores::*;
use super::{Bloque, Fallo, Imagen, Que, Sale};
use crate::texto::iguales;

/// Cabecera de 10 bytes («ID3» delante, «3DI» detrás).
pub struct Cabecera {
    version: u8,
    marcas: u8,
    tam: u32,
}

const RESINCRONIZAR: u8 = 0x80;
const AMPLIADA: u8 = 0x40;
const CON_PIE: u8 = 0x10;

impl Cabecera {
    pub fn leer(b: &[u8], ident: &[u8; 3]) -> Option<Self> {
        let b: &[u8; 10] = b.first_chunk()?;
        let (version, marcas) = (b[3], b[5]);
        let sobran = match version {
            2 => 0x7f,
            3 => 0x0f,
            4 => 0x07,
            _ => 0,
        };
        let vale = b.starts_with(ident) && marcas & sobran == 0 && b[6..].iter().all(|x| *x < 128);
        vale.then(|| Self { version, marcas, tam: siete(&b[6..]) })
    }

    /// Lo que ocupa todo, con la cabecera (y el pie).
    pub fn entero(&self) -> u64 {
        self.tam as u64 + if self.marcas & CON_PIE != 0 { 20 } else { 10 }
    }
}

/// Número con 7 bits por byte.
fn siete(b: &[u8]) -> u32 {
    b.iter().take(4).fold(0, |a, x| a << 7 | (*x & 0x7f) as u32)
}

/// Quita los ceros que se ponen detrás de cada FF.
fn resincronizar(b: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        v.push(b[i]);
        i += if b[i] == 0xff && b.get(i + 1) == Some(&0) { 2 } else { 1 };
    }
    v
}

/// El nombre de 2.4 de un campo de 2.2 o 2.3.
fn moderno(id: &[u8], version: u8) -> Option<[u8; 4]> {
    if version == 2 {
        let n = match id {
            b"TT2" => b"TIT2",
            b"TP1" => b"TPE1",
            b"TP2" => b"TPE2",
            b"TAL" => b"TALB",
            b"TCO" => b"TCON",
            b"TYE" => b"TDRC",
            b"TRK" => b"TRCK",
            b"TPA" => b"TPOS",
            b"TBP" => b"TBPM",
            b"TXX" => b"TXXX",
            b"ULT" => b"USLT",
            b"PIC" => b"APIC",
            // los demás no interesan, pero se siguen saltando
            _ => b"XXXX",
        };
        return id.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()).then_some(*n);
    }
    let id: [u8; 4] = id.try_into().ok()?;
    if !id.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
        return None;
    }
    Some(if version == 3 && &id == b"TYER" { *b"TDRC" } else { id })
}

const COMPRIMIDO: u16 = 8;
const CIFRADO: u16 = 4;
const DESINCRONIZADO: u16 = 2;
const CON_LARGO: u16 = 1;
const EN_GRUPO: u16 = 0x40;

/// Lee las etiquetas que empiezan en `pos`.
pub fn leer(l: &mut Lector, pos: u64, que: Que) -> Sale<Bloque> {
    if pos + 10 > l.largo {
        return Err(Fallo::Danado);
    }
    let cab = Cabecera::leer(l.ver(pos, 10)?, b"ID3").ok_or(Fallo::Danado)?;
    let mut campos = Campos::default();
    if cab.tam == 0 {
        return Ok(campos.bloque());
    }
    if !(2..=4).contains(&cab.version) {
        return Err(Fallo::Danado);
    }
    let entera = cab.version < 4 && cab.marcas & RESINCRONIZAR != 0;
    let mut z = if entera {
        let v = resincronizar(l.ver(pos + 10, cab.tam as usize)?);
        Zona::Memoria(v)
    } else {
        Zona::de_archivo(l, pos + 10, cab.tam as usize)
    };
    let h = if cab.version == 2 { 6 } else { 10 };
    let mut i = 0usize;
    let mut fin = z.largo().saturating_sub(h);
    if cab.marcas & AMPLIADA != 0 {
        let n = siete(z.justo(0, 4)?) as usize + if cab.version == 3 { 4 } else { 0 };
        if n <= z.largo() {
            i = n;
            fin = fin.saturating_sub(n);
        }
    }
    while i < fin {
        let c = z.justo(i, h)?;
        if c[0] == 0 {
            break;
        }
        let ini = i + h;
        let (id, tam, marcas) = match cab.version {
            2 => (moderno(&c[..3], 2), alto(&c[3..6]), 0),
            3 => {
                let (a, b) = (c[8] as u16, c[9] as u16);
                (moderno(&c[..4], 3), alto(&c[4..8]), a << 7 & 0x7000 | b >> 4 & 0xc | b << 1 & 0x40)
            }
            _ => (moderno(&c[..4], 4), siete(&c[4..8]), (c[8] as u16) << 8 | c[9] as u16),
        };
        let Some(id) = id else { break };
        i = ini.saturating_add(tam as usize);
        if tam == 0 || marcas & (COMPRIMIDO | CIFRADO) != 0 {
            continue;
        }
        let interesa = match &id {
            b"APIC" => que == Que::Todo,
            b"TXXX" => campos.volumen.iter().any(Option::is_none),
            _ => matches!(&id, b"TIT2" | b"TPE1" | b"TPE2" | b"TALB" | b"TCON" | b"TDRC" | b"TRCK" | b"TPOS" | b"TBPM" | b"USLT"),
        };
        if !interesa {
            continue;
        }
        let (mut ini, mut tam) = (ini, tam as usize);
        if marcas & CON_LARGO != 0 {
            ini += 4;
            tam = tam.checked_sub(4).ok_or(Fallo::Danado)?;
        }
        // el número de grupo: con él, TagLibSharp daba el archivo entero por dañado
        if marcas & EN_GRUPO != 0 {
            ini += 1;
            tam = tam.saturating_sub(1);
        }
        let b = z.ver(ini, tam)?;
        if marcas & DESINCRONIZADO != 0 && !entera {
            let b = resincronizar(b);
            campos.poner(&id, &b, cab.version);
        } else {
            campos.poner(&id, b, cab.version);
        }
    }
    Ok(campos.bloque())
}

#[derive(Default)]
struct Campos {
    titulo: Option<Vec<String>>,
    artistas: Option<Vec<String>>,
    artistas_album: Option<Vec<String>>,
    album: Option<Vec<String>>,
    generos: Option<Vec<String>>,
    fecha: Option<Vec<String>>,
    pista: Option<Vec<String>>,
    disco: Option<Vec<String>>,
    bpm: Option<Vec<String>>,
    volumen: [Option<String>; 4],
    letra: Option<(u8, String)>,
    imagenes: Vec<Imagen>,
    /// El UTF-16 sin marca sigue el orden de bytes del último que la llevaba.
    alto: bool,
}

const VOLUMEN: [&str; 4] = ["REPLAYGAIN_TRACK_GAIN", "REPLAYGAIN_ALBUM_GAIN", "REPLAYGAIN_TRACK_PEAK", "REPLAYGAIN_ALBUM_PEAK"];

/// Lo que ocupa el cero del final en esa codificación.
fn ancho(cod: u8) -> usize {
    if matches!(cod, 1 | 2 | 4) { 2 } else { 1 }
}

impl Campos {
    fn texto(&mut self, cod: u8, b: &[u8]) -> String {
        match cod {
            1 => {
                match b {
                    [0xff, 0xfe, ..] => self.alto = false,
                    [0xfe, 0xff, ..] => self.alto = true,
                    _ => {}
                }
                utf16(b, self.alto)
            }
            2 => utf16(b, true),
            3 => utf8(b),
            4 => utf16(b, false),
            _ => latin1(b),
        }
    }

    /// Los textos separados por ceros.
    fn textos(&mut self, cod: u8, b: &[u8]) -> Vec<String> {
        let (mut v, mut i) = (Vec::new(), 0);
        while i < b.len() {
            let f = fin_texto(b, i, ancho(cod)).unwrap_or(b.len());
            v.push(self.texto(cod, &b[i..f]));
            i = f + ancho(cod);
        }
        v
    }

    fn poner(&mut self, id: &[u8; 4], b: &[u8], version: u8) {
        let Some((&cod, resto)) = b.split_first() else { return };
        match id {
            b"APIC" => self.imagen(cod, resto, version),
            b"USLT" => {
                let Some((lengua, r)) = resto.split_at_checked(3) else { return };
                let mut t = self.textos(cod, r).into_iter();
                let (desc, letra) = match (t.next(), t.next()) {
                    (Some(d), Some(l)) => (d, l),
                    (Some(l), None) => (String::new(), l),
                    _ => return,
                };
                // la del idioma de Windows sin descripción; si no, la de ese idioma, la que no tenga descripción o la primera
                let puntos = match (lengua == lengua_del_sistema(), desc.is_empty()) {
                    (true, true) => 3,
                    (true, false) => 2,
                    (false, true) => 1,
                    _ => 0,
                };
                if self.letra.as_ref().is_none_or(|(p, _)| puntos > *p) {
                    self.letra = Some((puntos, letra));
                }
            }
            b"TXXX" => {
                let t = sin_vacios_al_final(self.textos(cod, resto));
                let Some((desc, valores)) = t.split_first() else { return };
                if let Some(i) = VOLUMEN.iter().position(|v| iguales(v, desc)) {
                    self.volumen[i].get_or_insert_with(|| valores.join(";"));
                }
            }
            _ => {
                let hueco = match id {
                    b"TIT2" => &self.titulo,
                    b"TPE1" => &self.artistas,
                    b"TPE2" => &self.artistas_album,
                    b"TALB" => &self.album,
                    b"TCON" => &self.generos,
                    b"TDRC" => &self.fecha,
                    b"TRCK" => &self.pista,
                    b"TPOS" => &self.disco,
                    _ => &self.bpm,
                };
                // repetido: vale el primero
                if hueco.is_some() {
                    return;
                }
                let v = sin_vacios_al_final(if version > 3 { self.textos(cod, resto) } else { self.antiguo(id, cod, resto) });
                *match id {
                    b"TIT2" => &mut self.titulo,
                    b"TPE1" => &mut self.artistas,
                    b"TPE2" => &mut self.artistas_album,
                    b"TALB" => &mut self.album,
                    b"TCON" => &mut self.generos,
                    b"TDRC" => &mut self.fecha,
                    b"TRCK" => &mut self.pista,
                    b"TPOS" => &mut self.disco,
                    _ => &mut self.bpm,
                } = Some(v);
            }
        }
    }

    /// Hasta 2.3 hay un solo texto, con los artistas separados por barras y los géneros como «(17)Rock».
    fn antiguo(&mut self, id: &[u8; 4], cod: u8, b: &[u8]) -> Vec<String> {
        if b.is_empty() || b.get(..ancho(cod)).is_some_and(|c| c.iter().all(|x| *x == 0)) {
            return Vec::new();
        }
        let t = hasta_cero(self.texto(cod, b));
        match id {
            b"TPE1" | b"TPE2" => t.split('/').map(str::to_string).collect(),
            b"TCON" => {
                let mut v = Vec::new();
                let mut t = t.as_str();
                while t.len() > 1 && t.starts_with('(') {
                    let Some(f) = t.find(')') else { break };
                    let n = &t[1..f];
                    v.push(n.to_string());
                    t = t[f + 1..].trim_start_matches(['/', ' ']);
                    // «(17)Rock»: el nombre repite el número
                    if let Some(r) = genero(n).and_then(|g| t.strip_prefix(g)) {
                        t = r.trim_start_matches(['/', ' ']);
                    }
                }
                if !t.is_empty() {
                    v.extend(t.split(['/', ';']).map(str::to_string));
                }
                v
            }
            _ => vec![t],
        }
    }

    fn imagen(&mut self, cod: u8, b: &[u8], version: u8) {
        let i = if version > 2 {
            match fin_texto(b, 0, 1) {
                Some(f) => f + 1,
                None => return,
            }
        } else {
            3
        };
        let Some(&tipo) = b.get(i) else { return };
        let mut i = i + 1;
        if let Some(f) = fin_texto(b, i, ancho(cod)) {
            i = f + ancho(cod);
        }
        self.imagenes.push(Imagen { tipo: tipo as u32, datos: b.get(i..).unwrap_or(&[]).to_vec() });
    }

    fn bloque(self) -> Bloque {
        let uno = |v: Option<Vec<String>>| v.map(|v| v.join("; ")).filter(|t| !t.is_empty());
        let [ganancia, ganancia_album, pico, pico_album] = self.volumen;
        Bloque {
            titulo: uno(self.titulo),
            artistas: self.artistas.unwrap_or_default(),
            artistas_album: self.artistas_album.unwrap_or_default(),
            album: uno(self.album),
            generos: con_nombre(self.generos.unwrap_or_default()),
            ano: uno(self.fecha).map_or(0, |t| ano(&t)),
            pista: uno(self.pista).map_or(0, |t| antes_de_barra(&t)),
            disco: uno(self.disco).map_or(0, |t| antes_de_barra(&t)),
            bpm: uno(self.bpm).map_or(0, |t| bpm(&t)),
            letra: self.letra.map(|l| l.1),
            volumen: [ganancia.and_then(|t| decibelios(&t)), ganancia_album.and_then(|t| decibelios(&t)), pico.and_then(|t| decimal(&t)), pico_album.and_then(|t| decimal(&t))],
            imagenes: self.imagenes,
        }
    }
}

fn sin_vacios_al_final(mut v: Vec<String>) -> Vec<String> {
    while v.last().is_some_and(String::is_empty) {
        v.pop();
    }
    v
}

/// Los géneros por su nombre («17» es «Rock») y sin los vacíos.
pub fn con_nombre(v: Vec<String>) -> Vec<String> {
    v.into_iter().filter(|g| !g.is_empty()).map(|g| genero(&g).map_or(g, str::to_string)).collect()
}

/// El idioma de Windows, con tres letras («spa»).
fn lengua_del_sistema() -> &'static [u8] {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SISO639LANGNAME2};
    static LENGUA: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    LENGUA.get_or_init(|| {
        let mut b = [0u16; 16];
        // SAFETY: el búfer lleva su longitud; sin nombre, el idioma del usuario.
        let n = unsafe { GetLocaleInfoEx(None, LOCALE_SISO639LANGNAME2, Some(&mut b)) };
        b.iter().take((n - 1).max(0) as usize).map(|c| *c as u8).collect()
    })
}
