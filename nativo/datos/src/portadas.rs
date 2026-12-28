//! Qué imagen es la carátula de una canción o de una carpeta. Aquí se elige y se da el orden en que probar; abrirla, reducirla y
//! guardarla en memoria es cosa de la interfaz.

use crate::biblioteca::Biblioteca;
use crate::cancion::marca;
use crate::en_linea::EnLinea;
use crate::escaneo::Listado;
use crate::rutas::{del_disco, extension, nombre, sin_extension, unir};
use crate::texto::{Anchas, clave, en_minusculas, iguales, ordenar};
use std::cmp::Reverse;
use std::collections::HashMap;

const DE_ARTE: [&str; 7] = ["scans", "scan", "covers", "cover", "artwork", "art", "images"];
const BUENAS: [&str; 5] = ["cover", "folder", "front", "portada", "album"];
const MALAS: [&str; 8] = ["back", "cd", "disc", "disk", "inlay", "tray", "inside", "obi"];
const MAX_IMAGENES: usize = 12;
const MAX_INCRUSTADAS: usize = 8;
const OCULTO: u32 = 0x2 | 0x4;

/// Lo que se prueba, de mejor a peor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Candidata {
    /// Una imagen (o la dirección de una en línea).
    Archivo(String),
    /// La de dentro de una canción.
    Incrustada(u32),
}

#[derive(Default)]
pub struct Portadas {
    /// Las que eligió el usuario: carpeta (por [`clave`]) y su imagen. Mandan sobre todo lo demás.
    a_mano: HashMap<String, String>,
}

/// Cuánto vale una imagen por su tipo.
fn valor(ext: &str) -> Option<i32> {
    [(".jpg", 0), (".jpeg", 0), (".png", 0), (".bmp", -1), (".gif", -2), (".tif", -3), (".tiff", -3), (".webp", -2)]
        .into_iter()
        .find(|(e, _)| iguales(e, ext))
        .map(|x| x.1)
}

/// ¿Es una imagen que vale de carátula?
pub fn es_imagen(ruta: &str) -> bool {
    valor(extension(ruta)).is_some()
}

/// La miniatura de 75×75 que Windows deja en las carpetas de música: nunca es la carátula, ni siquiera a falta de otra.
fn de_windows(ruta: &str) -> bool {
    iguales(sin_extension(ruta), "AlbumArtSmall")
}

fn buena(n: &str) -> bool {
    BUENAS.iter().any(|b| n.contains(b))
}

/// Imágenes candidatas de una carpeta y sus subcarpetas de arte, de mejor a peor. Se ignoran las ocultas o de sistema: Windows deja
/// en cada disco un AlbumArtSmall.jpg y un Folder.jpg de 200×200 ocultos. A igual puntuación gana la de más tamaño.
pub fn imagenes(dir: &str, linea: &dyn EnLinea) -> Vec<String> {
    if linea.es(dir) {
        // las que dice su índice, las de nombre de portada primero
        let v: Vec<String> = linea.imagenes(dir).into_iter().filter(|p| !de_windows(p)).collect();
        return en_orden(v, |p| Reverse(buena(&en_minusculas(sin_extension(p)))));
    }
    let Some(l) = Listado::abrir(&del_disco(dir)) else { return Vec::new() };
    let mut v: Vec<(String, i32, u64)> = Vec::new();
    let mut arte = Vec::new();
    let mut mirar = |l: Listado, d: &str, menos: i32, arte: &mut Vec<String>| {
        for x in l {
            let n = x.nombre.to_string_lossy();
            if x.atributos & 0x10 != 0 {
                if DE_ARTE.contains(&en_minusculas(&n).as_str()) {
                    arte.push(unir(d, &n));
                }
                continue;
            }
            let Some(mut p) = valor(extension(&n)).filter(|_| x.atributos & OCULTO == 0 && !de_windows(&n)) else { continue };
            let bajo = en_minusculas(sin_extension(&n));
            p += if buena(&bajo) { 10 } else { 0 };
            p -= if MALAS.iter().any(|m| bajo.contains(m)) { 5 } else { 0 };
            p -= if bajo.contains("small") || bajo.contains("thumb") { 8 } else { 0 };
            v.push((unir(d, &n), p - menos, x.tam));
        }
    };
    mirar(l, dir, 0, &mut arte);
    // las de la propia carpeta antes que los escaneos
    for a in arte {
        match Listado::abrir(&del_disco(&a)) {
            Some(l) => mirar(l, &a, 2, &mut Vec::new()),
            // como en C#: si una de arte no se deja abrir, de esta carpeta no se saca nada
            None => return Vec::new(),
        }
    }
    en_orden(v, |x| (Reverse(x.1), Reverse(x.2))).into_iter().map(|x| x.0).collect()
}

trait Ruta {
    fn ruta(&self) -> &str;
}
impl Ruta for String {
    fn ruta(&self) -> &str {
        self
    }
}
impl Ruta for (String, i32, u64) {
    fn ruta(&self) -> &str {
        &self.0
    }
}

