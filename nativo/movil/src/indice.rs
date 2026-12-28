//! La biblioteca vista por Subsonic: identificadores fijos (sacados de la ruta) para canciones, álbumes, artistas y
//! carpetas. Solo guarda números: los textos se piden a la biblioteca.

use crate::datos::{Biblioteca, Ficha};
use crate::win::{self, ancha, clave, dentro, igual, padre};
use std::collections::HashMap;
use std::time::Instant;

pub const NADA: u32 = u32::MAX;

pub struct Album {
    pub id: u64,
    pub nombre: Box<str>,
    pub artista: Box<str>,
    pub carpeta: Box<str>,
    pub ano: u32,
    pub canciones: Vec<u32>,
}

pub struct Artista {
    pub id: u64,
    pub nombre: Box<str>,
    pub albumes: Vec<u32>,
}

pub struct Indice {
    pub version: u64,
    pub hecho: Instant,
    /// En UTC.
    pub hecho_utc: i64,
    /// Por canción.
    ids: Vec<u64>,
    por_id: Vec<(u64, u32)>,
    pub albumes: Vec<Album>,
    album_de: Vec<u32>,
    album_por_id: HashMap<u64, u32>,
    pub artistas: Vec<Artista>,
    artista_de: Vec<u32>,
    artista_por_id: HashMap<u64, u32>,
    pub raices: Vec<Box<str>>,
    /// Las carpetas ya nombradas.
    carpetas: HashMap<u64, Box<str>>,
}

fn huella(clave: &str) -> u64 {
    let h = win::sha1(win::minusculas(clave).as_bytes());
    u64::from_be_bytes(h[..8].try_into().unwrap_or_default())
}

pub fn texto_id(tipo: &str, id: u64) -> String {
    format!("{tipo}-{id:016x}")
}

fn de_texto(tipo: &str, id: &str) -> Option<u64> {
    let h = id.strip_prefix(tipo)?.strip_prefix('-')?;
    (h.len() == 16 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).then(|| u64::from_str_radix(h, 16).ok())?
}

/// El más repetido; si empatan, el que salió antes.
pub fn mas_repetido<T: PartialEq + Copy>(v: impl Iterator<Item = T>) -> Option<T> {
    let mut cuenta: Vec<(T, usize)> = Vec::new();
    for x in v {
        match cuenta.iter_mut().find(|c| c.0 == x) {
            Some(c) => c.1 += 1,
            None => cuenta.push((x, 1)),
        }
    }
    cuenta.iter().rev().max_by_key(|c| c.1).map(|c| c.0)
}

fn montar(b: &dyn Biblioteca, clave_album: &str, mut ids: Vec<u32>) -> Album {
    let primera = b.cancion(ids[0]);
    let por_nombre = primera.por_nombre;
    // por disco, carpeta, pista y nombre (o solo carpeta y nombre si usa nombres de archivo)
    let mut claves: Vec<_> = ids
        .iter()
        .map(|&i| {
            let f = b.cancion(i);
            let orden = |n: u32| if por_nombre { 0 } else if n == 0 { u32::MAX } else { n };
            let ruta = b.ruta(i);
            (orden(f.disco), ancha(padre(&ruta).unwrap_or("")), orden(f.pista), ancha(win::nombre(&ruta)), i)
        })
        .collect();
    claves.sort_by(|x, y| {
        x.0.cmp(&y.0)
            .then_with(|| win::natural_anchas(&x.1, &y.1))
            .then(x.2.cmp(&y.2))
            .then_with(|| win::natural_anchas(&x.3, &y.3))
    });
    ids.clear();
    ids.extend(claves.iter().map(|c| c.4));
    let fichas: Vec<Ficha> = ids.iter().map(|&i| b.cancion(i)).collect();
    let artista = if fichas.iter().any(|f| f.recopilatorio) {
        "Varios artistas"
    } else {
        mas_repetido(fichas.iter().map(|f| f.de_artista)).unwrap_or("")
    };
    Album {
        id: huella(clave_album),
        nombre: fichas[0].album.into(),
        artista: artista.into(),
        carpeta: b.carpeta_album(ids[0]).as_ref().into(),
        ano: mas_repetido(fichas.iter().map(|f| f.ano).filter(|a| *a > 0)).unwrap_or(0),
        canciones: ids,
    }
}

