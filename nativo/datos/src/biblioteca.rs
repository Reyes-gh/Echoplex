//! El índice de la música: carpetas y canciones, todo por número. Pensado para 100.000 canciones: las rutas no se guardan, se
//! montan cuando hacen falta con los nombres de sus carpetas.

use crate::cancion::{Cancion, carpeta_de_disco, es_varios, marca, prefijo_pista, principal};
use crate::en_linea::EnLinea;
use crate::escaneo::{ArchivoVisto, NADA, Recorrido};
use crate::meta::{CacheEtiquetas, Meta, VERSION};
use crate::rutas::{del_disco, dentro, nombre, padre, sin_extension, unir};
use crate::texto::{Anchas, IdTexto, Textos, clave, iguales, ordenar, tras_inicio};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// La carpeta que reúne todas («Toda tu música»): no es una ruta de verdad, sus hijas son las carpetas de música.
pub const TODA: u32 = 0;
/// Cómo se llama en los ajustes (contextos recientes, última sesión).
pub const RUTA_TODA: &str = "::todo";
/// Ninguna canción o carpeta.
pub const NINGUNA: u32 = NADA;

#[derive(Clone)]
pub struct Carpeta {
    /// La de encima ([`TODA`] en las carpetas de música).
    pub padre: u32,
    /// Su nombre; en las carpetas de música, la ruta entera.
    pub nombre: IdTexto,
    /// A qué carpeta van sus álbumes: ella misma o, si es de un disco («CD 1»), la de encima.
    pub de_album: u32,
    /// Canciones dentro, con las de sus subcarpetas.
    pub total: u32,
    propias: (u32, u32),
    hijas: Vec<u32>,
    pub en_linea: bool,
    /// Carpeta de música en línea desconectada: sigue en el árbol, sin canciones.
    pub conectada: bool,
}

#[derive(Clone)]
pub struct Biblioteca {
    pub textos: Textos,
    /// En el orden de la biblioteca: por carpeta de música, carpeta y nombre de archivo.
    pub canciones: Vec<Cancion>,
    pub carpetas: Vec<Carpeta>,
    /// Las carpetas de música configuradas, existan o no.
    pub raices: Vec<String>,
    /// Carpetas de fuera de la biblioteca que hacen falta como carpeta de álbum (una raíz que es «CD 1»): ruta y número.
    fuera: Vec<String>,
    por_carpeta: Vec<u32>,
    por_ruta: Indice,
    rutas_carpeta: Indice,
    raros: HashMap<(u32, IdTexto), OsString>,
    nombres_en_linea: HashMap<u32, IdTexto>,
    version: u32,
}

/// Resultado de cargar o reescanear.
pub enum Carga {
    /// Todo sigue igual: vale la de antes. Van las que pasaron a estar solo en la nube (`true`) o en el dispositivo.
    Igual { nube: Vec<(u32, bool)> },
    Nueva {
        biblioteca: Box<Biblioteca>,
        /// Dónde está ahora cada canción de la de antes ([`NINGUNA`] si ya no está): para la cola, las páginas abiertas…
        ahora: Vec<u32>,
    },
}

/// Tabla de números por el resumen de su ruta, sin mirar mayúsculas.
#[derive(Clone)]
struct Indice(Vec<u32>);

/// Resumen que se puede seguir por partes: el de una canción es el de su carpeta seguido de su nombre.
#[derive(Clone, Copy)]
struct Resumen(u64);

impl Resumen {
    const INICIO: Self = Self(0xcbf2_9ce4_8422_2325);

    fn con(self, s: &str) -> Self {
        let mut h = self.0;
        if s.is_ascii() {
            for b in s.bytes() {
                h = (h ^ b.to_ascii_uppercase() as u64).wrapping_mul(0x100_0000_01b3);
            }
        } else {
            for c in clave(s).chars() {
                h = (h ^ c as u64).wrapping_mul(0x100_0000_01b3);
            }
        }
        Self(h)
    }

    fn hueco(self, n: usize) -> usize {
        (self.0 ^ self.0 >> 32) as usize & (n - 1)
    }
}

impl Indice {
    fn nuevo(n: usize) -> Self {
        Self(vec![0; (n * 2).next_power_of_two().max(16)])
    }

    /// Pone `id` si no hay ya otro igual.
    fn poner(&mut self, h: Resumen, id: u32, igual: impl Fn(u32) -> bool) {
        let n = self.0.len();
        let mut i = h.hueco(n);
        while self.0[i] != 0 {
            if igual(self.0[i] - 1) {
                return;
            }
            i = (i + 1) & (n - 1);
        }
        self.0[i] = id + 1;
    }

    fn buscar(&self, h: Resumen, igual: impl Fn(u32) -> bool) -> Option<u32> {
        let n = self.0.len();
        let mut i = h.hueco(n);
        while self.0[i] != 0 {
            if igual(self.0[i] - 1) {
                return Some(self.0[i] - 1);
            }
            i = (i + 1) & (n - 1);
        }
        None
    }
}

static VERSIONES: AtomicU32 = AtomicU32::new(1);