/// Por `k` y, si empatan, por la ruta como el Explorador.
fn en_orden<T: Ruta, K: Ord>(v: Vec<T>, k: impl Fn(&T) -> K) -> Vec<T> {
    if v.len() < 2 {
        return v;
    }
    let anchas = Anchas::nuevas(v.iter().map(|x| x.ruta()));
    let ks: Vec<K> = v.iter().map(k).collect();
    let mut o: Vec<usize> = (0..v.len()).collect();
    ordenar(&mut o, &mut |a, b| ks[*a].cmp(&ks[*b]).then_with(|| anchas.comparar(*a, *b)));
    let mut v: Vec<Option<T>> = v.into_iter().map(Some).collect();
    o.into_iter().filter_map(|i| v[i].take()).collect()
}

/// Las imágenes de Windows que están ocultas, la más grande primero: mejor eso que nada.
fn ocultas(dir: &str) -> Vec<String> {
    let mut v: Vec<(u64, String)> = Listado::abrir(&del_disco(dir))
        .into_iter()
        .flatten()
        .filter(|x| x.atributos & 0x10 == 0 && x.atributos & OCULTO != 0)
        .map(|x| (x.tam, x.nombre.to_string_lossy().into_owned()))
        .filter(|(_, n)| es_imagen(n) && !de_windows(n))
        .collect();
    v.sort_by_key(|x| Reverse(x.0));
    v.into_iter().map(|(_, n)| unir(dir, &n)).collect()
}

fn subcarpetas(dir: &str, linea: &dyn EnLinea) -> Vec<String> {
    let v: Vec<String> = if linea.es(dir) {
        linea.subcarpetas(dir)
    } else {
        let l = Listado::abrir(&del_disco(dir)).into_iter().flatten();
        l.filter(|x| x.atributos & 0x10 != 0 && x.atributos & OCULTO == 0).map(|x| unir(dir, &x.nombre.to_string_lossy())).collect()
    };
    en_orden(v.into_iter().filter(|s| !DE_ARTE.contains(&en_minusculas(nombre(s)).as_str())).collect(), |_| ())
}

/// Las de la carpeta y luego las de sus subcarpetas (primer disco primero). Para cuando `prueba` da verdadero.
fn debajo(dir: &str, linea: &dyn EnLinea, honda: u32, prueba: &mut dyn FnMut(String) -> bool) -> bool {
    imagenes(dir, linea).into_iter().any(&mut *prueba)
        || honda <= 6 && subcarpetas(dir, linea).into_iter().any(|s| debajo(&s, linea, honda + 1, prueba))
}

impl Portadas {
    /// `elegidas`: `CustomCovers` de los ajustes (carpeta y nombre del archivo); `dir`, la carpeta `covers` de los datos.
    pub fn nuevas<'a>(elegidas: impl IntoIterator<Item = (&'a String, &'a String)>, dir: &str) -> Self {
        Self { a_mano: elegidas.into_iter().map(|(c, n)| (clave(c), unir(dir, n))).collect() }
    }

    /// La que eligió el usuario para esa carpeta, si sigue ahí.
    pub fn elegida(&self, dir: &str) -> Option<&str> {
        if self.a_mano.is_empty() {
            return None;
        }
        self.a_mano.get(&clave(dir)).map(String::as_str).filter(|f| del_disco(f).is_file())
    }

    /// La mejor imagen de una carpeta (sin mirar subcarpetas de discos); la elegida a mano primero.
    pub fn archivo(&self, dir: &str, linea: &dyn EnLinea) -> Option<String> {
        self.elegida(dir).map(str::to_owned).or_else(|| imagenes(dir, linea).into_iter().next())
    }

    /// Una imagen tras otra, hasta que `prueba` consiga abrir una (doce intentos como mucho).
    fn imagenes_hasta(
        &self, dir: &str, linea: &dyn EnLinea, descargar: bool, hondo: bool, prueba: &mut dyn FnMut(Candidata) -> bool,
    ) -> bool {
        let mut n = 0;
        let mut vale = false;
        let mut una = |f: String| {
            if !descargar && !linea.es(&f) && crate::onedrive::en_la_nube(&del_disco(&f)) {
                return false;
            }
            n += 1;
            vale = prueba(Candidata::Archivo(f));
            vale || n >= MAX_IMAGENES
        };
        if hondo { debajo(dir, linea, 0, &mut una) } else { imagenes(dir, linea).into_iter().any(una) };
        vale
    }

    /// La portada de una canción: la imagen de su carpeta; si no hay, la de dentro de ella misma (en una carpeta de canciones
    /// sueltas cada una lleva la suya) o de otra de `hermanas` del mismo álbum. `prueba` intenta abrir cada una y dice si vale.
    /// `hondo`: mirar también las subcarpetas (cabecera de un álbum). `descargar`: vale bajar imágenes de OneDrive.
    pub fn de_cancion(
        &self, b: &Biblioteca, id: u32, hermanas: &[u32], hondo: bool, descargar: bool, linea: &dyn EnLinea,
        prueba: &mut dyn FnMut(Candidata) -> bool,
    ) -> bool {
        let c = b.cancion(id);
        let dir = b.ruta_carpeta(c.carpeta);
        if let Some(f) = self.elegida(&dir)
            && prueba(Candidata::Archivo(f.to_owned()))
        {
            return true;
        }
        if self.imagenes_hasta(&dir, linea, descargar, hondo, prueba) {
            return true;
        }
        let suyo = b.textos.ver(c.album).trim();
        let del_album = hermanas.iter().copied().filter(|h| *h != id && iguales(b.album(*h).trim(), suyo));
        let mut dentro = std::iter::once(id).chain(del_album).filter(|i| !b.cancion(*i).es(marca::NUBE)).take(MAX_INCRUSTADAS);
        dentro.any(|i| prueba(Candidata::Incrustada(i)))
            || ocultas(&dir)
                .into_iter()
                .filter(|f| descargar || !crate::onedrive::en_la_nube(&del_disco(f)))
                .take(MAX_IMAGENES)
                .any(|f| prueba(Candidata::Archivo(f)))
    }

    /// La portada de una carpeta: una imagen suya (o de sus subcarpetas) o, si no hay, la de dentro de sus primeras canciones que
    /// ya estén en el dispositivo.
    pub fn de_carpeta(
        &self, b: &Biblioteca, carpeta: u32, descargar: bool, linea: &dyn EnLinea, prueba: &mut dyn FnMut(Candidata) -> bool,
    ) -> bool {
        let dir = b.ruta_carpeta(carpeta);
        if let Some(f) = self.elegida(&dir)
            && prueba(Candidata::Archivo(f.to_owned()))
        {
            return true;
        }
        if self.imagenes_hasta(&dir, linea, descargar, true, prueba) {
            return true;
        }
        let mut dentro = b.canciones_bajo(carpeta).into_iter().filter(|i| !b.cancion(*i).es(marca::NUBE)).take(MAX_INCRUSTADAS);
        dentro.any(|i| prueba(Candidata::Incrustada(i)))
            || ocultas(&dir)
                .into_iter()
                .filter(|f| descargar || !crate::onedrive::en_la_nube(&del_disco(f)))
                .any(|f| prueba(Candidata::Archivo(f)))
    }
}

