//! Álbumes, artistas y géneros: listas de números que se calculan de una pasada y valen mientras no cambie
//! [`Biblioteca::version`].

use crate::biblioteca::{Biblioteca, NINGUNA};
use crate::cancion::{Cancion, carpeta_de_disco, marca};
use crate::texto::{Anchas, Grupos, IdTexto, en_minusculas, iguales, ordenar};
use std::collections::HashMap;
use std::hash::Hash;

#[derive(Clone, Copy, Debug)]
pub struct Album {
    /// Carpeta del álbum (la de encima si está repartido en carpetas de disco).
    pub carpeta: u32,
    pub nombre: IdTexto,
    pub artista: IdTexto,
    /// Año más repetido en sus canciones (0 si no lo dicen).
    pub ano: u32,
    ini: u32,
    n: u32,
}

/// Un artista o un género.
#[derive(Clone, Copy, Debug)]
pub struct Grupo {
    pub nombre: IdTexto,
    ini: u32,
    n: u32,
}

/// Una lista y las canciones de todos sus elementos, seguidas.
#[derive(Default)]
pub struct Lista<T> {
    pub items: Vec<T>,
    ids: Vec<u32>,
}

pub type Albumes = Lista<Album>;
pub type Grupitos = Lista<Grupo>;

impl Lista<Album> {
    /// Las canciones de uno, en el orden del disco.
    pub fn canciones(&self, a: &Album) -> &[u32] {
        self.ids.get(a.ini as usize..(a.ini + a.n) as usize).unwrap_or(&[])
    }
}

impl Lista<Grupo> {
    pub fn canciones(&self, g: &Grupo) -> &[u32] {
        self.ids.get(g.ini as usize..(g.ini + g.n) as usize).unwrap_or(&[])
    }
}

/// Junta por clave en el orden en que sale cada una (como `GroupBy`): las canciones seguidas y dónde empieza y cuánto ocupa
/// cada grupo.
pub(crate) fn agrupar<K: Hash + Eq>(claves: impl Iterator<Item = (u32, K)>) -> (Vec<u32>, Vec<(u32, u32)>) {
    let mut numero: HashMap<K, u32> = HashMap::new();
    let mut de = Vec::new();
    let mut grupos: Vec<(u32, u32)> = Vec::new();
    for (id, k) in claves {
        let g = *numero.entry(k).or_insert(grupos.len() as u32);
        if g as usize == grupos.len() {
            grupos.push((0, 0));
        }
        grupos[g as usize].1 += 1;
        de.push((id, g));
    }
    let mut desde = 0;
    for g in &mut grupos {
        g.0 = desde;
        desde += g.1;
    }
    let mut hueco: Vec<u32> = grupos.iter().map(|g| g.0).collect();
    let mut ids = vec![0; de.len()];
    for (id, g) in de {
        ids[hueco[g as usize] as usize] = id;
        hueco[g as usize] += 1;
    }
    (ids, grupos)
}

/// El más repetido (el primero que salió, si empatan).
pub(crate) fn mas_repetido<K: PartialEq + Copy>(de: impl Iterator<Item = K>) -> Option<K> {
    let mut v: Vec<(K, u32)> = Vec::new();
    for k in de {
        match v.iter_mut().rev().find(|x| x.0 == k) {
            Some(x) => x.1 += 1,
            None => v.push((k, 1)),
        }
    }
    v.into_iter().reduce(|a, b| if b.1 > a.1 { b } else { a }).map(|x| x.0)
}

/// El año más repetido de unas canciones (0 si ninguna lo dice).
pub(crate) fn ano_de(b: &Biblioteca, ids: &[u32]) -> u32 {
    mas_repetido(ids.iter().map(|i| b.cancion(*i).ano).filter(|a| *a > 0)).unwrap_or(0)
}

/// Pone las canciones de un álbum en su orden y saca lo demás de ellas. Las canciones llegan en el orden de la biblioteca, que
/// ya es por carpeta y nombre de archivo: por eso el número de la canción sirve para comparar las dos cosas.
fn montar(b: &Biblioteca, ids: &mut [u32], ini: u32) -> Album {
    let primera = ids.first().map_or(NINGUNA, |i| *i);
    if !b.cancion(primera).es(marca::NOMBRE_ARCHIVO) {
        // un álbum doble no mezcla sus discos: primero el disco, por su etiqueta o por su carpeta de disco
        let ultimo = |n: u32| if n == 0 { u32::MAX } else { n };
        ids.sort_by_cached_key(|i| {
            let c = b.cancion(*i);
            (ultimo(c.disco), b.canciones_de(c.carpeta).first().copied(), ultimo(c.pista), *i)
        });
    }
    let c = b.cancion(ids.first().map_or(NINGUNA, |i| *i));
    let artista = if ids.iter().any(|i| b.cancion(*i).es(marca::RECOPILATORIO)) {
        b.varios()
    } else {
        mas_repetido(ids.iter().map(|i| b.cancion(*i).de_artista)).unwrap_or(0)
    };
    Album { carpeta: b.carpeta(c.carpeta).de_album, nombre: c.album, artista, ano: ano_de(b, ids), ini, n: ids.len() as u32 }
}