impl Default for Biblioteca {
    fn default() -> Self {
        let mut textos = Textos::nuevos(16);
        textos.poner("Varios artistas");
        Self {
            textos,
            canciones: Vec::new(),
            carpetas: vec![Carpeta { padre: NADA, nombre: 0, de_album: TODA, total: 0, propias: (0, 0), hijas: Vec::new(), en_linea: false, conectada: true }],
            raices: Vec::new(),
            fuera: Vec::new(),
            por_carpeta: Vec::new(),
            por_ruta: Indice::nuevo(0),
            rutas_carpeta: Indice::nuevo(0),
            raros: HashMap::new(),
            nombres_en_linea: HashMap::new(),
            version: VERSIONES.fetch_add(1, Relaxed),
        }
    }
}

impl Biblioteca {
    // ---------- carpetas ----------

    pub fn carpeta(&self, id: u32) -> &Carpeta {
        self.carpetas.get(id as usize).unwrap_or(&self.carpetas[0])
    }

    /// Las de dentro, por nombre. De [`TODA`], las carpetas de música que existen.
    pub fn hijas(&self, id: u32) -> &[u32] {
        self.carpetas.get(id as usize).map_or(&[], |c| &c.hijas)
    }

    /// Carpetas de música que existen ahora mismo.
    pub fn presentes(&self) -> &[u32] {
        self.hijas(TODA)
    }

    pub fn es_raiz(&self, id: u32) -> bool {
        id != TODA && self.carpeta(id).padre == TODA
    }

    /// Su carpeta de música.
    pub fn raiz_de(&self, mut id: u32) -> u32 {
        while id != TODA && self.carpeta(id).padre != TODA {
            id = self.carpeta(id).padre;
        }
        id
    }

    /// ¿Es `id` la carpeta `encima`, o está dentro de ella?
    pub fn cae_en(&self, mut id: u32, encima: u32) -> bool {
        loop {
            if id == encima || encima == TODA {
                return true;
            }
            if id == TODA || id as usize >= self.carpetas.len() {
                return false;
            }
            id = self.carpeta(id).padre;
        }
    }

    pub fn ruta_carpeta(&self, id: u32) -> String {
        let mut s = String::new();
        self.ruta_carpeta_en(id, &mut s);
        s
    }

    fn ruta_carpeta_en(&self, id: u32, s: &mut String) {
        if id == TODA {
            return s.push_str(RUTA_TODA);
        }
        let Some(c) = self.carpetas.get(id as usize) else {
            // las de fuera van numeradas detrás
            return s.push_str(self.fuera.get(id as usize - self.carpetas.len()).map_or("", |f| f));
        };
        if c.padre != TODA {
            self.ruta_carpeta_en(c.padre, s);
            if !s.ends_with('\\') {
                s.push('\\');
            }
        }
        s.push_str(self.textos.ver(c.nombre));
    }

    /// Su nombre a secas (el último trozo de la ruta).
    pub fn nombre_carpeta(&self, id: u32) -> &str {
        match self.carpetas.get(id as usize) {
            _ if id == TODA => RUTA_TODA,
            Some(c) => nombre(self.textos.ver(c.nombre)),
            None => nombre(self.fuera.get(id as usize - self.carpetas.len()).map_or("", |f| f)),
        }
    }

    /// Como se enseña: «Toda tu música», el nombre que se le puso a una carpeta en línea, o el suyo.
    pub fn nombre_visible(&self, id: u32) -> String {
        if id == TODA {
            return "Toda tu música".into();
        }
        if let Some(t) = self.nombres_en_linea.get(&id) {
            return self.textos.ver(*t).to_string();
        }
        match self.nombre_carpeta(id) {
            "" => self.ruta_carpeta(id).trim_end_matches('\\').to_string(),
            n => n.to_string(),
        }
    }

    /// «Raíz / sub / carpeta» (con la carpeta de música delante si hay varias configuradas).
    pub fn ruta_visible(&self, id: u32) -> String {
        if id == TODA || id as usize >= self.carpetas.len() {
            return self.ruta_carpeta(id);
        }
        let mut partes = Vec::new();
        let mut d = id;
        while !self.es_raiz(d) {
            partes.push(self.textos.ver(self.carpeta(d).nombre).to_string());
            d = self.carpeta(d).padre;
        }
        if self.raices.len() > 1 || partes.is_empty() {
            partes.push(self.nombre_visible(d));
        }
        partes.reverse();
        partes.join(" / ")
    }

    pub fn buscar_carpeta(&self, ruta: &str) -> Option<u32> {
        if iguales(ruta, RUTA_TODA) {
            return Some(TODA);
        }
        self.rutas_carpeta
            .buscar(Resumen::INICIO.con(ruta), |id| iguales(&self.ruta_carpeta(id), ruta))
            .or_else(|| self.fuera.iter().position(|f| iguales(f, ruta)).map(|i| (self.carpetas.len() + i) as u32))
    }

    /// Canciones que están justo en esta carpeta.
    pub fn canciones_de(&self, id: u32) -> &[u32] {
        self.carpetas.get(id as usize).and_then(|c| self.por_carpeta.get(c.propias.0 as usize..c.propias.1 as usize)).unwrap_or(&[])
    }

