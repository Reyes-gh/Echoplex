//! Carátulas para Discord sin subir nada: se buscan en internet por artista y álbum (Deezer y, si no, iTunes; los dos
//! gratis y sin claves). Solo vale una coincidencia exacta del título (sin contar «Deluxe», «Remastered», «Explicit»…) y del
//! artista: mejor el logo que la carátula de otra edición. Lo encontrado (y lo que no) se guarda en un JSON local.

use crate::NetError;
use crate::cancel::{Cancel, Gate, lock};
use crate::http::Request;
use crate::net::{Net, pause, read_text, write_atomic};
use crate::text::{escape, normalize, strip_brackets};
use crate::time::{self, DAY};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Lo no encontrado se vuelve a buscar pasado este tiempo (puede que lo publiquen).
const RETRY_MISSING: i64 = 14 * DAY;
/// De una en una y con un respiro: los dos servicios limitan las peticiones seguidas.
const MIN_GAP: Duration = Duration::from_millis(300);
const LIMIT: Duration = Duration::from_secs(8);

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Entry {
    artist: String,
    album: String,
    url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    checked: String,
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Entry {
    fn valid(&self) -> bool {
        self.url.is_some() || time::from_iso(&self.checked).is_some_and(|t| time::now() - t < RETRY_MISSING)
    }
}

pub struct OnlineCovers {
    net: Arc<Net>,
    log: Box<dyn Fn(&str) + Send + Sync>,
    cache: Mutex<Option<BTreeMap<String, Entry>>>,
    gate: Gate,
    last: Mutex<Option<Instant>>,
}

/// Lo que se saca de cada resultado: título, artista y dirección de la carátula.
type Candidate<'a> = (Option<&'a str>, Option<&'a str>, Option<String>);

impl OnlineCovers {
    /// `log`: una línea para el registro.
    pub fn new(net: Arc<Net>, log: Box<dyn Fn(&str) + Send + Sync>) -> Self {
        OnlineCovers { net, log, cache: Mutex::default(), gate: Gate::new(1), last: Mutex::default() }
    }

    fn cached(&self, key: &str) -> Option<Option<String>> {
        let mut c = lock(&self.cache);
        let map = c.get_or_insert_with(|| {
            // roto: se empieza de cero
            read_text(&self.net.file("discord-covers-online.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
        });
        map.get(key).filter(|e| e.valid()).map(|e| e.url.clone())
    }

    /// URL de la carátula del álbum (o, en canciones sin álbum, la del sencillo por su título), o `None` si no hay una que
    /// coincida de verdad. Solo falla si se cancela.
    pub fn find(&self, artist: &str, album: &str, title: &str, ct: &Cancel) -> Result<Option<String>, NetError> {
        let (artist, album, title) = (artist.trim(), album.trim(), title.trim());
        if artist.is_empty() || (album.is_empty() && title.is_empty()) {
            return Ok(None);
        }
        let key = if album.is_empty() { format!("{}|#{}", normalize(artist), normalize(title)) } else { format!("{}|{}", normalize(artist), normalize(album)) };
        if let Some(hit) = self.cached(&key) {
            return Ok(hit);
        }
        let _turn = self.gate.enter(ct, None)?;
        if let Some(hit) = self.cached(&key) {
            return Ok(hit);
        }
        let mut failed = false;
        let found = if album.is_empty() {
            self.deezer_track(artist, title, &mut failed, ct).map(|u| u.map(|u| (u, "Deezer")))
        } else {
            match self.deezer_album(artist, album, &mut failed, ct) {
                Ok(None) => self.itunes_album(artist, album, &mut failed, ct).map(|u| u.map(|u| (u, "iTunes"))),
                other => other.map(|u| u.map(|u| (u, "Deezer"))),
            }
        };
        let what = if album.is_empty() { format!("«{title}» de {artist}") } else { format!("«{album}» de {artist}") };
        let found = match found {
            Err(NetError::Cancelled) => return Err(NetError::Cancelled),
            Err(e) => {
                (self.log)(&format!("Error buscando la carátula en internet: {e}"));
                return Ok(None); // sin conexión, etc.: no se guarda, se reintenta la próxima vez
            }
            Ok(None) if failed => {
                (self.log)(&format!("No se pudo consultar la carátula de {what}: se probará otra vez"));
                return Ok(None); // límite o error del servidor: no es un «no la hay»
            }
            Ok(f) => f,
        };
        (self.log)(&match &found {
            Some((_, source)) => format!("Carátula de {what} encontrada en {source}"),
            None => format!("No se encontró en internet la carátula de {what}"),
        });
        let (url, source) = found.map_or((None, None), |(u, s)| (Some(u), Some(s.to_owned())));
        let entry = Entry {
            artist: artist.into(),
            album: if album.is_empty() { title } else { album }.into(),
            url: url.clone(),
            source,
            checked: time::to_iso(time::now()),
            other: Map::new(),
        };
        self.remember(key, entry);
        Ok(url)
    }

    fn remember(&self, key: String, entry: Entry) {
        let json = {
            let mut c = lock(&self.cache);
            let map = c.get_or_insert_default();
            map.insert(key, entry);
            serde_json::to_vec_pretty(map)
        };
        if let Ok(b) = json {
            let _ = write_atomic(&self.net.file("discord-covers-online.json"), &b); // sin guardar: se volverá a buscar
        }
    }

    // ---------- servicios ----------

    fn deezer_album(&self, artist: &str, album: &str, failed: &mut bool, ct: &Cancel) -> Result<Option<String>, NetError> {
        let base = base_title(album);
        // primero la búsqueda por campos; si no da nada que coincida, texto libre
        for query in [format!("artist:\"{artist}\" album:\"{base}\""), format!("{artist} {base}")] {
            let url = format!("{}/search/album?q={}&limit=15", self.net.cfg.sites.deezer, escape(&query));
            let Some(json) = self.json(url, failed, ct)? else { continue };
            let Some(data) = json["data"].as_array() else { continue };
            let list = data.iter().map(|e| (e["title"].as_str(), e["artist"]["name"].as_str(), e["cover_big"].as_str().map(str::to_owned)));
            if let Some(u) = best(list, artist, album) {
                return Ok(Some(u));
            }
        }
        Ok(None)
    }

    fn deezer_track(&self, artist: &str, title: &str, failed: &mut bool, ct: &Cancel) -> Result<Option<String>, NetError> {
        // por canción solo funciona bien el texto libre (la búsqueda por campos «track:» no devuelve nada)
        let url = format!("{}/search/track?q={}&limit=15", self.net.cfg.sites.deezer, escape(&format!("{artist} {}", base_title(title))));
        let Some(json) = self.json(url, failed, ct)? else { return Ok(None) };
        let data = json["data"].as_array().map(Vec::as_slice).unwrap_or_default();
        let list = data.iter().map(|e| (e["title"].as_str(), e["artist"]["name"].as_str(), e["album"]["cover_big"].as_str().map(str::to_owned)));
        Ok(best(list, artist, title))
    }

    fn itunes_album(&self, artist: &str, album: &str, failed: &mut bool, ct: &Cancel) -> Result<Option<String>, NetError> {
        let url = format!("{}/search?term={}&entity=album&limit=15", self.net.cfg.sites.itunes, escape(&format!("{artist} {}", base_title(album))));
        let Some(json) = self.json(url, failed, ct)? else { return Ok(None) };
        let data = json["results"].as_array().map(Vec::as_slice).unwrap_or_default();
        let list = data.iter().map(|e| {
            (e["collectionName"].as_str(), e["artistName"].as_str(), e["artworkUrl100"].as_str().map(|u| u.replace("100x100bb", "512x512bb")))
        });
        Ok(best(list, artist, album))
    }

    fn json(&self, url: String, failed: &mut bool, ct: &Cancel) -> Result<Option<Value>, NetError> {
        let wait = lock(&self.last).map_or(Duration::ZERO, |t| (t + MIN_GAP).saturating_duration_since(Instant::now()));
        if !wait.is_zero() {
            pause(wait, ct, None)?;
        }
        *lock(&self.last) = Some(Instant::now());
        let until = Instant::now() + LIMIT;
        let mut resp = self.net.send(Request::get(url), ct, until)?;
        if resp.ok() {
            let v = resp.json(Some(until))?;
            // Deezer manda sus límites como 200 con «error»
            if v.is_object() && v.get("error").is_none() {
                return Ok(Some(v));
            }
        }
        *failed = true;
        Ok(None)
    }
}

// ---------- coincidencias ----------

/// El mejor candidato que coincida de verdad: mismo título base y mismo artista. A igualdad, el que no lleve versiones
/// especiales (instrumental, karaoke, en directo…) que no estuvieran en lo que se busca.
pub(crate) fn best<'a>(candidates: impl Iterator<Item = Candidate<'a>>, artist: &str, wanted: &str) -> Option<String> {
    let (want_full, want_base, want_artist) = (normalize(wanted), normalize(&base_title(wanted)), normalize(artist));
    let want_extras = extras(&want_full);
    let mut found: Option<(i32, String)> = None;
    for (title, by, url) in candidates {
        let (Some(title), Some(by), Some(url)) = (title, by, url) else { continue };
        if url.len() > 256 || !url.starts_with("https://") || normalize(&base_title(title)) != want_base {
            continue;
        }
        let a = normalize(by);
        if a != want_artist && !a.contains(&want_artist) && !want_artist.contains(&a) {
            continue;
        }
        // versiones especiales que no se pidieron: otra carátula, se descartan
        let full = normalize(title);
        if extras(&full).iter().any(|e| !want_extras.contains(e)) {
            continue;
        }
        let score = if a == want_artist { 2 } else { 1 } + if full == want_full { 2 } else { 0 };
        if found.as_ref().is_none_or(|(s, _)| score > *s) {
            found = Some((score, url));
        }
    }
    found.map(|(_, u)| u)
}

/// Título sin lo que va entre paréntesis o corchetes ni lo de detrás de « - » (ediciones, versiones…).
pub(crate) fn base_title(s: &str) -> String {
    let s = strip_brackets(s, &[("([{", ")]}")], " ");
    let end = s.find(" - ").filter(|&i| i > 0).unwrap_or(s.len());
    s[..end].trim().to_owned()
}

/// Palabras de versión especial que cambian la carátula, en un texto ya normalizado.
pub(crate) fn extras(normalized: &str) -> Vec<&'static str> {
    const SPECIAL: [&str; 21] = [
        "instrumental", "instrumentals", "karaoke", "live", "en vivo", "en directo", "acoustic", "acustico", "remix", "remixes", "remixed",
        "commentary", "8 bit", "lullaby", "tribute", "cover", "covers", "sped up", "slowed", "reverb", "piano",
    ];
    let padded = format!(" {normalized} ");
    SPECIAL.into_iter().filter(|w| padded.contains(&format!(" {w} "))).collect()
}