impl Indice {
    pub fn new(b: &dyn Biblioteca) -> Self {
        let n = b.canciones();
        let mut ids = Vec::with_capacity(n as usize);
        let mut grupos: Vec<(String, Vec<u32>)> = Vec::new();
        let mut de_clave: HashMap<String, usize> = HashMap::new();
        for i in 0..n {
            let f = b.cancion(i);
            ids.push(huella(&b.ruta(i)));
            let k = format!("{}|{}", b.carpeta_album(i), win::minusculas(f.album));
            let g = *de_clave.entry(clave(&k)).or_insert_with(|| {
                grupos.push((k, Vec::new()));
                grupos.len() - 1
            });
            grupos[g].1.push(i);
        }
        let mut por_id: Vec<(u64, u32)> = ids.iter().copied().zip(0..).collect();
        por_id.sort_unstable();
        let mut albumes: Vec<Album> = grupos.into_iter().map(|(k, c)| montar(b, &k, c)).collect();
        win::por_natural(&mut albumes, |a| ancha(&a.nombre));
        let mut album_de = vec![0; n as usize];
        for (i, a) in albumes.iter().enumerate() {
            for &c in &a.canciones {
                album_de[c as usize] = i as u32;
            }
        }

        let mut artistas: Vec<Artista> = Vec::new();
        let mut de_nombre: HashMap<String, usize> = HashMap::new();
        for (i, a) in albumes.iter().enumerate().filter(|(_, a)| !a.artista.is_empty()) {
            let k = clave(&a.artista);
            let g = *de_nombre.entry(k).or_insert_with(|| {
                artistas.push(Artista { id: huella(&a.artista), nombre: a.artista.clone(), albumes: Vec::new() });
                artistas.len() - 1
            });
            artistas[g].albumes.push(i as u32);
        }
        for a in &mut artistas {
            win::por_natural(&mut a.albumes, |&i| ancha(&albumes[i as usize].nombre));
            a.albumes.sort_by_key(|&i| match albumes[i as usize].ano {
                0 => u32::MAX,
                x => x,
            });
        }
        win::por_natural(&mut artistas, |a| ancha(&a.nombre));
        let mut artista_de = vec![NADA; albumes.len()];
        for (i, a) in artistas.iter().enumerate() {
            for &al in &a.albumes {
                artista_de[al as usize] = i as u32;
            }
        }
        Indice {
            version: b.version(),
            hecho: Instant::now(),
            hecho_utc: win::ahora_utc(),
            album_por_id: albumes.iter().map(|a| a.id).zip(0..).collect(),
            artista_por_id: artistas.iter().map(|a| a.id).zip(0..).collect(),
            raices: b.raices().iter().map(|r| r.as_ref().into()).collect(),
            carpetas: HashMap::new(),
            ids,
            por_id,
            albumes,
            album_de,
            artistas,
            artista_de,
        }
    }

    pub fn id_de(&self, n: u32) -> String {
        texto_id("tr", self.ids[n as usize])
    }

    pub fn cancion(&self, id: &str) -> Option<u32> {
        let id = de_texto("tr", id)?;
        let i = self.por_id.partition_point(|x| x.0 <= id);
        self.por_id.get(i.checked_sub(1)?).filter(|x| x.0 == id).map(|x| x.1)
    }

    pub fn album_de(&self, cancion: u32) -> u32 {
        self.album_de[cancion as usize]
    }

    pub fn album(&self, id: &str) -> Option<u32> {
        self.album_por_id.get(&de_texto("al", id)?).copied()
    }

    pub fn artista(&self, id: &str) -> Option<u32> {
        self.artista_por_id.get(&de_texto("ar", id)?).copied()
    }

    /// El artista de un álbum.
    pub fn artista_de(&self, album: u32) -> Option<&Artista> {
        self.artistas.get(self.artista_de[album as usize] as usize)
    }

    pub fn id_carpeta(&mut self, ruta: &str) -> String {
        let id = huella(ruta);
        self.carpetas.entry(id).or_insert_with(|| ruta.into());
        texto_id("dr", id)
    }

    /// La carpeta de un id «dr-…» (o la carpeta de música n.º `id` si es un número).
    pub fn carpeta(&mut self, b: &dyn Biblioteca, id: &str) -> Option<String> {
        if let Ok(n) = id.trim().parse::<i32>() {
            return self.raices.get(usize::try_from(n).ok()?.checked_sub(1)?).map(|r| r.to_string());
        }
        let buscado = de_texto("dr", id)?;
        if let Some(d) = self.carpetas.get(&buscado) {
            return Some(d.to_string());
        }
        // aún no se había nombrado: se busca entre las carpetas de la biblioteca
        let mut vistas = std::collections::HashSet::new();
        for i in 0..b.canciones() {
            let ruta = b.ruta(i);
            let mut d = padre(&ruta).unwrap_or("");
            while !d.is_empty() && vistas.insert(clave(d)) {
                if self.id_carpeta(d) == id {
                    return Some(d.to_string());
                }
                if self.raices.iter().any(|r| igual(r, d)) {
                    break;
                }
                d = padre(d).unwrap_or("");
            }
        }
        None
    }

    /// El número (1, 2…) de la carpeta de música en la que está, o 0.
    pub fn numero_carpeta(&self, ruta: &str) -> usize {
        self.raices.iter().position(|r| igual(ruta, r) || dentro(ruta, r)).map_or(0, |i| i + 1)
    }
}