    /// Todas las de dentro (con subcarpetas), en el orden de la biblioteca.
    pub fn canciones_bajo(&self, id: u32) -> Vec<u32> {
        if id == TODA {
            return (0..self.canciones.len() as u32).collect();
        }
        let mut v = Vec::with_capacity(self.carpetas.get(id as usize).map_or(0, |c| c.total as usize));
        self.juntar(id, &mut v);
        // los números de las canciones ya van en el orden de la biblioteca
        v.sort_unstable();
        v
    }

    fn juntar(&self, id: u32, v: &mut Vec<u32>) {
        v.extend_from_slice(self.canciones_de(id));
        for &h in self.hijas(id) {
            self.juntar(h, v);
        }
    }

    /// Las subcarpetas de una, todas, de arriba abajo como en el árbol.
    pub fn descendientes(&self, id: u32) -> Vec<u32> {
        let mut v = Vec::new();
        fn bajar(b: &Biblioteca, id: u32, v: &mut Vec<u32>) {
            for &h in b.hijas(id) {
                v.push(h);
                bajar(b, h, v);
            }
        }
        bajar(self, id, &mut v);
        v
    }

    /// Qué carpetas están enteras en la nube: ninguna canción suya, ni de sus subcarpetas, está en el dispositivo.
    pub fn solo_en_la_nube(&self) -> Vec<bool> {
        let mut nube: Vec<bool> = self.carpetas.iter().map(|c| c.total > 0).collect();
        for c in self.canciones.iter().filter(|c| !c.es(marca::NUBE)) {
            let mut d = c.carpeta;
            // en cuanto una ya se sabe que no, las de encima tampoco
            while d != NADA && std::mem::replace(&mut nube[d as usize], false) {
                d = self.carpeta(d).padre;
            }
        }
        nube
    }

    // ---------- canciones ----------

    pub fn len(&self) -> usize {
        self.canciones.len()
    }

    pub fn is_empty(&self) -> bool {
        self.canciones.is_empty()
    }

    /// La canción de esa ruta, sin mirar mayúsculas.
    pub fn buscar(&self, ruta: &str) -> Option<u32> {
        let suyo = nombre(ruta);
        self.por_ruta.buscar(Resumen::INICIO.con(ruta), |id| {
            self.canciones.get(id as usize).is_some_and(|c| iguales(self.textos.ver(c.archivo), suyo)) && iguales(&self.ruta(id), ruta)
        })
    }

