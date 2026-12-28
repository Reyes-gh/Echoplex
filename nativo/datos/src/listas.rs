//! Playlists inteligentes (por reglas), la radio, y pasar playlists de y a M3U.

use crate::azar::Azar;
use crate::biblioteca::Biblioteca;
use crate::cancion::marca;
use crate::catalogo::{canciones_de_artista, canciones_de_genero};
use crate::en_linea::EnLinea;
use crate::fechas::{DIA, Fecha, ahora_utc};
use crate::json::Otros;
use crate::rutas::{nombre, normalizar, unir};
use crate::texto::{IdTexto, Textos, clave, iguales, tras_inicio};
use crate::usuario::DatosUsuario;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

/// De dónde salen las canciones, qué cumplen, en qué orden y cuántas. Con los nombres del archivo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Reglas {
    /// `all`, `artist`, `genre` o `folder` (los tres últimos, de [`Self::scope_value`]).
    pub scope: String,
    pub scope_value: Option<String>,
    pub favorites_only: bool,
    /// Sin escuchar en los últimos N días (0 = da igual).
    pub not_played_days: i32,
    /// Escuchadas al menos N veces (0 = da igual).
    pub min_plays: i32,
    /// Añadidas en los últimos N días (0 = da igual).
    pub added_days: i32,
    pub year_from: i32,
    pub year_to: i32,
    /// `plays`, `least`, `recent`, `added`, `random` o `album`.
    pub order: String,
    /// Como mucho N canciones (0 = todas).
    pub limit: i32,
    #[serde(flatten, with = "crate::json::otros")]
    pub otros: Otros,
}

impl Default for Reglas {
    fn default() -> Self {
        Self {
            scope: "all".into(), scope_value: None, favorites_only: false, not_played_days: 0, min_plays: 0, added_days: 0, year_from: 0,
            year_to: 0, order: "plays".into(), limit: 50, otros: None,
        }
    }
}

impl Reglas {
    /// En una frase, para la cabecera de la playlist.
    pub fn describir(&self) -> String {
        let v = self.scope_value.as_deref().unwrap_or("");
        let mut p = vec![match self.scope.as_str() {
            "artist" => format!("de {v}"),
            "genre" => format!("del género {v}"),
            "folder" => format!("de la carpeta {}", nombre(v)),
            _ => "de toda tu música".into(),
        }];
        if self.favorites_only {
            p.push("favoritas".into());
        }
        if self.not_played_days > 0 {
            p.push(format!("sin escuchar en {} días", self.not_played_days));
        }
        if self.min_plays > 0 {
            p.push(format!("escuchadas {}+ veces", self.min_plays));
        }
        if self.added_days > 0 {
            p.push(format!("añadidas en los últimos {} días", self.added_days));
        }
        match (self.year_from, self.year_to) {
            (d @ 1.., h @ 1..) => p.push(format!("de {d} a {h}")),
            (d @ 1.., _) => p.push(format!("desde {d}")),
            (_, h @ 1..) => p.push(format!("hasta {h}")),
            _ => {}
        }
        p.push(match self.order.as_str() {
            "least" => "las menos escuchadas primero",
            "recent" => "las últimas escuchadas primero",
            "added" => "las más nuevas primero",
            "random" => "en orden aleatorio",
            "album" => "por artista y álbum",
            _ => "las más escuchadas primero",
        }.into());
        if self.limit > 0 {
            p.push(format!("hasta {}", self.limit));
        }
        p.join(" · ")
    }

    fn valor(&self) -> Option<&str> {
        self.scope_value.as_deref().filter(|v| !v.is_empty())
    }

    /// Su carpeta no está ahora mismo (el disco desconectado, o renombrada): la playlist se queda como estaba.
    pub fn sin_carpeta(&self, b: &Biblioteca) -> bool {
        self.scope == "folder" && self.valor().is_some_and(|f| b.buscar_carpeta(f).is_none())
    }

    /// Las canciones que cumplen las reglas, en su orden y hasta su límite.
    pub fn canciones(&self, b: &Biblioteca, u: &DatosUsuario, azar: &mut Azar) -> Vec<u32> {
        self.hasta(self.limit, b, u, azar)
    }

