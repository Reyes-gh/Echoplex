//! Letras: de un .lrc junto al archivo o de sus etiquetas.

use crate::en_linea::EnLinea;
use crate::escaneo::Listado;
use crate::rutas::{del_disco, es_de, padre, sin_extension, unir};
use crate::texto::{es_cifra, iguales};

#[derive(Clone, Debug, PartialEq)]
pub struct Linea {
    /// Cuándo se canta, en milisegundos (`None` = letra sin tiempos).
    pub ms: Option<u32>,
    pub texto: String,
}

/// La letra de una canción. `en_la_nube`: su archivo está solo en OneDrive, y mirar dentro lo descargaría.
pub fn cargar(ruta: &str, en_la_nube: bool, linea: &dyn EnLinea) -> Option<Vec<Linea>> {
    let lrc = if linea.es(ruta) {
        linea.letra(ruta).and_then(|l| linea.leer_todo(&l))
    } else {
        buscar_lrc(ruta).and_then(|l| std::fs::read(del_disco(&l)).ok())
    };
    // un .lrc vacío no tapa la letra de dentro
    if let Some(l) = lrc.map(|b| leer(&descifrar(&b))).filter(|l| !l.is_empty()) {
        return Some(l);
    }
    if en_la_nube {
        return None;
    }
    let mut o = crate::etiquetas::abrir(ruta, linea).ok()?;
    crate::etiquetas::letra(&mut *o, ruta).filter(|t| !t.trim().is_empty()).map(|t| leer(&t))
}

fn buscar_lrc(ruta: &str) -> Option<String> {
    let dir = padre(ruta)?;
    let nombre = sin_extension(ruta);
    let suya = unir(dir, &format!("{nombre}.lrc"));
    if del_disco(&suya).is_file() {
        return Some(suya);
    }
    Listado::abrir(&del_disco(dir))?
        .filter(|v| v.atributos & 0x10 == 0)
        .map(|v| v.nombre.to_string_lossy().into_owned())
        .find(|n| es_de(n, &[".lrc"]) && iguales(sin_extension(n), nombre))
        .map(|n| unir(dir, &n))
}

/// Con BOM, el que diga (UTF-8 o UTF-16); sin él, UTF-8 si es válido y si no la codificación de Windows (Latin1).
pub fn descifrar(b: &[u8]) -> String {
    let de_16 = |b: &[u8], par: fn([u8; 2]) -> u16| {
        let mut s = String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|p| par(*p)).collect::<Vec<_>>());
        if b.len() % 2 == 1 {
            s.push('\u{fffd}');
        }
        s
    };
    match b {
        [0xef, 0xbb, 0xbf, r @ ..] => String::from_utf8_lossy(r).into_owned(),
        [0xff, 0xfe, r @ ..] => de_16(r, u16::from_le_bytes),
        [0xfe, 0xff, r @ ..] => de_16(r, u16::from_be_bytes),
        _ => match std::str::from_utf8(b) {
            Ok(s) => s.to_string(),
            Err(_) => b.iter().map(|c| *c as char).collect(),
        },
    }
}

/// Un `[mm:ss.cc]` al principio de `s`: sus milisegundos y lo que ocupa.
fn sello(s: &str) -> Option<(u32, usize)> {
    let mut i = 1;
    s.strip_prefix('[')?;
    let cifras = |i: &mut usize, max: usize| {
        let ini = *i;
        let mut n = 0;
        while let Some(c) = s.get(*i..).and_then(|r| r.chars().next()).filter(|c| n < max && es_cifra(*c)) {
            *i += c.len_utf8();
            n += 1;
        }
        s.get(ini..*i).filter(|x| !x.is_empty())
    };
    let min = cifras(&mut i, 3)?;
    if s.as_bytes().get(i) != Some(&b':') {
        return None;
    }
    i += 1;
    let mut seg = cifras(&mut i, 2)?.to_string();
    if matches!(s.as_bytes().get(i), Some(b'.' | b':')) {
        i += 1;
        seg.push('.');
        seg.push_str(cifras(&mut i, 3)?);
    }
    if s.as_bytes().get(i) != Some(&b']') {
        return None;
    }
    let ms = min.parse::<u32>().ok()? as f64 * 60_000.0 + seg.parse::<f64>().ok()? * 1000.0;
    Some((ms.round() as u32, i + 1))
}

/// `[ar:…]`, `[length:…]`: datos del archivo, no letra.
fn dato(l: &str) -> bool {
    l.strip_prefix('[').and_then(|r| r.strip_suffix(']')).and_then(|r| r.split_once(':')).is_some_and(|(k, _)| !k.is_empty() && k.bytes().all(|c| c.is_ascii_alphabetic()))
}

pub fn leer(texto: &str) -> Vec<Linea> {
    let mut con: Vec<Linea> = Vec::new();
    let mut sin: Vec<Linea> = Vec::new();
    for cruda in texto.split('\n') {
        let limpia;
        let l = if cruda.contains('\r') {
            limpia = cruda.replace('\r', "");
            limpia.trim()
        } else {
            cruda.trim()
        };
        let mut tiempos = Vec::new();
        let mut resto = String::new();
        let mut i = 0;
        while let Some(k) = l.get(i..).and_then(|r| r.find('[')).map(|k| i + k) {
            match l.get(k..).and_then(sello) {
                Some((ms, n)) => {
                    resto.push_str(l.get(i..k).unwrap_or(""));
                    tiempos.push(ms);
                    i = k + n;
                }
                None => {
                    resto.push_str(l.get(i..=k).unwrap_or(""));
                    i = k + 1;
                }
            }
        }
        if tiempos.is_empty() {
            if !dato(l) {
                sin.push(Linea { ms: None, texto: l.to_string() });
            }
            continue;
        }
        resto.push_str(l.get(i..).unwrap_or(""));
        let t = resto.trim();
        con.extend(tiempos.into_iter().map(|ms| Linea { ms: Some(ms), texto: t.to_string() }));
    }
    if !con.is_empty() {
        con.sort_by_key(|l| l.ms);
        return con;
    }
    let vacias = sin.iter().take_while(|l| l.texto.is_empty()).count();
    sin.drain(..vacias);
    sin
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn lrc() {
        let v = leer("[ar:Nadie]\r\n[00:12.50][01:02:5] Hola [x]\r\n[00:05]Antes\n");
        let c: Vec<_> = v.iter().map(|l| (l.ms.unwrap_or(0), l.texto.as_str())).collect();
        assert_eq!(c, [(5000, "Antes"), (12500, "Hola [x]"), (62500, "Hola [x]")]);
        assert_eq!(leer("\n\nuna\n\ndos").len(), 3);
        assert_eq!(descifrar(&[0xff, 0xfe, b'a', 0]), "a");
        assert_eq!(descifrar(&[b'a', 0xe9]), "aé");
    }
}