    /// Las que siguen en la biblioteca, en el orden de las rutas.
    pub fn resolver<'a>(&self, rutas: impl IntoIterator<Item = &'a str>) -> Vec<u32> {
        rutas.into_iter().filter_map(|r| self.buscar(r)).collect()
    }

    pub fn cancion(&self, id: u32) -> &Cancion {
        const NADIE: &Cancion = &Cancion {
            tam: 0, modificada: 0, creada: 0, carpeta: 0, archivo: 0, titulo: 0, artista: 0, album: 0, artista_album: 0, genero: 0, de_artista: 0,
            principal: 0, pista: 0, disco: 0, ano: 0, ms: 0, ganancia: f32::NAN, ganancia_album: f32::NAN, pico: f32::NAN, pico_album: f32::NAN,
            bpm_etiqueta: 0, bpm_red: 0, bpm_calculado: 0, marcas: 0,
        };
        self.canciones.get(id as usize).unwrap_or(NADIE)
    }

    pub fn ruta(&self, id: u32) -> String {
        let Some(c) = self.canciones.get(id as usize) else { return String::new() };
        let mut s = String::with_capacity(160);
        self.ruta_carpeta_en(c.carpeta, &mut s);
        if !s.ends_with('\\') {
            s.push('\\');
        }
        s.push_str(self.textos.ver(c.archivo));
        s
    }

    /// Para abrirla: vale también con rutas larguísimas y nombres que no son Unicode válido.
    pub fn camino(&self, id: u32) -> PathBuf {
        if self.raros.is_empty() {
            return del_disco(&self.ruta(id));
        }
        let c = self.cancion(id);
        let mut p = self.camino_carpeta(c.carpeta);
        match self.raros.get(&(c.carpeta, c.archivo)) {
            Some(n) => p.push(n),
            None => p.push(self.textos.ver(c.archivo)),
        }
        p
    }

    pub fn camino_carpeta(&self, id: u32) -> PathBuf {
        let c = self.carpeta(id);
        if id == TODA || id as usize >= self.carpetas.len() || c.padre == TODA {
            return del_disco(&self.ruta_carpeta(id));
        }
        let mut p = self.camino_carpeta(c.padre);
        match self.raros.get(&(c.padre, c.nombre)) {
            Some(n) => p.push(n),
            None => p.push(self.textos.ver(c.nombre)),
        }
        p
    }

    /// Lo que queda de su ruta dentro de su carpeta de música.
    pub fn relativa(&self, id: u32) -> String {
        let r = self.ruta_carpeta(self.raiz_de(self.cancion(id).carpeta));
        self.ruta(id).get(r.len()..).unwrap_or("").trim_start_matches('\\').to_string()
    }

    /// El nombre del archivo sin extensión.
    pub fn nombre_archivo(&self, id: u32) -> &str {
        sin_extension(self.textos.ver(self.cancion(id).archivo))
    }

    /// El título que se enseña: el de las etiquetas o, si su carpeta lo pide así, el nombre del archivo.
    pub fn titulo(&self, id: u32) -> &str {
        let c = self.cancion(id);
        if c.es(marca::NOMBRE_ARCHIVO) { self.nombre_archivo(id) } else { self.textos.ver(c.titulo) }
    }

    pub fn artista(&self, id: u32) -> &str {
        self.textos.ver(self.cancion(id).artista)
    }

    pub fn album(&self, id: u32) -> &str {
        self.textos.ver(self.cancion(id).album)
    }

    pub fn genero(&self, id: u32) -> &str {
        self.textos.ver(self.cancion(id).genero)
    }

    pub fn formato(&self, id: u32) -> String {
        crate::rutas::extension(self.textos.ver(self.cancion(id).archivo)).trim_start_matches('.').chars().map(crate::texto::mayuscula).collect()
    }

    /// Su carpeta de primer nivel, dentro de su carpeta de música (`None` si está suelta en ella).
    pub fn primer_nivel(&self, id: u32) -> Option<u32> {
        let mut d = self.cancion(id).carpeta;
        if d == TODA || self.es_raiz(d) {
            return None;
        }
        while !self.es_raiz(self.carpeta(d).padre) {
            d = self.carpeta(d).padre;
        }
        Some(d)
    }

    /// Cambia cada vez que cambian las canciones, sus etiquetas o el modo de título: lo calculado con otra versión ya no vale.
    pub fn version(&self) -> u32 {
        self.version
    }

    fn tocar(&mut self) {
        self.version = VERSIONES.fetch_add(1, Relaxed);
    }

    /// Pone en una canción lo que dicen sus etiquetas (lo que no digan se queda como estaba).
    pub fn aplicar(&mut self, id: u32, m: &Meta) {
        if self.apuntar(id, m) {
            self.derivar(id);
            self.tocar();
        }
    }

    fn apuntar(&mut self, id: u32, m: &Meta) -> bool {
        let Some(c) = self.canciones.get_mut(id as usize) else { return false };
        let t = &mut self.textos;
        let limpio = |s: &Option<String>| s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
        let (titulo, artista, album) = (limpio(&m.titulo), limpio(&m.artista), limpio(&m.album));
        c.poner(marca::SIN_TITULO, titulo.is_none());
        c.poner(marca::SIN_ARTISTA, artista.is_none());
        c.poner(marca::SIN_ALBUM, album.is_none());
        c.poner(marca::SIN_PISTA, m.pista == 0);
        c.poner(marca::ILEGIBLE, m.ms == 0 && titulo.is_none() && artista.is_none() && album.is_none());
        if let Some(x) = titulo {
            c.titulo = t.poner(&x);
        }
        if let Some(x) = artista {
            c.artista = t.poner(&x);
        }
        if let Some(x) = album {
            c.album = t.poner(&x);
        }
        if m.pista > 0 {
            c.pista = m.pista;
        }
        if m.ms > 0 {
            c.ms = m.ms.min(u32::MAX as i64) as u32;
        }
        c.artista_album = t.poner(m.artista_album.as_deref().unwrap_or("").trim());
        c.genero = t.poner(m.genero.as_deref().unwrap_or("").trim());
        c.disco = m.disco;
        c.ano = m.ano;
        let f = |v: Option<f64>| v.map_or(f32::NAN, |v| v as f32);
        (c.ganancia, c.ganancia_album, c.pico, c.pico_album) = (f(m.ganancia), f(m.ganancia_album), f(m.pico), f(m.pico_album));
        c.bpm_etiqueta = m.bpm.min(u16::MAX as u32) as u16;
        c.poner(marca::CON_ETIQUETAS, true);
        c.poner(marca::ACTUAL, m.version >= VERSION);
        // leída con una versión anterior: se usa ya, y se vuelve a leer en segundo plano para completar lo nuevo
        c.poner(marca::LEIDA, m.leida_del_todo());
        true
    }

    /// Lo que sale de sus textos: artista principal, a quién pertenece y si es de un recopilatorio.
    fn derivar(&mut self, id: u32) {
        let c = &mut self.canciones[id as usize];
        let t = &mut self.textos;
        let varios = es_varios(t.ver(c.artista_album));
        c.poner(marca::RECOPILATORIO, varios);
        let p = principal(t.ver(c.artista));
        c.principal = if p.len() == t.ver(c.artista).len() {
            c.artista
        } else {
            let p = p.to_string();
            t.poner(&p)
        };
        c.de_artista = if c.artista_album != 0 && !varios { c.artista_album } else { c.principal };
    }

    /// Vuelve a decidir qué canciones enseñan el nombre del archivo: el ajuste general y las excepciones por carpeta (manda la
    /// más cercana hacia arriba).
    pub fn aplicar_nombres(&mut self, general: bool, excepciones: &HashMap<String, bool>) {
        let e: HashMap<String, bool> = excepciones.iter().map(|(k, v)| (clave(k), *v)).collect();
        // las de encima van siempre delante
        let mut modo = vec![general; self.carpetas.len()];
        if !e.is_empty() {
            for id in 1..self.carpetas.len() {
                let ruta = self.ruta_carpeta(id as u32);
                let c = &self.carpetas[id];
                modo[id] = if c.padre == TODA { usa_nombres(&ruta, general, &e) } else { e.get(&clave(&ruta)).copied().unwrap_or(modo[c.padre as usize]) };
            }
        }
        let mut cambio = false;
        for c in &mut self.canciones {
            let si = modo[c.carpeta as usize];
            cambio |= si != c.es(marca::NOMBRE_ARCHIVO);
            c.poner(marca::NOMBRE_ARCHIVO, si);
        }
        if cambio {
            self.tocar();
        }
    }

    /// Marca las favoritas (y desmarca las demás).
    pub fn aplicar_favoritas<'a>(&mut self, rutas: impl IntoIterator<Item = &'a str>) {
        let si = self.resolver(rutas);
        for c in &mut self.canciones {
            c.poner(marca::FAVORITA, false);
        }
        for id in si {
            self.canciones[id as usize].poner(marca::FAVORITA, true);
        }
    }

    /// Nombres y conexión de las carpetas en línea, que se pueden cambiar sin reescanear.
    pub fn actualizar_en_linea(&mut self, linea: &dyn EnLinea) {
        for id in self.hijas(TODA).to_vec() {
            if !self.carpeta(id).en_linea {
                continue;
            }
            let ruta = self.ruta_carpeta(id);
            if let Some(n) = linea.nombre_raiz(&ruta) {
                let n = self.textos.poner(&n);
                self.nombres_en_linea.insert(id, n);
            }
            self.carpetas[id as usize].conectada = linea.conectada(&ruta);
        }
    }

    /// Memoria que ocupa, en bytes (sin contar la tabla de nombres raros).
    pub fn bytes(&self) -> usize {
        self.textos.bytes()
            + self.canciones.capacity() * size_of::<Cancion>()
            + self.carpetas.iter().map(|c| size_of::<Carpeta>() + c.hijas.capacity() * 4).sum::<usize>()
            + (self.por_carpeta.capacity() + self.por_ruta.0.capacity() + self.rutas_carpeta.0.capacity()) * 4
    }
}

