//! Texto como lo entiende C#: mayúsculas, acentos, orden del Explorador y cadenas repetidas guardadas una sola vez.

use crate::tablas::*;
use std::cmp::Ordering;
use windows::Win32::Globalization::{NormalizationD, NormalizeString};
use windows::Win32::UI::Shell::StrCmpLogicalW;
use windows::core::PCWSTR;

pub(crate) fn en_tramos(tabla: &[(u16, u16, u8, i32)], c: char) -> char {
    let v = c as u32;
    if v > 0xffff {
        return c;
    }
    let i = tabla.partition_point(|t| (t.1 as u32) < v);
    match tabla.get(i) {
        Some(&(a, _, paso, d)) if v >= a as u32 && (v - a as u32) % paso as u32 == 0 => {
            char::from_u32((v as i32 + d) as u32).unwrap_or(c)
        }
        _ => c,
    }
}

pub(crate) fn en_clase(tabla: &[(u16, u16)], c: char) -> bool {
    let v = c as u32;
    if v > 0xffff {
        return false;
    }
    let i = tabla.partition_point(|t| (t.1 as u32) < v);
    tabla.get(i).is_some_and(|t| v >= t.0 as u32)
}

/// `char.ToLowerInvariant`.
pub fn minuscula(c: char) -> char {
    if c.is_ascii() { c.to_ascii_lowercase() } else { en_tramos(&MINUSCULAS, c) }
}

/// `char.ToUpperInvariant`.
pub fn mayuscula(c: char) -> char {
    if c.is_ascii() { c.to_ascii_uppercase() } else { en_tramos(&MAYUSCULAS, c) }
}

/// La letra con la que C# compara sin mirar mayúsculas (`OrdinalIgnoreCase`): la mayúscula, menos la «ſ», que va por libre.
fn igualada(c: char) -> char {
    if c == '\u{17f}' { c } else { mayuscula(c) }
}

/// Signo que va encima de otra letra (el acento suelto de una «é» separada).
pub fn es_marca(c: char) -> bool {
    !c.is_ascii() && en_clase(&MARCAS, c)
}

/// `char.IsLetterOrDigit`.
pub fn es_letra(c: char) -> bool {
    if c.is_ascii() { c.is_ascii_alphanumeric() } else { en_clase(&LETRAS, c) }
}

/// `\d` y `char.IsDigit`: también las cifras de otros alfabetos.
pub fn es_cifra(c: char) -> bool {
    if c.is_ascii() { c.is_ascii_digit() } else { en_clase(&CIFRAS, c) }
}

/// `\w` de las expresiones regulares de .NET.
pub fn es_de_palabra(c: char) -> bool {
    es_letra(c)
        || es_marca(c)
        || matches!(c, '_' | '\u{203f}' | '\u{2040}' | '\u{2054}' | '\u{fe33}' | '\u{fe34}' | '\u{fe4d}'..='\u{fe4f}' | '\u{ff3f}')
}

pub fn en_minusculas(s: &str) -> String {
    if s.is_ascii() { s.to_ascii_lowercase() } else { s.chars().map(minuscula).collect() }
}

/// Iguales sin mirar mayúsculas (`OrdinalIgnoreCase`).
pub fn iguales(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    a.chars().map(igualada).eq(b.chars().map(igualada))
}

/// ¿Empieza por `inicio`, sin mirar mayúsculas? Devuelve lo que queda detrás.
pub fn tras_inicio<'a>(s: &'a str, inicio: &str) -> Option<&'a str> {
    let mut resto = s.chars();
    for c in inicio.chars() {
        if igualada(resto.next()?) != igualada(c) {
            return None;
        }
    }
    Some(resto.as_str())
}

/// La clave para juntar cadenas que solo cambian en mayúsculas.
pub fn clave(s: &str) -> String {
    if s.is_ascii() { s.to_ascii_uppercase() } else { s.chars().map(igualada).collect() }
}

/// `string.CompareOrdinal`: por unidades de 16 bits, que no es el orden de UTF-8 cuando hay emojis.
pub fn ordinal(a: &str, b: &str) -> Ordering {
    if a.is_ascii() || b.is_ascii() { a.cmp(b) } else { a.encode_utf16().cmp(b.encode_utf16()) }
}