fn por_nombre<T: Copy>(b: &Biblioteca, items: &mut Vec<T>, nombre: impl Fn(&T) -> IdTexto) {
    let anchas = Anchas::nuevas(items.iter().map(|x| b.textos.ver(nombre(x))));
    let mut o: Vec<u32> = (0..items.len() as u32).collect();
    ordenar(&mut o, &mut |x, y| anchas.comparar(*x as usize, *y as usize));
    *items = o.into_iter().map(|i| items[i as usize]).collect();
}

/// Álbumes: canciones de la misma carpeta con el mismo nombre de álbum, por nombre.
pub fn albumes(b: &Biblioteca) -> Albumes {
    let mut g = Grupos::nuevos(&b.textos);
    let (mut ids, grupos) =
        agrupar(b.canciones.iter().enumerate().map(|(i, c)| (i as u32, (b.carpeta(c.carpeta).de_album, g.de(c.album)))));
    let mut items: Vec<Album> =
        grupos.into_iter().map(|(ini, n)| montar(b, &mut ids[ini as usize..(ini + n) as usize], ini)).collect();
    por_nombre(b, &mut items, |a| a.nombre);
    Lista { items, ids }
}

fn grupos_de(b: &Biblioteca, cual: impl Fn(&Cancion) -> IdTexto) -> Grupitos {
    let mut g = Grupos::nuevos(&b.textos);
    let (ids, grupos) =
        agrupar(b.canciones.iter().enumerate().filter(|(_, c)| cual(c) != 0).map(|(i, c)| (i as u32, g.de(cual(c)))));
    let mut items: Vec<Grupo> =
        grupos.into_iter().map(|(ini, n)| Grupo { nombre: cual(b.cancion(ids[ini as usize])), ini, n }).collect();
    por_nombre(b, &mut items, |a| a.nombre);
    Lista { items, ids }
}

/// Artistas por el artista del álbum (o el de la canción si las etiquetas no lo dicen). Los recopilatorios no crean un artista
/// por cada canción suelta: salen en los álbumes y en la página de cada artista que aparezca.
pub fn artistas(b: &Biblioteca) -> Grupitos {
    grupos_de(b, |c| if c.es(marca::RECOPILATORIO) { 0 } else { c.de_artista })
}

/// Géneros de las etiquetas (los que no tienen género no salen).
pub fn generos(b: &Biblioteca) -> Grupitos {
    grupos_de(b, |c| c.genero)
}

fn las_que(b: &Biblioteca, si: impl Fn(&Cancion) -> bool) -> Vec<u32> {
    b.canciones.iter().enumerate().filter(|(_, c)| si(c)).map(|(i, _)| i as u32).collect()
}

/// Las suyas (como artista del álbum) y en las que sale (como artista de la canción, también en recopilatorios).
pub fn canciones_de_artista(b: &Biblioteca, nombre: &str) -> Vec<u32> {
    let es = |t: IdTexto| iguales(b.textos.ver(t), nombre);
    las_que(b, |c| es(c.de_artista) || c.principal != c.de_artista && es(c.principal))
}

pub fn canciones_de_genero(b: &Biblioteca, nombre: &str) -> Vec<u32> {
    las_que(b, |c| iguales(b.textos.ver(c.genero), nombre))
}

fn clave_de(b: &Biblioteca, carpeta: u32, album: IdTexto) -> String {
    format!("{}|{}", b.ruta_carpeta(carpeta), en_minusculas(b.textos.ver(album)))
}

/// La clave con la que se guarda un álbum en los ajustes: su carpeta y su nombre en minúsculas.
pub fn clave_album(b: &Biblioteca, a: &Album) -> String {
    clave_de(b, a.carpeta, a.nombre)
}

/// La del álbum al que pertenece una canción.
pub fn clave_album_de(b: &Biblioteca, id: u32) -> String {
    let c = b.cancion(id);
    clave_de(b, b.carpeta(c.carpeta).de_album, c.album)
}

fn album_en(b: &Biblioteca, carpeta: u32, nombre: &str) -> Option<(Album, Vec<u32>)> {
    let mismo = |c: &Cancion| b.carpeta(c.carpeta).de_album == carpeta && iguales(b.textos.ver(c.album), nombre);
    let mut ids: Vec<u32> = if (carpeta as usize) < b.carpetas.len() {
        // las de su carpeta y las de sus carpetas de disco («CD 1», «CD 2»…)
        let discos = b.hijas(carpeta).iter().filter(|h| carpeta_de_disco(b.nombre_carpeta(**h)));
        std::iter::once(&carpeta).chain(discos).flat_map(|d| b.canciones_de(*d)).copied().filter(|i| mismo(b.cancion(*i))).collect()
    } else {
        las_que(b, mismo)
    };
    if ids.is_empty() {
        return None;
    }
    ids.sort_unstable();
    let a = montar(b, &mut ids, 0);
    Some((a, ids))
}

/// Un álbum por su clave, sin agrupar toda la biblioteca.
pub fn album(b: &Biblioteca, clave: &str) -> Option<(Album, Vec<u32>)> {
    let (dir, nombre) = clave.split_once('|').filter(|(d, _)| !d.is_empty())?;
    album_en(b, b.buscar_carpeta(dir)?, nombre)
}

/// El álbum de una canción, con todas las suyas en orden.
pub fn album_de(b: &Biblioteca, id: u32) -> Option<(Album, Vec<u32>)> {
    let c = b.canciones.get(id as usize)?;
    album_en(b, b.carpeta(c.carpeta).de_album, b.textos.ver(c.album))
}