/// ¿Usa nombres de archivo esta carpeta? Manda la más cercana hacia arriba con ajuste propio. `excepciones`, por [`clave`].
fn usa_nombres(ruta: &str, general: bool, excepciones: &HashMap<String, bool>) -> bool {
    let mut dir = Some(ruta);
    while let Some(d) = dir.filter(|d| !d.is_empty()) {
        if let Some(si) = excepciones.get(&clave(d)) {
            return *si;
        }
        dir = padre(d);
    }
    general
}

// ======================================================================
// Montarla con lo recorrido
// ======================================================================

/// Cuánto se espera, como mucho, a leer las etiquetas de lo recién llegado antes de enseñar la biblioteca.
const LEER_YA: Duration = Duration::from_millis(1500);

/// Ordena lo recorrido, le pone las etiquetas guardadas y lo compara con lo de antes.
///
/// Las canciones que siguen igual conservan lo suyo (BPM, favorita…). Las nuevas o editadas con otro programa se leen aquí
/// mismo si son pocas (`leer`; si no, su página se rehacía sin ellas y la canción desaparecía de su álbum): las demás, después,
/// con las etiquetas de antes mientras tanto.
pub fn montar(
    r: Recorrido,
    antes: Option<&Biblioteca>,
    cache: &CacheEtiquetas,
    linea: &dyn EnLinea,
    leer: &mut dyn FnMut(&std::path::Path) -> Option<Meta>,
) -> Carga {
    let mut b = Biblioteca::default();
    let Recorrido { raices, textos, carpetas, archivos, raros } = r;
    b.textos = textos;
    b.raices = raices;

    // --- carpetas: solo las que tienen música (y las de música, aunque estén vacías)
    let mut total = vec![0u32; carpetas.len()];
    for a in &archivos {
        total[a.carpeta as usize] += 1;
    }
    let propias = total.clone();
    // cada una va detrás de la suya, así que de atrás adelante se suma todo de una pasada
    for i in (0..carpetas.len()).rev() {
        if carpetas[i].padre != NADA {
            total[carpetas[i].padre as usize] += total[i];
        }
    }
    let mut numero = vec![NADA; carpetas.len()];
    for (i, c) in carpetas.iter().enumerate() {
        if total[i] == 0 && c.padre != NADA {
            continue;
        }
        let id = b.carpetas.len() as u32;
        numero[i] = id;
        let madre = if c.padre == NADA { TODA } else { numero[c.padre as usize] };
        b.carpetas[madre as usize].hijas.push(id);
        b.carpetas.push(Carpeta { padre: madre, nombre: c.nombre, de_album: id, total: total[i], propias: (0, 0), hijas: Vec::new(), en_linea: c.en_linea, conectada: true });
    }
    b.carpetas[0].total = archivos.len() as u32;
    b.raros = raros.into_iter().filter(|((c, _), _)| numero[*c as usize] != NADA).map(|((c, t), n)| ((numero[c as usize], t), n)).collect();

    // --- orden: por carpeta (comparando la ruta entera) y, dentro, por nombre de archivo
    let mut desde = vec![0u32; b.carpetas.len() + 1];
    for (i, n) in propias.iter().enumerate() {
        if numero[i] != NADA {
            desde[numero[i] as usize + 1] = *n;
        }
    }
    for i in 1..desde.len() {
        desde[i] += desde[i - 1];
    }
    let mut hueco = desde.clone();
    let mut sueltos = vec![0u32; archivos.len()];
    for (i, a) in archivos.iter().enumerate() {
        let h = &mut hueco[numero[a.carpeta as usize] as usize];
        sueltos[*h as usize] = i as u32;
        *h += 1;
    }
    drop(hueco);
    let mut con: Vec<u32> = (1..b.carpetas.len() as u32).filter(|d| desde[*d as usize] < desde[*d as usize + 1]).collect();
    {
        let raiz: Vec<u32> = con.iter().map(|d| b.raiz_de(*d)).collect();
        let rutas: Vec<String> = con.iter().map(|d| b.ruta_carpeta(*d)).collect();
        let anchas = Anchas::nuevas(rutas.iter().map(String::as_str));
        let mut orden: Vec<u32> = (0..con.len() as u32).collect();
        let mut cmp = |x: &u32, y: &u32| {
            let (x, y) = (*x as usize, *y as usize);
            raiz[x].cmp(&raiz[y]).then_with(|| anchas.comparar(x, y))
        };
        ordenar(&mut orden, &mut cmp);
        // las que para el Explorador son la misma se mezclan por nombre: van juntas, con la marca en el bit alto
        const SIGUE: u32 = 1 << 31;
        con = orden.iter().enumerate().map(|(i, o)| con[*o as usize] | if i > 0 && cmp(&orden[i - 1], o) == Ordering::Equal { SIGUE } else { 0 }).collect();
        let mut en_orden = Vec::with_capacity(archivos.len());
        let mut i = 0;
        while i < con.len() {
            let ini = en_orden.len();
            loop {
                let d = (con[i] & !SIGUE) as usize;
                en_orden.extend_from_slice(&sueltos[desde[d] as usize..desde[d + 1] as usize]);
                i += 1;
                if con.get(i).is_none_or(|c| c & SIGUE == 0) {
                    break;
                }
            }
            let grupo = &mut en_orden[ini..];
            let anchas = Anchas::nuevas(grupo.iter().map(|a| b.textos.ver(archivos[*a as usize].nombre)));
            let mut o: Vec<(u32, u32)> = grupo.iter().enumerate().map(|(k, a)| (k as u32, *a)).collect();
            ordenar(&mut o, &mut |x, y| anchas.comparar(x.0 as usize, y.0 as usize));
            grupo.iter_mut().zip(o).for_each(|(g, x)| *g = x.1);
        }
        sueltos = en_orden;
    }

    // --- ¿es lo mismo que ya había?
    let mut ahora = vec![NADA; antes.map_or(0, |v| v.canciones.len())];
    let mut viejas = vec![NADA; archivos.len()];
    if let Some(v) = antes {
        // misma carpeta, con sus mismas mayúsculas: renombrar «cancion.mp3» a «Canción.mp3» también es un cambio
        let misma: Vec<u32> = (0..b.carpetas.len() as u32)
            .map(|d| {
                let ruta = b.ruta_carpeta(d);
                v.buscar_carpeta(&ruta).filter(|o| v.ruta_carpeta(*o) == ruta).unwrap_or(NADA)
            })
            .collect();
        let igual = |o: u32, a: &ArchivoVisto| {
            v.canciones.get(o as usize).is_some_and(|c| {
                c.tam == a.tam && c.modificada == a.modificada && c.carpeta == misma[numero[a.carpeta as usize] as usize]
                    && v.textos.ver(c.archivo) == b.textos.ver(a.nombre)
            })
        };
        let presentes = |x: &Biblioteca| x.presentes().iter().map(|p| clave(&x.ruta_carpeta(*p))).collect::<Vec<_>>();
        let raices = |x: &Biblioteca| x.raices.iter().map(|p| clave(p)).collect::<Vec<_>>();
        if v.canciones.len() == archivos.len()
            && raices(v) == raices(&b)
            && presentes(v) == presentes(&b)
            && sueltos.iter().enumerate().all(|(i, a)| igual(i as u32, &archivos[*a as usize]))
        {
            let nube = sueltos.iter().enumerate().map(|(i, a)| (i as u32, archivos[*a as usize].nube)).filter(|(i, n)| v.cancion(*i).es(marca::NUBE) != *n);
            return Carga::Igual { nube: nube.collect() };
        }
        let mut sigue = 0; // casi siempre es la siguiente a la anterior: así no hay que buscarla por su ruta
        for (i, a) in sueltos.iter().enumerate() {
            let a = &archivos[*a as usize];
            let o = if igual(sigue, a) { sigue } else {
                let d = b.ruta_carpeta(numero[a.carpeta as usize]);
                v.buscar(&unir(&d, b.textos.ver(a.nombre))).unwrap_or(NADA)
            };
            if o != NADA {
                viejas[i] = o;
                ahora[o as usize] = i as u32;
                sigue = o + 1;
            }
        }
    }

    // --- las canciones, con lo que ya se sabía de ellas
    b.textos.poner("Varios artistas");

    b.canciones.reserve_exact(archivos.len());
    let mut faltan = 0;
    for (i, a) in sueltos.iter().enumerate() {
        let a = &archivos[*a as usize];
        let carpeta = numero[a.carpeta as usize];
        let mut c = Cancion { tam: a.tam, modificada: a.modificada, creada: a.creada, carpeta, archivo: a.nombre, ..Default::default() };
        let vieja = antes.and_then(|v| v.canciones.get(viejas[i] as usize).map(|c| (v, c)));
        if let Some((v, x)) = vieja {
            let mismo = x.tam == a.tam && x.modificada == a.modificada && v.textos.ver(x.archivo) == b.textos.ver(a.nombre);
            if mismo {
                c = Cancion { carpeta, archivo: a.nombre, creada: a.creada, ..*x };
                for t in [&mut c.titulo, &mut c.artista, &mut c.album, &mut c.artista_album, &mut c.genero, &mut c.de_artista, &mut c.principal] {
                    *t = b.textos.poner(v.textos.ver(*t));
                }
            }
        }
        c.poner(marca::NUBE, a.nube);
        c.poner(marca::EN_LINEA, b.carpeta(carpeta).en_linea);
        faltan += !c.es(marca::CON_ETIQUETAS) as usize;
        b.canciones.push(c);
    }
    drop(archivos);
    b.indexar();

    // --- las etiquetas guardadas de las que faltan
    if faltan > 0 {
        let puesta = std::cell::RefCell::new(&mut b);
        cache.recorrer(
            |ruta| {
                let b = puesta.borrow();
                b.buscar(ruta).filter(|id| !b.cancion(*id).es(marca::CON_ETIQUETAS))
            },
            |id, m| {
                let mut b = puesta.borrow_mut();
                let c = b.cancion(id);
                if c.tam as i64 == m.tam && c.modificada == m.modificada {
                    b.apuntar(id, m);
                }
            },
        );
    }

    // --- y, si tampoco, las de antes de cambiar el archivo, o lo que se deduce de la ruta
    let mut queda = LEER_YA;
    for i in 0..b.canciones.len() {
        let id = i as u32;
        if !b.canciones[i].es(marca::CON_ETIQUETAS) {
            if let Some((v, x)) = antes.and_then(|v| v.canciones.get(viejas[i] as usize).map(|c| (v, c))) {
                b.copiar_etiquetas(id, v, x);
            }
            let c = b.canciones[i];
            // la primera vez no: serían todas
            if antes.is_some_and(|v| !v.is_empty()) && !c.es(marca::NUBE | marca::EN_LINEA) && !queda.is_zero() {
                let t = Instant::now();
                if let Some(m) = leer(&b.camino(id)) {
                    b.deducir(id);
                    b.apuntar(id, &m);
                    cache.poner(&b.ruta(id), c.tam, c.modificada, m);
                }
                queda = queda.saturating_sub(t.elapsed());
            }
        }
        b.deducir(id);
        b.derivar(id);
    }
    b.actualizar_en_linea(linea);
    b.textos.ajustar();
    Carga::Nueva { biblioteca: Box::new(b), ahora }
}