    fn hasta(&self, limite: i32, b: &Biblioteca, u: &DatosUsuario, azar: &mut Azar) -> Vec<u32> {
        if self.sin_carpeta(b) {
            return Vec::new();
        }
        let mut v = match (self.scope.as_str(), self.valor()) {
            ("artist", Some(a)) => canciones_de_artista(b, a),
            ("genre", Some(g)) => canciones_de_genero(b, g),
            ("folder", Some(f)) => b.buscar_carpeta(f).map(|c| b.canciones_bajo(c)).unwrap_or_default(),
            _ => (0..b.len() as u32).collect(),
        };
        // solo si hace falta: buscar la canción de cada escucha cuesta
        let oidas = if self.not_played_days > 0 || self.min_plays > 0 || !matches!(self.order.as_str(), "added" | "random" | "album") {
            u.por_cancion(b)
        } else {
            HashMap::new()
        };
        let veces = |i: &u32| oidas.get(i).map_or(0, |e| e.veces);
        let ahora = Fecha::ahora();
        if self.favorites_only {
            let f: HashSet<u32> = b.resolver(u.favoritas()).into_iter().collect();
            v.retain(|i| f.contains(i));
        }
        if self.not_played_days > 0 {
            let desde = ahora.mas_dias(-(self.not_played_days as i64)).ticks();
            v.retain(|i| oidas.get(i).is_none_or(|e| e.ultima.ticks() < desde));
        }
        if self.min_plays > 0 {
            v.retain(|i| veces(i) >= self.min_plays);
        }
        if self.added_days > 0 {
            let desde = ahora_utc() - self.added_days as i64 * DIA;
            v.retain(|i| b.cancion(*i).creada >= desde);
        }
        if self.year_from > 0 {
            v.retain(|i| b.cancion(*i).ano >= self.year_from as u32);
        }
        if self.year_to > 0 {
            v.retain(|i| (1..=self.year_to as u32).contains(&b.cancion(*i).ano));
        }
        match self.order.as_str() {
            "least" => v.sort_by_key(veces),
            "recent" => v.sort_by_key(|i| Reverse(oidas.get(i).map_or(0, |e| e.ultima.ticks()))),
            "added" => v.sort_by_key(|i| Reverse(b.cancion(*i).creada)),
            "random" => azar.elegir(&mut v, if limite > 0 { limite as usize } else { usize::MAX }),
            "album" => {
                let puesto = Puestos::nuevos(v.iter().flat_map(|i| [b.cancion(*i).de_artista, b.cancion(*i).album]), &b.textos);
                v.sort_by_key(|i| {
                    let c = b.cancion(*i);
                    (puesto.de(c.de_artista), c.ano, puesto.de(c.album), c.disco, c.pista)
                });
            }
            _ => v.sort_by_key(|i| Reverse(veces(i))),
        }
        if limite > 0 {
            v.truncate(limite as usize);
        }
        v
    }
}

/// El puesto de cada texto en el orden del Explorador: se comparan una vez y luego se ordena por números.
pub(crate) struct Puestos(HashMap<IdTexto, u32>);

impl Puestos {
    pub fn nuevos(ids: impl Iterator<Item = IdTexto>, textos: &Textos) -> Self {
        let mut v: Vec<u32> = ids.collect();
        v.sort_unstable();
        v.dedup();
        let anchas = crate::texto::Anchas::nuevas(v.iter().map(|i| textos.ver(*i)));
        let mut o: Vec<u32> = (0..v.len() as u32).collect();
        let mut cmp = |x: &u32, y: &u32| anchas.comparar(*x as usize, *y as usize);
        crate::texto::ordenar(&mut o, &mut cmp);
        let mut puesto = 0;
        let mut m = HashMap::with_capacity(v.len());
        for (i, x) in o.iter().enumerate() {
            if i > 0 && cmp(&o[i - 1], x).is_ne() {
                puesto = i as u32;
            }
            m.insert(v[*x as usize], puesto);
        }
        Self(m)
    }