/// Las letras separadas de sus acentos (NFD). Lo hace Windows; solo se le pregunta si hay algo que no sea ASCII.
pub fn descomponer(s: &str) -> std::borrow::Cow<'_, str> {
    if s.is_ascii() {
        return s.into();
    }
    let w: Vec<u16> = s.encode_utf16().collect();
    let mut sale = vec![0u16; w.len() * 3 + 16];
    for _ in 0..4 {
        // SAFETY: los dos trozos llevan su longitud.
        let n = unsafe { NormalizeString(NormalizationD, &w, Some(&mut sale)) };
        if n > 0 {
            return String::from_utf16_lossy(sale.get(..n as usize).unwrap_or(&[])).into();
        }
        // no cabe: devuelve, en negativo, cuánto hace falta
        let falta = n.unsigned_abs() as usize;
        if falta <= sale.len() {
            break;
        }
        sale.resize(falta + 16, 0);
    }
    s.into()
}

/// Minúsculas, sin acentos y con los signos convertidos en espacios (uno solo entre palabras): lo que mira la búsqueda.
pub fn plegar(s: &str) -> String {
    let mut sale = String::with_capacity(s.len());
    plegar_en(s, &mut sale);
    sale
}

/// Como [`plegar`], añadiendo a `sale` (la búsqueda junta así todos los textos en uno).
pub fn plegar_en(s: &str, sale: &mut String) {
    let ini = sale.len();
    let mut espacio = true;
    for c in descomponer(s).chars() {
        if es_marca(c) {
            continue;
        }
        if es_letra(c) {
            sale.push(minuscula(c));
            espacio = false;
        } else if !espacio {
            sale.push(' ');
            espacio = true;
        }
    }
    if sale.len() > ini && sale.ends_with(' ') {
        sale.pop();
    }
}

/// En minúsculas y sin acentos, con sus signos: lo que mira el filtro de las páginas.
pub fn sencillo(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    descomponer(s).chars().filter(|c| !es_marca(*c)).map(minuscula).collect()
}

/// UTF-16 terminado en cero, para Windows.
pub fn ancho(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Cadenas ya en UTF-16 para ordenarlas sin convertirlas en cada comparación.
#[derive(Default)]
pub struct Anchas {
    letras: Vec<u16>,
    inicio: Vec<u32>,
}

impl Anchas {
    pub fn nuevas<'a>(textos: impl Iterator<Item = &'a str>) -> Self {
        let mut a = Self::default();
        for t in textos {
            a.inicio.push(a.letras.len() as u32);
            // un cero dentro cortaría la comparación, que es lo que hace también el marshalling de C#
            a.letras.extend(t.encode_utf16());
            a.letras.push(0);
        }
        a
    }

    /// Orden «natural» del Explorador (2 < 10) entre la `i` y la `j`.
    pub fn comparar(&self, i: usize, j: usize) -> Ordering {
        let (Some(&a), Some(&b)) = (self.inicio.get(i), self.inicio.get(j)) else { return Ordering::Equal };
        // SAFETY: cada cadena acaba en cero dentro de `letras`.
        unsafe { StrCmpLogicalW(PCWSTR(self.letras.as_ptr().add(a as usize)), PCWSTR(self.letras.as_ptr().add(b as usize))) }.cmp(&0)
    }
}

/// Orden «natural» del Explorador entre dos cadenas sueltas.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (a, b) = (ancho(a), ancho(b));
    // SAFETY: acaban en cero.
    unsafe { StrCmpLogicalW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr())) }.cmp(&0)
}

/// Ordena sin cambiar el orden de los empates. El de la biblioteca estándar se niega (y cierra el programa) si la comparación
/// no es coherente, y la del Explorador no lo garantiza: este, como mucho, deja dos nombres raros en otro sitio.
pub fn ordenar<T: Copy>(v: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering) {
    let mut aparte = Vec::with_capacity(v.len());
    mezclar(v, &mut aparte, cmp);
}

fn mezclar<T: Copy>(v: &mut [T], aparte: &mut Vec<T>, cmp: &mut impl FnMut(&T, &T) -> Ordering) {
    let n = v.len();
    if n <= 12 {
        for i in 1..n {
            let mut j = i;
            while j > 0 && cmp(&v[j - 1], &v[j]) == Ordering::Greater {
                v.swap(j - 1, j);
                j -= 1;
            }
        }
        return;
    }
    let mitad = n / 2;
    mezclar(&mut v[..mitad], aparte, cmp);
    mezclar(&mut v[mitad..], aparte, cmp);
    // lo que ya venía ordenado (casi todo, al reescanear) no se mueve
    if cmp(&v[mitad - 1], &v[mitad]) != Ordering::Greater {
        return;
    }
    aparte.clear();
    aparte.extend_from_slice(&v[..mitad]);
    let (mut i, mut j) = (0, mitad);
    for k in 0..n {
        if i >= mitad {
            break;
        }
        if j < n && cmp(&aparte[i], &v[j]) == Ordering::Greater {
            v[k] = v[j];
            j += 1;
        } else {
            v[k] = aparte[i];
            i += 1;
        }
    }
}