impl Biblioteca {
    fn indexar(&mut self) {
        // hijas por nombre, como el Explorador; las carpetas de música, en el orden en que se pusieron
        for d in 1..self.carpetas.len() {
            let mut h = std::mem::take(&mut self.carpetas[d].hijas);
            if h.len() > 1 {
                let anchas = Anchas::nuevas(h.iter().map(|x| self.nombre_carpeta(*x)));
                let mut o: Vec<(u32, u32)> = h.iter().enumerate().map(|(i, x)| (i as u32, *x)).collect();
                ordenar(&mut o, &mut |x, y| anchas.comparar(x.0 as usize, y.0 as usize));
                h = o.into_iter().map(|x| x.1).collect();
            }
            h.shrink_to_fit();
            self.carpetas[d].hijas = h;
        }

        // canciones de cada carpeta
        let mut n = vec![0u32; self.carpetas.len() + 1];
        for c in &self.canciones {
            n[c.carpeta as usize + 1] += 1;
        }
        for i in 1..n.len() {
            n[i] += n[i - 1];
        }
        for (i, c) in self.carpetas.iter_mut().enumerate() {
            c.propias = (n[i], n[i + 1]);
        }
        self.por_carpeta = vec![0; self.canciones.len()];
        for (i, c) in self.canciones.iter().enumerate() {
            let h = &mut n[c.carpeta as usize];
            self.por_carpeta[*h as usize] = i as u32;
            *h += 1;
        }

        // por ruta
        let mut resumen = vec![Resumen::INICIO; self.carpetas.len()];
        let mut idx = Indice::nuevo(self.carpetas.len());
        for id in 1..self.carpetas.len() {
            let c = &self.carpetas[id];
            let s = self.textos.ver(c.nombre);
            resumen[id] = if c.padre == TODA { Resumen::INICIO.con(s) } else { self.sigue(resumen[c.padre as usize], c.padre).con(s) };
            idx.poner(resumen[id], id as u32, |_| false);
        }
        self.rutas_carpeta = idx;
        let mut idx = Indice::nuevo(self.canciones.len());
        for (i, c) in self.canciones.iter().enumerate() {
            let h = self.sigue(resumen[c.carpeta as usize], c.carpeta).con(self.textos.ver(c.archivo));
            idx.poner(h, i as u32, |o| {
                let o = &self.canciones[o as usize];
                iguales(self.textos.ver(o.archivo), self.textos.ver(c.archivo)) && iguales(&self.ruta_carpeta(o.carpeta), &self.ruta_carpeta(c.carpeta))
            });
        }
        self.por_ruta = idx;

        // carpetas de disco: sus álbumes son de la de encima
        for id in 1..self.carpetas.len() {
            if !carpeta_de_disco(self.nombre_carpeta(id as u32)) {
                continue;
            }
            let c = &self.carpetas[id];
            let arriba = if c.padre != TODA {
                c.padre
            } else {
                // la carpeta de música entera es un disco: la de encima no está en la biblioteca
                let Some(p) = padre(self.textos.ver(c.nombre)).filter(|p| !p.is_empty()) else { continue };
                let p = p.to_string();
                let i = self.fuera.iter().position(|f| iguales(f, &p)).unwrap_or_else(|| {
                    self.fuera.push(p);
                    self.fuera.len() - 1
                });
                (self.carpetas.len() + i) as u32
            };
            self.carpetas[id].de_album = arriba;
        }
    }