/// Los bytes de una candidata, sin abrir la imagen.
pub fn bytes(b: &Biblioteca, c: &Candidata, linea: &dyn EnLinea) -> Option<Vec<u8>> {
    match c {
        Candidata::Archivo(f) if linea.es(f) => linea.leer_todo(f),
        Candidata::Archivo(f) => std::fs::read(del_disco(f)).ok(),
        Candidata::Incrustada(i) if b.cancion(*i).es(marca::EN_LINEA) => crate::etiquetas::imagen_de(&b.ruta(*i), linea).ok().flatten(),
        Candidata::Incrustada(i) => {
            let camino = b.camino(*i);
            let mut f = std::fs::File::open(&camino).ok()?;
            crate::etiquetas::imagen(&mut f, &camino.to_string_lossy()).ok().flatten()
        }
    }
}

/// Para el mosaico de una playlist: la primera canción de cada uno de sus álbumes (doce como mucho).
pub fn una_por_album(b: &Biblioteca, ids: &[u32]) -> Vec<u32> {
    let mut g = crate::texto::Grupos::nuevos(&b.textos);
    let mut visto = std::collections::HashSet::new();
    let es_nuevo = |i: &u32| {
        let c = b.cancion(*i);
        visto.insert((b.carpeta(c.carpeta).de_album, g.de(c.album)))
    };
    ids.iter().copied().filter(es_nuevo).take(MAX_IMAGENES).collect()
}

/// Para el mosaico de una carpeta de canciones sueltas (de varios álbumes, sin imagen propia): una por álbum, de sus doce primeras.
/// `None` si es un álbum normal. `leer` da el álbum de una que aún no tenga leídas las etiquetas.
pub fn sueltas(b: &Biblioteca, carpeta: u32, leer: &mut dyn FnMut(u32) -> Option<String>) -> Option<Vec<u32>> {
    let aqui: Vec<u32> = b.canciones_de(carpeta).iter().copied().filter(|i| !b.cancion(*i).es(marca::NUBE)).take(MAX_IMAGENES).collect();
    if aqui.len() < 2 {
        return None;
    }
    let mut albumes: Vec<String> = Vec::new();
    let mut una = Vec::new();
    for i in aqui {
        // sin leer, el álbum provisional es el nombre de la carpeta: se mira en el archivo
        let leido = if b.cancion(i).es(marca::LEIDA | marca::EN_LINEA) { None } else {
            Some(leer(i).filter(|a| !a.trim().is_empty()).unwrap_or_else(|| b.nombre_carpeta(carpeta).to_string()))
        };
        let a = en_minusculas(leido.as_deref().unwrap_or(b.album(i)).trim());
        if !albumes.contains(&a) {
            albumes.push(a);
            una.push(i);
        }
    }
    (una.len() >= 2).then_some(una)
}