    pub fn de(&self, id: IdTexto) -> u32 {
        self.0.get(&id).copied().unwrap_or(0)
    }
}

/// Rehace una playlist inteligente con lo que dan sus reglas ahora (al abrirla, al sonar, al cambiar la biblioteca). El orden
/// aleatorio no se rebaraja a cada vistazo: solo si alguna ya no cumple las reglas, si faltan, o con reglas nuevas.
/// Da si cambió.
pub fn refrescar(b: &Biblioteca, u: &mut DatosUsuario, id: &str, reglas_nuevas: bool, azar: &mut Azar) -> bool {
    let Some(r) = u.playlist(id).and_then(|p| p.reglas.clone()) else { return false };
    if r.sin_carpeta(b) || b.is_empty() {
        return false;
    }
    if r.order == "random" && !reglas_nuevas {
        let pueden: HashSet<u32> = r.hasta(0, b, u, azar).into_iter().collect();
        let quiere = if r.limit > 0 { pueden.len().min(r.limit as usize) } else { pueden.len() };
        let siguen = u.playlist(id).is_some_and(|p| {
            p.len() == quiere && u.canciones_de(p).all(|c| b.buscar(c).is_some_and(|c| pueden.contains(&c)))
        });
        if siguen {
            return false;
        }
    }
    let rutas: Vec<String> = r.canciones(b, u, azar).into_iter().map(|i| b.ruta(i)).collect();
    u.poner_canciones(id, rutas.iter().map(String::as_str))
}

/// Canciones «parecidas»: del mismo artista, de la misma carpeta principal, favoritas y algo al azar. Ni las de `fuera` ni las 40
/// últimas escuchadas.
pub fn radio(b: &Biblioteca, u: &DatosUsuario, semilla: u32, fuera: &[u32], cuantas: usize, azar: &mut Azar) -> Vec<u32> {
    let mut no: HashSet<u32> = fuera.iter().copied().chain(u.historial().take(40).filter_map(|h| b.buscar(h.0))).collect();
    let mut sale: Vec<u32> = Vec::with_capacity(cuantas);
    let mut coger = |de: Vec<u32>, n: usize, sale: &mut Vec<u32>| {
        let mut v = de;
        v.retain(|i| !no.contains(i));
        azar.elegir(&mut v, n);
        sale.extend(v.into_iter().filter(|i| no.insert(*i)));
    };
    coger(canciones_de_artista(b, b.textos.ver(b.cancion(semilla).principal)), cuantas / 3, &mut sale);
    if let Some(p) = b.primer_nivel(semilla) {
        // C# compara solo el nombre: dos carpetas de música con una «Rock» cada una cuentan como la misma
        let suyo = b.textos.ver(b.carpeta(p).nombre);
        let iguales_a_ella = b.presentes().iter().flat_map(|r| b.hijas(*r)).filter(|h| iguales(b.textos.ver(b.carpeta(**h).nombre), suyo));
        coger(iguales_a_ella.flat_map(|h| b.canciones_bajo(*h)).collect(), cuantas / 3, &mut sale);
    }
    coger(b.resolver(u.favoritas()), cuantas / 6, &mut sale);
    let faltan = cuantas.saturating_sub(sale.len());
    coger((0..b.len() as u32).collect(), faltan, &mut sale);
    azar.elegir(&mut sale, cuantas);
    sale
}

// ---------- M3U ----------

/// Con rutas completas, la duración y el título de cada una, para otro reproductor o el móvil (UTF-8). Las de carpetas en línea van
/// con su dirección web.
pub fn a_m3u(b: &Biblioteca, ids: &[u32], linea: &dyn EnLinea) -> String {
    let mut s = String::from("#EXTM3U\r\n");
    for &i in ids {
        let c = b.cancion(i);
        let seg = if c.ms > 0 { (c.ms / 1000) as i64 } else { -1 };
        let ruta = b.ruta(i);
        let donde = if c.es(marca::EN_LINEA) { linea.url(&ruta).unwrap_or(ruta) } else { ruta };
        s.push_str(&format!("#EXTINF:{seg},{} - {}\r\n{donde}\r\n", b.artista(i), b.titulo(i)));
    }
    s
}

