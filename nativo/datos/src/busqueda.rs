//! Búsqueda que perdona: sin acentos ni mayúsculas («beyonce»), sin signos («acdc») y con alguna errata («metalica»). Cada
//! palabra tiene que aparecer en algún campo, y sale antes lo que mejor encaja: lo que es exactamente eso, lo que empieza así, lo
//! que lo contiene y, al final, lo que se parece.

use crate::biblioteca::Biblioteca;
use crate::cancion::marca;
use crate::catalogo::{Albumes, Grupitos};
use crate::texto::{IdTexto, plegar, plegar_en};

struct Palabra {
    b: Vec<u8>,
    /// Sus letras sueltas, para las erratas.
    letras: Vec<u16>,
    /// Qué letras tiene (un bit cada una): para descartar deprisa las que no se parecen.
    cuales: u64,
}

pub struct Consulta {
    palabras: Vec<Palabra>,
    entera: String,
}

fn bit(c: u16) -> u64 {
    1 << (c & 63)
}

/// Dónde está `que` en `en` desde `desde`.
fn donde(en: &[u8], que: &[u8], desde: usize) -> Option<usize> {
    let (&p, resto) = que.split_first()?;
    let mut i = desde;
    loop {
        i += en.get(i..)?.iter().position(|b| *b == p)?;
        if en[i + 1..].starts_with(resto) {
            return Some(i);
        }
        i += 1;
    }
}

/// ¿Está saltándose los espacios del texto?
fn junta(en: &[u8], que: &[u8]) -> bool {
    let Some((&p, resto)) = que.split_first() else { return false };
    let mut i = 0;
    while let Some(k) = en[i..].iter().position(|b| *b == p) {
        i += k + 1;
        let mut faltan = resto;
        for &c in &en[i..] {
            let Some((&f, mas)) = faltan.split_first() else { break };
            if c == b' ' {
                continue;
            }
            if c != f {
                break;
            }
            faltan = mas;
        }
        if faltan.is_empty() {
            return true;
        }
    }
    false
}

/// Distancia de Damerau-Levenshtein (con trasposiciones); en cuanto pasa de `max`, `max + 1`.
fn distancia(a: &[u16], b: &[u16], max: u32) -> u32 {
    const ANCHO: usize = 64;
    if a.len().abs_diff(b.len()) as u32 > max || b.len() >= ANCHO {
        // palabras de más de 64 letras no se buscan con erratas
        return max + 1;
    }
    // solo hacen falta tres filas de la tabla: la de ahora y las dos de antes
    let mut filas = [[0u32; ANCHO]; 3];
    for (j, x) in filas[1].iter_mut().enumerate() {
        *x = j as u32;
    }
    let (mut antes, mut ultima, mut esta) = (0, 1, 2);
    for i in 1..=a.len() {
        filas[esta][0] = i as u32;
        let mut menor = u32::MAX;
        for j in 1..=b.len() {
            let coste = (a[i - 1] != b[j - 1]) as u32;
            let mut v = (filas[ultima][j] + 1).min(filas[esta][j - 1] + 1).min(filas[ultima][j - 1] + coste);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(filas[antes][j - 2] + 1);
            }
            filas[esta][j] = v;
            menor = menor.min(v);
        }
        if menor > max {
            return max + 1;
        }
        (antes, ultima, esta) = (ultima, esta, antes);
    }
    filas[ultima][b.len()]
}