/// Número de una cadena guardada en [`Textos`]. El 0 es siempre la cadena vacía.
pub type IdTexto = u32;

/// Cadenas guardadas una sola vez, todas seguidas: el artista de 200 canciones ocupa lo que uno.
/// Solo crece; al reescanear se hace otra nueva y lo que ya no se use se va con la vieja.
#[derive(Clone)]
pub struct Textos {
    letras: String,
    fin: Vec<u32>,
    /// id + 1 de cada cadena, por su resto (0 = hueco)
    huecos: Vec<u32>,
}

impl Default for Textos {
    fn default() -> Self {
        Self::nuevos(0)
    }
}

fn resumen(b: &[u8]) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let mut h = b.len() as u64;
    let (trozos, resto) = b.as_chunks::<8>();
    for t in trozos {
        h = (h.rotate_left(5) ^ u64::from_le_bytes(*t)).wrapping_mul(K);
    }
    for &x in resto {
        h = (h.rotate_left(5) ^ x as u64).wrapping_mul(K);
    }
    h ^ (h >> 29)
}

impl Textos {
    pub fn nuevos(previstos: usize) -> Self {
        let mut t = Self { letras: String::new(), fin: Vec::with_capacity(previstos), huecos: vec![0; (previstos * 2).next_power_of_two().max(64)] };
        t.poner("");
        t
    }

    pub fn len(&self) -> usize {
        self.fin.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fin.len() <= 1
    }

    pub fn ver(&self, id: IdTexto) -> &str {
        let i = id as usize;
        let ini = if i == 0 { 0 } else { self.fin.get(i - 1).copied().unwrap_or(0) };
        self.fin.get(i).and_then(|&f| self.letras.get(ini as usize..f as usize)).unwrap_or("")
    }

    pub fn buscar(&self, s: &str) -> Option<IdTexto> {
        let mascara = self.huecos.len() - 1;
        let mut h = resumen(s.as_bytes()) as usize & mascara;
        loop {
            match self.huecos[h] {
                0 => return None,
                id if self.ver(id - 1) == s => return Some(id - 1),
                _ => h = (h + 1) & mascara,
            }
        }
    }

    pub fn poner(&mut self, s: &str) -> IdTexto {
        if let Some(id) = self.buscar(s) {
            return id;
        }
        // 4 GB de nombres no los tiene nadie; si pasara, queda en blanco en vez de cerrarse
        if self.letras.len() + s.len() > u32::MAX as usize {
            return 0;
        }
        if (self.fin.len() + 1) * 4 > self.huecos.len() * 3 {
            self.crecer();
        }
        let id = self.fin.len() as u32;
        self.letras.push_str(s);
        self.fin.push(self.letras.len() as u32);
        self.colocar(id);
        id
    }

    fn colocar(&mut self, id: u32) {
        let mascara = self.huecos.len() - 1;
        let mut h = resumen(self.ver(id).as_bytes()) as usize & mascara;
        while self.huecos[h] != 0 {
            h = (h + 1) & mascara;
        }
        self.huecos[h] = id + 1;
    }

    fn crecer(&mut self) {
        self.huecos = vec![0; self.huecos.len() * 2];
        for id in 0..self.fin.len() as u32 {
            self.colocar(id);
        }
    }

    /// Suelta la memoria pedida de más (al acabar de cargar).
    pub fn ajustar(&mut self) {
        self.letras.shrink_to_fit();
        self.fin.shrink_to_fit();
    }

    pub fn bytes(&self) -> usize {
        self.letras.capacity() + self.fin.capacity() * 4 + self.huecos.capacity() * 4
    }
}

/// Junta ids de texto que solo cambian en mayúsculas: el número de su grupo es el id del primero que se vio.
pub struct Grupos<'a> {
    textos: &'a Textos,
    visto: Vec<u32>,
    por_clave: std::collections::HashMap<String, u32>,
}

impl<'a> Grupos<'a> {
    pub fn nuevos(textos: &'a Textos) -> Self {
        Self { textos, visto: vec![0; textos.len()], por_clave: Default::default() }
    }

    pub fn de(&mut self, id: IdTexto) -> u32 {
        let i = id as usize;
        match self.visto.get(i) {
            Some(&v) if v != 0 => return v - 1,
            None => return id,
            _ => {}
        }
        let g = *self.por_clave.entry(clave(self.textos.ver(id))).or_insert(id);
        self.visto[i] = g + 1;
        g
    }
}