/// Las canciones de un .m3u o .m3u8 (`archivo`: su ruta, para las relativas) y cuántas no se encontraron. Cada ruta se busca en la
/// biblioteca; si no está tal cual, por el nombre del archivo.
pub fn de_m3u(b: &Biblioteca, archivo: &str, bytes: &[u8], linea: &dyn EnLinea) -> (Vec<u32>, usize) {
    // .m3u8 es UTF-8; un .m3u viejo puede venir en la codificación de Windows
    let texto = match std::str::from_utf8(bytes) {
        Ok(t) => t.to_owned(),
        Err(_) => bytes.iter().map(|c| *c as char).collect(),
    };
    let dir = crate::rutas::padre(archivo).unwrap_or("");
    let mut por_nombre: HashMap<String, u32> = HashMap::new();
    let mut por_url: Option<HashMap<String, u32>> = None;
    let mut visto = HashSet::new();
    let (mut sale, mut faltan) = (Vec::new(), 0);
    for l in texto.split('\n') {
        let l = l.trim().trim_start_matches('\u{feff}');
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let local = de_uri(l);
        let l = local.as_deref().unwrap_or(l);
        let mut id = None;
        if !l.contains("://") {
            let suelta = !l.starts_with(['\\', '/']) && l.as_bytes().get(1) != Some(&b':');
            id = b.buscar(&normalizar(&if suelta { unir(dir, l) } else { l.to_owned() }));
        } else if b.presentes().iter().any(|r| b.carpeta(*r).en_linea) {
            let urls = por_url.get_or_insert_with(|| {
                let en_linea = (0..b.len() as u32).filter(|i| b.cancion(*i).es(marca::EN_LINEA));
                let mut m = HashMap::new();
                en_linea.filter_map(|i| Some((linea.url(&b.ruta(i))?, i))).for_each(|(u, i)| { m.entry(u).or_insert(i); });
                m
            });
            id = urls.get(l).copied();
        }
        if id.is_none() {
            if por_nombre.is_empty() {
                for (i, c) in b.canciones.iter().enumerate() {
                    por_nombre.entry(clave(b.textos.ver(c.archivo))).or_insert(i as u32);
                }
            }
            id = por_nombre.get(&clave(nombre(l))).copied();
        }
        match id {
            Some(i) if visto.insert(i) => sale.push(i),
            Some(_) => {}
            None => faltan += 1,
        }
    }
    (sale, faltan)
}

/// `file:///C:/m/a%20b.mp3` → `C:\m\a b.mp3`.
fn de_uri(l: &str) -> Option<String> {
    let r = tras_inicio(l, "file:")?.replace('\\', "/");
    let r = r.strip_prefix("//").unwrap_or(&r);
    let (servidor, camino) = r.split_at(r.find('/').unwrap_or(0));
    let mut b = Vec::with_capacity(camino.len());
    let c = camino.as_bytes();
    let mut i = 0;
    while let Some(&x) = c.get(i) {
        match camino.get(i + 1..i + 3).filter(|_| x == b'%').and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(h) => {
                b.push(h);
                i += 3;
            }
            None => {
                b.push(x);
                i += 1;
            }
        }
    }
    let camino = String::from_utf8_lossy(&b).replace('/', "\\");
    Some(if servidor.is_empty() || iguales(servidor, "localhost") { camino.trim_start_matches('\\').to_owned() } else { format!("\\\\{servidor}{camino}") })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn direcciones() {
        assert_eq!(de_uri("file:///C:/m/a%20b%C3%B1.mp3").as_deref(), Some(r"C:\m\a bñ.mp3"));
        assert_eq!(de_uri("file://nas/m/a.mp3").as_deref(), Some(r"\\nas\m\a.mp3"));
        assert_eq!(de_uri(r"C:\a.mp3"), None);
    }

    #[test]
    fn frase() {
        let r = Reglas { scope: "genre".into(), scope_value: Some("Rock".into()), year_to: 1999, ..Default::default() };
        assert_eq!(r.describir(), "del género Rock · hasta 1999 · las más escuchadas primero · hasta 50");
    }
}