impl Palabra {
    /// Lo bien que está en un texto: palabra exacta, principio de palabra, dentro, o parecida.
    fn calidad(&self, texto: &[u8]) -> f64 {
        // la mejor de todas las veces que sale: «one» en «someone one» es la palabra entera, no el final de otra
        let mut mejor: f64 = 0.0;
        let mut desde = 0;
        while let Some(i) = donde(texto, &self.b, desde) {
            let inicio = i == 0 || texto[i - 1] == b' ';
            let fin = texto.get(i + self.b.len()).is_none_or(|c| *c == b' ');
            if inicio && fin {
                return 10.0;
            }
            mejor = mejor.max(if inicio { 7.0 } else { 4.0 });
            desde = i + 1;
        }
        if mejor > 0.0 {
            return mejor;
        }
        let n = self.letras.len();
        if n >= 3 && junta(texto, &self.b) {
            return 3.0;
        }
        if n < 4 {
            return 0.0;
        }
        // erratas: una letra de más, de menos, cambiada o dos cambiadas de sitio (dos en palabras largas)
        let max = if n >= 8 { 2 } else { 1 };
        let mut letras = [0u16; 64];
        for p in texto.split(|c| *c == b' ') {
            let mut k = 0;
            let mut tiene = 0;
            let mut anotar = |c: u16| {
                if let Some(x) = letras.get_mut(k) {
                    *x = c;
                }
                k += 1;
                tiene |= bit(c);
            };
            if p.is_ascii() {
                p.iter().for_each(|c| anotar(*c as u16));
            } else {
                std::str::from_utf8(p).unwrap_or("").encode_utf16().for_each(&mut anotar);
            }
            // cada errata quita una letra como mucho: si le faltan más, no hay nada que medir
            if k < 3 || k + (max as usize) < n || (self.cuales & !tiene).count_ones() > max {
                continue;
            }
            if k < 64 && distancia(&self.letras, &letras[..k], max) <= max {
                return 2.0;
            }
            // también al principio de una palabra más larga («metal» → «metallica»)
            if k > n && n < 64 && distancia(&self.letras, &letras[..n], max) <= max {
                return 1.5;
            }
        }
        0.0
    }
}

impl Consulta {
    pub fn nueva(q: &str) -> Self {
        let entera = plegar(q);
        let palabras = entera.split(' ').filter(|p| !p.is_empty()).map(|p| {
            let letras: Vec<u16> = p.encode_utf16().collect();
            Palabra { b: p.as_bytes().to_vec(), cuales: letras.iter().fold(0, |m, c| m | bit(*c)), letras }
        });
        Self { palabras: palabras.collect(), entera }
    }

    pub fn vacia(&self) -> bool {
        self.palabras.is_empty()
    }

    /// Cuánto encaja (0 = no encaja) con unos textos ya pasados por [`plegar`], cada uno con su peso. De más peso a menos: así
    /// los que ya no pueden mejorar lo encontrado ni se miran.
    pub fn puntos(&self, campos: &[(&str, f64)]) -> f64 {
        let mut total = 0.0;
        for p in &self.palabras {
            let mut mejor = 0.0;
            for (t, peso) in campos {
                if peso * 10.0 > mejor {
                    mejor = f64::max(mejor, p.calidad(t.as_bytes()) * peso);
                }
            }
            if mejor == 0.0 {
                return 0.0; // cada palabra tiene que estar en algún sitio
            }
            total += mejor;
        }
        if !self.palabras.is_empty() {
            // un campo que es exactamente lo buscado (el título entero, el artista entero) va primero
            total += campos.iter().filter(|(t, _)| *t == self.entera).map(|(_, peso)| 50.0 * peso).sum::<f64>();
        }
        total
    }
}

/// Los de más puntos primero; si empatan, en el orden en que venían. `None` si `sigue` dice que ya no hace falta.
fn mejores(n: usize, sigue: &dyn Fn() -> bool, mut puntos: impl FnMut(usize) -> f64) -> Option<Vec<u32>> {
    let mut v = Vec::new();
    for i in 0..n {
        if i & 1023 == 0 && !sigue() {
            return None;
        }
        let p = puntos(i);
        if p > 0.0 {
            v.push((p, i as u32));
        }
    }
    v.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    Some(v.into_iter().map(|x| x.1).collect())
}

/// Los textos de la biblioteca ya sin acentos ni signos, para no repetirlo en cada tecla. Se hace al abrir la búsqueda y se
/// suelta al salir; vale mientras no cambie [`Biblioteca::version`].
pub struct Buscador {
    letras: String,
    fin: Vec<u32>,
    /// Camino de cada carpeta desde su carpeta de música.
    caminos: Vec<String>,
    pub version: u32,
}

/// Lo encontrado, de más a menos parecido.
#[derive(Default, Debug)]
pub struct Encontrado {
    pub canciones: Vec<u32>,
    /// Posición en la lista de artistas (10 como mucho).
    pub artistas: Vec<u32>,
    /// Posición en la lista de álbumes (10 como mucho).
    pub albumes: Vec<u32>,
    /// Carpetas (12 como mucho).
    pub carpetas: Vec<u32>,
    /// Posición en la lista de playlists.
    pub playlists: Vec<u32>,
}