    /// La barra de detrás de una carpeta (la raíz de un disco ya la lleva).
    fn sigue(&self, h: Resumen, carpeta: u32) -> Resumen {
        let c = self.carpeta(carpeta);
        if c.padre == TODA && self.textos.ver(c.nombre).ends_with('\\') { h } else { h.con("\\") }
    }

    fn copiar_etiquetas(&mut self, id: u32, v: &Biblioteca, x: &Cancion) {
        let mut t = |i: IdTexto| self.textos.poner(v.textos.ver(i));
        let (titulo, artista, album, artista_album, genero) = (t(x.titulo), t(x.artista), t(x.album), t(x.artista_album), t(x.genero));
        let c = &mut self.canciones[id as usize];
        *c = Cancion {
            titulo, artista, album, artista_album, genero,
            pista: x.pista, disco: x.disco, ano: x.ano, ms: x.ms,
            ganancia: x.ganancia, ganancia_album: x.ganancia_album, pico: x.pico, pico_album: x.pico_album,
            bpm_etiqueta: x.bpm_etiqueta,
            ..*c
        };
    }

    /// Título, artista, álbum y pista sacados de la ruta, para lo que no digan las etiquetas.
    fn deducir(&mut self, id: u32) {
        let c = self.canciones[id as usize];
        if c.titulo == 0 || c.pista == 0 {
            let mut n = sin_extension(self.textos.ver(c.archivo));
            let mut pista = 0;
            if let Some((num, largo)) = prefijo_pista(n).filter(|(_, l)| *l < n.len()) {
                pista = num.unwrap_or(0);
                n = n.get(largo..).unwrap_or(n);
            }
            if c.pista == 0 {
                self.canciones[id as usize].pista = pista;
            }
            if c.titulo == 0 {
                let n = n.trim().to_string();
                self.canciones[id as usize].titulo = self.textos.poner(&n);
            }
        }
        if c.artista == 0 {
            let a = self.primer_nivel(id).map(|d| self.carpeta(d).nombre).unwrap_or_else(|| self.textos.poner("Artista desconocido"));
            self.canciones[id as usize].artista = a;
        }
        if c.album == 0 {
            let a = if self.es_raiz(c.carpeta) { self.textos.poner("Música") } else { self.carpeta(c.carpeta).nombre };
            self.canciones[id as usize].album = a;
        }
    }

    /// Texto «Varios artistas», para los álbumes recopilatorios.
    pub(crate) fn varios(&self) -> IdTexto {
        self.textos.buscar("Varios artistas").unwrap_or(0)
    }
}

/// Dónde está una carpeta: su carpeta de música y el camino hasta ella («Música / Rock / Disco»).
pub fn donde_esta(ruta: &str, raices: &[String], linea: &dyn EnLinea) -> String {
    let madre = padre(ruta).unwrap_or(ruta);
    let Some(raiz) = raices.iter().filter(|r| iguales(r, madre) || dentro(madre, r)).max_by_key(|r| r.len()) else { return madre.to_string() };
    let n = linea.nombre_raiz(raiz).unwrap_or_else(|| match nombre(raiz) {
        "" => raiz.trim_end_matches('\\').to_string(),
        n => n.to_string(),
    });
    match tras_inicio(madre, raiz).map(|r| r.trim_start_matches('\\')).filter(|r| !r.is_empty()) {
        Some(r) => format!("{n} / {}", r.replace('\\', " / ")),
        None => n,
    }
}