impl Buscador {
    pub fn nuevo(b: &Biblioteca) -> Self {
        let mut letras = String::new();
        let mut fin = Vec::with_capacity(b.textos.len());
        for i in 0..b.textos.len() {
            plegar_en(b.textos.ver(i as IdTexto), &mut letras);
            fin.push(letras.len() as u32);
        }
        letras.shrink_to_fit();
        let mut s = Self { letras, fin, caminos: Vec::with_capacity(b.carpetas.len()), version: b.version() };
        for (i, c) in b.carpetas.iter().enumerate() {
            // las de encima van siempre delante
            let camino = if i == 0 || c.padre == 0 { String::new() } else {
                let mut x = s.caminos[c.padre as usize].clone();
                seguir(&mut x, s.ver(c.nombre));
                x
            };
            s.caminos.push(camino);
        }
        s
    }

    fn ver(&self, id: IdTexto) -> &str {
        let i = id as usize;
        let ini = if i == 0 { 0 } else { self.fin.get(i - 1).copied().unwrap_or(0) };
        self.fin.get(i).and_then(|f| self.letras.get(ini as usize..*f as usize)).unwrap_or("")
    }

    /// Memoria que ocupa.
    pub fn bytes(&self) -> usize {
        self.letras.capacity() + self.fin.capacity() * 4 + self.caminos.iter().map(|c| c.capacity() + size_of::<String>()).sum::<usize>()
    }

    /// `None` si entretanto `sigue` dice que ya se ha escrito otra cosa.
    pub fn buscar(
        &self, b: &Biblioteca, albumes: &Albumes, artistas: &Grupitos, playlists: &[&str], q: &Consulta, sigue: &dyn Fn() -> bool,
    ) -> Option<Encontrado> {
        if q.vacia() {
            return Some(Encontrado::default());
        }
        let mut camino = String::new();
        let mut suelto = String::new();
        let canciones = mejores(b.len(), sigue, |i| {
            let c = &b.canciones[i];
            camino.clear();
            camino.push_str(self.caminos.get(c.carpeta as usize).map_or("", |s| s));
            seguir(&mut camino, self.ver(c.archivo));
            let titulo = if c.es(marca::NOMBRE_ARCHIVO) {
                suelto.clear();
                plegar_en(b.nombre_archivo(i as u32), &mut suelto);
                &suelto
            } else {
                self.ver(c.titulo)
            };
            q.puntos(&[(titulo, 3.0), (self.ver(c.artista), 2.0), (self.ver(c.album), 1.5), (self.ver(c.genero), 1.0), (&camino, 0.8)])
        })?;
        let mut art = mejores(artistas.items.len(), sigue, |i| q.puntos(&[(self.ver(artistas.items[i].nombre), 1.0)]))?;
        let mut alb = mejores(albumes.items.len(), sigue, |i| {
            let a = &albumes.items[i];
            q.puntos(&[(self.ver(a.nombre), 2.0), (self.ver(a.artista), 1.0)])
        })?;
        let arbol: Vec<u32> = b.descendientes(0).into_iter().filter(|c| !b.es_raiz(*c)).collect();
        let car = mejores(arbol.len(), sigue, |i| q.puntos(&[(self.ver(b.carpeta(arbol[i]).nombre), 1.0)]))?;
        let playlists = mejores(playlists.len(), sigue, |i| q.puntos(&[(&plegar(playlists[i]), 1.0)]))?;
        art.truncate(10);
        alb.truncate(10);
        let carpetas = car.into_iter().take(12).map(|i| arbol[i as usize]).collect();
        Some(Encontrado { canciones, artistas: art, albumes: alb, carpetas, playlists })
    }
}

fn seguir(s: &mut String, mas: &str) {
    if !s.is_empty() && !mas.is_empty() {
        s.push(' ');
    }
    s.push_str(mas);
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn perdona() {
        let p = |q: &str, t: &str| Consulta::nueva(q).puntos(&[(&plegar(t), 1.0)]);
        assert_eq!(p("beyonce", "Beyoncé"), 60.0);
        assert_eq!(p("acdc", "AC/DC"), 3.0);
        assert_eq!(p("beatels", "The Beatles"), 2.0);
        assert_eq!(p("metalica", "Metallica"), 2.0);
        assert_eq!(p("one", "someone one"), 10.0);
        assert_eq!(p("uno zzz", "uno"), 0.0);
        assert_eq!(p("", "uno"), 0.0);
    }
}
