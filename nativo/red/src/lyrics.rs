//! Letras de LRCLIB (lrclib.net): gratis, sin clave y con tiempos por línea. Solo se usa si el usuario lo activa. Por canción
//! solo se envían artista, título, álbum y duración. Lo encontrado (o que no hay nada) se guarda en la carpeta `lyrics6` de
//! los datos para no volver a preguntar; nunca se escribe en la carpeta de música.

use crate::NetError;
use crate::cancel::{Cancel, lock, spawn, wait_until};
use crate::http::Request;
use crate::net::{Net, read_text, retry_after};
use crate::song::Song;
use crate::text::{escape, hex, is_letter_or_digit, letters, lower, sha1, squeeze, strip_brackets};
use crate::time::{self, DAY};
use crate::url::Url;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const RETRY_NOT_FOUND: i64 = 7 * DAY;
const LIMIT: Duration = Duration::from_secs(12);

/// Peticiones a LRCLIB a la vez como mucho. Medido con 6 canciones (7 peticiones cada una): una detrás de otra, 11,8 s de
/// media por canción; 3 a la vez, 4,5 s y ningún 429 («demasiadas peticiones»), que sí salía con todas a la vez.
const MAX_PARALLEL: usize = 3;

/// Reintentos cuando LRCLIB contesta «saturado» (503: su límite de cargas a la vez es para todos sus usuarios) o 429. Medido
/// con 3 a la vez y un 45 % de respuestas 503: con 1 reintento se perdían 10 de 48 búsquedas; con 3, 1 de 48.
const MAX_RETRIES: u32 = 3;

/// Tolerancia de duración de LRCLIB (su /api/get busca entre duración − 2 y + 2: track_repository.rs).
const DURATION_TOLERANCE: f64 = 2.0;

/// Lo más rápido que se canta, en letras por segundo. En las letras de LRCLIB de los raps más rápidos grabados las líneas
/// rápidas piden 34-44 en todas sus subidas; 74 es la más rápida de una de ellas. Cantando normal no pasa de 15.
const MAX_LETTERS_PER_SECOND: f64 = 74.0;

/// Lo más grande que se baja de la dirección que pone el usuario: la letra más larga no llega a 100 KB.
const MAX_BYTES: usize = 256 << 10;

/// Lo que se tarda en volver a probar una dirección que no ha dado la letra, si no lo pide el usuario.
const RETRY_URL: Duration = Duration::from_secs(5 * 60);

/// La entrada de LRCLIB de la que sale una letra.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: Option<f64>,
}

impl Entry {
    fn of(rec: &Value) -> Option<Self> {
        let text = |k: &str| rec.get(k).and_then(Value::as_str).unwrap_or_default().trim().to_owned();
        Some(Entry { id: rec.get("id")?.as_i64()?, title: text("trackName"), artist: text("artistName"), album: text("albumName"), duration: rec.get("duration").and_then(Value::as_f64) })
    }

    /// Su página en LRCLIB.
    pub fn page(&self) -> String {
        format!("https://lrclib.net/tracks/{}", self.id)
    }
}

/// Resultado de buscar una letra en internet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OnlineLyrics {
    /// Letra (LRC con tiempos si la hay sincronizada; si no, texto plano).
    pub text: Option<Arc<str>>,
    pub instrumental: bool,
    /// Mensaje si no se pudo consultar (sin conexión, servidor caído…); no se guarda en caché.
    pub error: Option<&'static str>,
    /// Alguna búsqueda no respondió: puede haber una letra mejor, así que no se da por definitiva.
    pub partial: bool,
    /// De qué entrada sale (`None`: se guardó antes de que se apuntara; ver [`OnlineLyricsService::identify`]).
    pub entry: Option<Entry>,
}

impl OnlineLyrics {
    fn of(text: impl Into<Arc<str>>) -> Self {
        OnlineLyrics { text: Some(text.into()), ..Default::default() }
    }
    fn from(self, entry: Option<Entry>) -> Self {
        OnlineLyrics { entry, ..self }
    }
}

/// Una búsqueda en curso: quien la necesite espera a que acabe.
type Pending = Arc<(Mutex<Option<OnlineLyrics>>, Condvar)>;

pub struct OnlineLyricsService {
    net: Arc<Net>,
    pending: Mutex<HashMap<String, Pending>>,
    /// Las direcciones que no han dado la letra: cuándo y por qué.
    failed: Mutex<HashMap<String, (Instant, String)>>,
}

pub(crate) fn cache_key(path: &str) -> String {
    let mut h = hex(&sha1(lower(path).as_bytes())).to_ascii_uppercase();
    h.truncate(20);
    h
}

/// Cuándo se escribió, si aún vale; `None` si hay que volver a preguntar.
fn fresh_since(file: &Path) -> Option<i64> {
    let t = time::ticks_of(std::fs::metadata(file).ok()?.modified().ok()?);
    (time::now() - t < RETRY_NOT_FOUND).then_some(t)
}

impl OnlineLyricsService {
    pub fn new(net: Arc<Net>) -> Arc<Self> {
        Arc::new(OnlineLyricsService { net, pending: Mutex::default(), failed: Mutex::default() })
    }

    /// «lyrics6»: las guardadas con la búsqueda de antes (que a veces cogía una con los tiempos mal) se vuelven a buscar; hasta
    /// que haya respuesta se usa la que había en «lyrics5».
    pub fn cache_dir(&self) -> PathBuf {
        self.net.file("lyrics6")
    }

    fn old_file(&self, key: &str) -> PathBuf {
        self.net.file("lyrics5").join(format!("{key}.lrc"))
    }

    fn file(&self, key: &str, ext: &str) -> PathBuf {
        self.cache_dir().join(format!("{key}{ext}"))
    }

    /// La letra de la canción, de la caché o de LRCLIB. Si ya se está buscando (adelantada mientras sonaba la anterior, o
    /// pedida a la vez por el móvil), se espera a esa misma búsqueda en vez de repetirla. Cancelar deja de esperar, pero la
    /// búsqueda acaba y queda guardada.
    pub fn find(self: &Arc<Self>, song: &Song, ct: &Cancel) -> Result<OnlineLyrics, NetError> {
        let key = cache_key(&song.path);
        let task = {
            let mut p = lock(&self.pending);
            match p.get(&key) {
                Some(t) => t.clone(),
                None => {
                    let task: Pending = Arc::default();
                    p.insert(key.clone(), task.clone());
                    drop(p);
                    let (me, song, t, k) = (self.clone(), song.clone(), task.clone(), key.clone());
                    let run = move || {
                        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.find_core(&song, &k))).unwrap_or_default();
                        lock(&me.pending).remove(&k);
                        *lock(&t.0) = Some(found);
                        t.1.notify_all();
                    };
                    if !spawn("letra", run) {
                        lock(&self.pending).remove(&key);
                        return Ok(OnlineLyrics { error: Some("No se pudo conectar con LRCLIB"), ..Default::default() });
                    }
                    task
                }
            }
        };
        let t = task.clone();
        let _wake = ct.on_cancel(move || {
            drop(lock(&t.0));
            t.1.notify_all();
        });
        let mut done = lock(&task.0);
        loop {
            if let Some(r) = &*done {
                return Ok(r.clone());
            }
            if ct.is_cancelled() {
                return Err(NetError::Cancelled);
            }
            done = wait_until(&task.1, done, None).0;
        }
    }

    /// Caché por canción: `.lrc` letra sincronizada (definitiva); `.txt` solo texto y `.none` nada o instrumental, que se
    /// vuelven a consultar pasada una semana por si alguien sube la versión sincronizada; `.part` lo encontrado cuando alguna
    /// búsqueda no respondió, que se enseña pero se vuelve a buscar la próxima vez. Las cachés antiguas guardaban también
    /// texto sin tiempos en `.lrc`: esas se vuelven a buscar. `.json`, de qué entrada de LRCLIB sale.
    fn find_core(&self, song: &Song, key: &str) -> OnlineLyrics {
        let (synced, plain, none, part) = (self.file(key, ".lrc"), self.file(key, ".txt"), self.file(key, ".none"), self.file(key, ".part"));
        let mut stale: Option<String> = None; // letra ya guardada pero no definitiva: se usa si no aparece nada mejor
        let mut stale_partial = false;
        if let Ok(text) = read_text(&synced) {
            if is_synced(&text) {
                return OnlineLyrics::of(text).from(self.entry(key));
            }
            stale = Some(text);
        }
        if let Ok(text) = read_text(&plain) {
            if fresh_since(&plain).is_some() {
                return OnlineLyrics::of(text).from(self.entry(key));
            }
            stale.get_or_insert(text);
        }
        if let Ok(text) = read_text(&part) {
            stale = Some(text); // más reciente que un texto caducado
            stale_partial = true;
        }
        if stale.is_none() && !none.exists() {
            stale = read_text(&self.old_file(key)).ok();
        }
        if stale.is_none() && fresh_since(&none).is_some() {
            let instrumental = read_text(&none).is_ok_and(|t| t.trim() == "instrumental");
            return OnlineLyrics { instrumental, ..Default::default() };
        }
        // sin etiquetas leídas (canción aún en la nube) el título y el artista son provisionales: se espera a tenerlas
        let title = song.title.trim();
        if !song.metadata_loaded || title.is_empty() {
            return stale.map(|s| OnlineLyrics::of(s).from(self.entry(key))).unwrap_or_default();
        }
        let Ok(mut result) = self.lookup(title, song.primary_artist(), song.album.trim(), song.duration) else {
            return stale.map(|s| OnlineLyrics::of(s).from(self.entry(key))).unwrap_or(OnlineLyrics { error: Some("No se pudo conectar con LRCLIB"), ..Default::default() });
        };
        if let (None, Some(s)) = (&result.text, stale) {
            result = OnlineLyrics { partial: result.partial || stale_partial, entry: self.entry(key), ..OnlineLyrics::of(s) };
        }
        // sin caché, se volverá a preguntar la próxima vez
        let _ = self.save(&result, &synced, &plain, &none, &part);
        self.save_entry(key, result.entry.as_ref().filter(|_| result.text.is_some()));
        result
    }

    fn entry(&self, key: &str) -> Option<Entry> {
        self.known_entry(key)?
    }

    /// Lo apuntado de la letra guardada (`Some(None)`: se preguntó y no sale de ninguna entrada). Si la letra es más nueva, la
    /// guardó una versión que no lo apuntaba: no vale.
    fn known_entry(&self, key: &str) -> Option<Option<Entry>> {
        let time = |ext: &str| std::fs::metadata(self.file(key, ext)).and_then(|m| m.modified()).ok();
        let own = time(".json")?;
        if [".lrc", ".txt", ".part"].iter().any(|x| time(x).is_some_and(|t| t > own)) {
            return None;
        }
        serde_json::from_slice(&std::fs::read(self.file(key, ".json")).ok()?).ok()
    }

    fn save_entry(&self, key: &str, entry: Option<&Entry>) {
        let file = self.file(key, ".json");
        let _ = match entry.and_then(|e| serde_json::to_vec(e).ok()) {
            Some(b) => crate::net::write_atomic(&file, &b),
            None => std::fs::remove_file(&file),
        };
    }

    /// De qué entrada sale una letra guardada antes de que se apuntara: se vuelve a preguntar y se mira cuál tiene ese mismo
    /// texto. La letra no se cambia.
    pub fn identify(&self, song: &Song, text: &str) -> Option<Entry> {
        let title = song.title.trim();
        if !song.metadata_loaded || title.is_empty() {
            return None;
        }
        let key = cache_key(&song.path);
        let file = self.file(&key, ".json");
        // ya se preguntó hace poco y no salía
        if fresh_since(&file).is_some() && self.known_entry(&key) == Some(None) {
            return None;
        }
        let (pool, partial) = self.pool(title, song.primary_artist(), song.album.trim(), song.duration).ok()?;
        let same = |r: &&Value| field(r, "syncedLyrics").is_some_and(|t| t.trim() == text.trim()) || plain_text(r).is_some_and(|t| t.trim() == text.trim());
        // la misma letra puede estar subida en varios discos: antes, la que se elegiría ahora
        let chosen = best(&pool, title, song.album.trim(), song.duration).filter(|b| b.text.as_deref().is_some_and(|t| t.trim() == text.trim())).and_then(|b| b.entry);
        let entry = chosen.or_else(|| pool.iter().find(same).and_then(Entry::of));
        // mientras se preguntaba ha podido cambiar la letra guardada
        let current = [".lrc", ".txt", ".part"].iter().any(|x| read_text(&self.file(&key, x)).is_ok_and(|t| t == text));
        if current && (entry.is_some() || !partial) {
            let _ = crate::net::write_atomic(&file, &serde_json::to_vec(&entry).unwrap_or_default());
        }
        entry
    }

    /// Lo que hay en la dirección que ha puesto el usuario: un archivo de letra o una entrada de LRCLIB. Se guarda y no se
    /// vuelve a bajar salvo con `again`; si entonces no responde, vale lo guardado. El error es para enseñárselo.
    pub fn from_url(&self, address: &str, again: bool, ct: &Cancel) -> Result<Vec<u8>, String> {
        let url = direct_url(&self.net.cfg.sites.lrclib, address).ok_or("Eso no es una dirección web.")?;
        let file = self.file(&cache_key(&url), ".url");
        let saved = std::fs::read(&file).ok();
        if let Some(b) = saved.as_ref().filter(|_| !again) {
            return Ok(b.clone());
        }
        if let Some((_, why)) = lock(&self.failed).get(&url).filter(|f| !again && f.0.elapsed() < RETRY_URL) {
            return Err(why.clone());
        }
        let got = self.download(&url, saved, ct);
        let mut failed = lock(&self.failed);
        match &got {
            Ok(bytes) => {
                failed.remove(&url);
                // sin guardarla, se volverá a bajar la próxima vez
                let _ = crate::net::write_atomic(&file, bytes);
            }
            Err(why) => _ = failed.insert(url, (Instant::now(), why.clone())),
        }
        got
    }

    fn download(&self, url: &str, saved: Option<Vec<u8>>, ct: &Cancel) -> Result<Vec<u8>, String> {
        let until = Instant::now() + LIMIT;
        let got = self.net.send(Request::get(url), ct, until).and_then(|mut r| if r.ok() { Ok((r.media_type(), r.bytes(MAX_BYTES, Some(until)))) } else { Err(NetError::Status(r.status)) });
        match got {
            Ok((kind, Ok(b))) => lyrics_in(kind.as_deref(), b),
            Ok((_, Err(NetError::Message(..)))) => Err("Eso es demasiado grande para ser una letra.".into()),
            Err(NetError::Status(s)) => Err(format!("Esa dirección no da la letra (error {s}).")),
            _ => saved.ok_or_else(|| "No se pudo conectar con esa dirección.".into()),
        }
    }

    fn save(&self, r: &OnlineLyrics, synced: &Path, plain: &Path, none: &Path, part: &Path) -> std::io::Result<()> {
        use crate::net::write_atomic;
        if r.partial {
            return r.text.as_ref().map_or(Ok(()), |t| write_atomic(part, t.as_bytes()));
        }
        match &r.text {
            Some(t) if is_synced(t) => {
                write_atomic(synced, t.as_bytes())?;
                let _ = std::fs::remove_file(plain);
            }
            Some(t) => {
                write_atomic(plain, t.as_bytes())?;
                let _ = std::fs::remove_file(synced); // la caché antigua sin tiempos
            }
            None => write_atomic(none, if r.instrumental { b"instrumental" } else { b"none" })?,
        }
        let _ = std::fs::remove_file(part);
        Ok(())
    }

    /// Hasta cuándo no se vuelve a preguntar a LRCLIB por esta canción porque la última vez no tenía la letra (o era
    /// instrumental), en segundos Unix; `None` si no está en esa espera.
    pub fn next_lookup(&self, song: &Song) -> Option<i64> {
        fresh_since(&self.file(&cache_key(&song.path), ".none")).map(|t| time::unix_seconds(t + RETRY_NOT_FOUND))
    }

    /// «Reintentar búsqueda»: olvida lo guardado de esta canción (también una letra que no era la suya) para preguntar ya.
    pub fn forget(&self, song: &Song) {
        let key = cache_key(&song.path);
        // la que se esté buscando se guardaría después de borrarla
        let task = lock(&self.pending).get(&key).cloned();
        if let Some(t) = task {
            let mut done = lock(&t.0);
            while done.is_none() {
                done = wait_until(&t.1, done, None).0;
            }
        }
        for ext in [".none", ".txt", ".lrc", ".part", ".json"] {
            let _ = std::fs::remove_file(self.file(&key, ext));
        }
        let _ = std::fs::remove_file(self.old_file(&key));
    }

    /// La mejor letra: se pregunta por la exacta y por canción + álbum + artista, canción + álbum, canción + artista, canción
    /// con las palabras del álbum y solo la canción, y se elige entre todo ([`best`]). Si una búsqueda no responde (LRCLIB a
    /// veces está saturado), cuentan las demás, pero lo elegido no se da por definitivo.
    fn lookup(&self, title: &str, artist: &str, album: &str, duration: Option<f64>) -> Result<OnlineLyrics, NetError> {
        let (pool, partial) = self.pool(title, artist, album, duration)?;
        let found = best(&pool, title, album, duration).unwrap_or_default();
        Ok(OnlineLyrics { partial, ..found })
    }

    /// Todo lo que sale en las búsquedas, y si faltó alguna por responder.
    fn pool(&self, title: &str, artist: &str, album: &str, duration: Option<f64>) -> Result<(Vec<Value>, bool), NetError> {
        let urls = lookup_urls(&self.net.cfg.sites.lrclib, title, artist, album, duration);
        let results: Vec<Mutex<Option<Vec<Value>>>> = urls.iter().map(|_| Mutex::new(None)).collect();
        let next = AtomicUsize::new(0);
        let work = || {
            while let Some((url, slot)) = Some(next.fetch_add(1, Ordering::Relaxed)).and_then(|i| urls.get(i).zip(results.get(i))) {
                *lock(slot) = self.records(url);
            }
        };
        std::thread::scope(|s| {
            for _ in 1..MAX_PARALLEL.min(urls.len()) {
                let _ = std::thread::Builder::new().stack_size(256 * 1024).spawn_scoped(s, work);
            }
            work();
        });
        // en el orden de las peticiones, no en el que llegan: con empates sale siempre la misma
        let results: Vec<_> = results.into_iter().map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner())).collect();
        let failed = results.iter().filter(|r| r.is_none()).count();
        // todo falló: es la conexión (que lo diga, en vez de «no la tiene», y que no se guarde como tal)
        if failed == results.len() {
            return Err(NetError::msg("LRCLIB no responde"));
        }
        Ok((results.into_iter().flatten().flatten().collect(), failed > 0))
    }

    /// Lo que devuelve una petición a LRCLIB (la exacta, una entrada o ninguna si no la tiene; una búsqueda, la lista), o
    /// `None` si no respondió. Saturado (503) o 429: se espera lo que pide su Retry-After (1 s en su código) y se vuelve a
    /// intentar, hasta [`MAX_RETRIES`] veces; si pide esperar más de 2 s, se deja para la próxima vez.
    fn records(&self, url: &str) -> Option<Vec<Value>> {
        let ct = Cancel::new();
        for attempt in 0.. {
            let until = Instant::now() + LIMIT;
            let mut resp = self.net.send(Request::get(url), &ct, until).ok()?;
            match resp.status {
                429 | 503 => {
                    let wait = retry_after(&resp).unwrap_or(1.0);
                    if attempt >= MAX_RETRIES || wait > 2.0 {
                        return None;
                    }
                    drop(resp);
                    std::thread::sleep(Duration::from_secs_f64(wait.max(0.0)));
                }
                404 => return Some(Vec::new()), // la exacta: no la tiene
                _ if !resp.ok() => return None,
                _ => {
                    return Some(match resp.json(Some(until)).ok()? {
                        Value::Array(a) => a,
                        v @ Value::Object(_) => vec![v],
                        _ => Vec::new(),
                    });
                }
            }
        }
        None
    }
}

/// La dirección de la que se baja: la de una canción en la web de LRCLIB (`lrclib.net/tracks/123`), la de sus datos.
pub(crate) fn direct_url(api: &str, address: &str) -> Option<String> {
    let a = address.trim();
    // sin el «https://» solo vale lo que parece una dirección
    let full = if a.contains("://") { a.to_owned() } else { format!("https://{a}") };
    let url = Url::parse(&full).filter(|u| a.contains("://") || (u.host.contains('.') && !a.contains(char::is_whitespace)))?;
    if url.is_host("lrclib.net") || url.is_host("www.lrclib.net") {
        let path = url.target();
        let path = path.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
        let id = ["/tracks/", "/api/get/"].iter().find_map(|p| path.strip_prefix(p)).filter(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()));
        if let Some(id) = id {
            return Some(format!("{api}/get/{id}"));
        }
    }
    Some(full)
}

/// La letra que hay en lo bajado, o por qué no la hay.
fn lyrics_in(kind: Option<&str>, b: Vec<u8>) -> Result<Vec<u8>, String> {
    let text = String::from_utf8_lossy(&b[..b.len().min(4096)]).trim_start_matches(['\u{feff}', ' ', '\r', '\n', '\t']).to_ascii_lowercase();
    if kind == Some("text/html") || text.starts_with("<!doctype") || text.starts_with("<html") {
        return Err("Eso es una página web, no una letra. Tiene que ser la dirección de un .lrc o .txt, o de una canción de lrclib.net.".into());
    }
    if text.starts_with(['{', '[']) && let Ok(v) = serde_json::from_slice::<Value>(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)) {
        let recs = match v { Value::Array(a) => a, v => vec![v] };
        return recs.iter().find_map(|r| field(r, "syncedLyrics").map(str::to_owned).or_else(|| plain_text(r))).map(String::into_bytes).ok_or_else(|| "Ahí no hay ninguna letra.".into());
    }
    // en UTF-16 sí hay ceros
    if b.contains(&0) && !b.starts_with(&[0xff, 0xfe]) && !b.starts_with(&[0xfe, 0xff]) {
        return Err("Eso no es un archivo de texto.".into());
    }
    if text.trim().is_empty() { Err("Ahí no hay ninguna letra.".into()) } else { Ok(b) }
}

/// Las búsquedas que se hacen. Cada una de LRCLIB devuelve solo una parte de las entradas (unas 20), y la buena puede estar
/// en cualquiera: se hacen todas y se elige entre todo lo que salga.
pub(crate) fn lookup_urls(api: &str, title: &str, artist: &str, album: &str, duration: Option<f64>) -> Vec<String> {
    let simple = simplify(title);
    let q = |t: &str, ar: &str, al: &str| {
        let mut u = format!("{api}/search?track_name={}", escape(t));
        if !ar.is_empty() {
            u += &format!("&artist_name={}", escape(ar));
        }
        if !al.is_empty() {
            u += &format!("&album_name={}", escape(al));
        }
        u
    };
    let mut urls = Vec::with_capacity(7);
    // la exacta, por artista, título, álbum y duración (LRCLIB admite ±2 s de diferencia)
    if let Some(d) = duration.filter(|_| !artist.is_empty()) {
        urls.push(format!(
            "{api}/get?artist_name={}&track_name={}&album_name={}&duration={}",
            escape(artist),
            escape(title),
            escape(album),
            d.round_ties_even()
        ));
    }
    if !album.is_empty() {
        if !artist.is_empty() {
            urls.push(q(title, artist, album));
        }
        urls.push(q(title, "", album));
    }
    if !artist.is_empty() {
        urls.push(q(title, artist, ""));
    }
    if !album.is_empty() {
        urls.push(format!("{api}/search?q={}", escape(&format!("{simple} {album}")))); // canción + palabras del álbum
    }
    if !crate::text::eq_ic(&simple, title) && !artist.is_empty() {
        urls.push(q(&simple, artist, ""));
    }
    urls.push(q(title, "", "")); // solo la canción: hay letras subidas con el artista escrito de otra forma (en japonés…)
    urls
}

/// ¿Tiene tiempos por línea ([mm:ss.xx])?
pub(crate) fn is_synced(text: &str) -> bool {
    text.split('\n').any(|l| stamp(l.trim_start(), false).is_some())
}

/// Lee una marca de tiempo al principio: segundos y lo que ocupa. `closed`: tiene que estar entera, con su «]».
fn stamp(s: &str, closed: bool) -> Option<(f64, usize)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'[') {
        return None;
    }
    let digits = |from: usize| b[from.min(b.len())..].iter().take_while(|c| c.is_ascii_digit()).count();
    let m = digits(1);
    if !(1..=3).contains(&m) || b.get(1 + m) != Some(&b':') || digits(m + 2) < 2 {
        return None;
    }
    if !closed {
        return Some((0.0, 0));
    }
    let mut end = m + 4;
    if b.get(end) == Some(&b'.') {
        let d = digits(end + 1);
        if d > 0 {
            end += 1 + d;
        }
    }
    if b.get(end) != Some(&b']') {
        return None;
    }
    Some((s[1..=m].parse::<f64>().ok()? * 60.0 + s[m + 2..end].parse::<f64>().ok()?, end + 1))
}

/// Las líneas con marca de una letra, en el orden del archivo: sus tiempos y su texto.
fn lrc_lines(lrc: &str) -> impl Iterator<Item = (Vec<f64>, &str)> {
    lrc.split('\n').filter_map(|line| {
        let mut rest = line.trim_start_matches([' ', '\t']);
        let mut times = Vec::new();
        while let Some((t, used)) = stamp(rest, true) {
            times.push(t);
            rest = rest[used..].trim_start_matches([' ', '\t']);
        }
        (!times.is_empty()).then(|| (times, rest.trim()))
    })
}

/// Las líneas de una letra sincronizada por orden de tiempo (una por marca: «[00:06.62][00:11.05] texto» son dos).
pub(crate) fn events(lrc: &str) -> Vec<(f64, &str)> {
    let mut e: Vec<_> = lrc_lines(lrc).flat_map(|(times, text)| times.into_iter().map(move |t| (t, text))).collect();
    e.sort_by(|a, b| a.0.total_cmp(&b.0)); // estable: a igual tiempo, en el orden del archivo
    e
}

/// Letras y números de la línea sin lo que va entre paréntesis (los coros).
fn lead(text: &str) -> usize {
    strip_brackets(text, &[("(", ")")], "").chars().filter(|&c| is_letter_or_digit(c)).count()
}

/// Cuántas líneas de una letra sincronizada no se pueden cantar como están: después del final de la canción (con la
/// tolerancia de la duración) o más deprisa que [`MAX_LETTERS_PER_SECOND`] hasta la siguiente (o hasta la marca vacía que la
/// cierra). En LRCLIB hay letras de la versión larga subidas en la corta (se pasan del final), letras con la segunda mitad
/// metida en 6 s (14 líneas a más de 74 letras/s, hasta 164) y líneas que duran 0 s; en las buenas, 0. Los coros entre
/// paréntesis se cantan encima de otra línea: no cuentan como siguiente línea ni se miden.
pub(crate) fn impossible(events: &[(f64, &str)], duration: Option<f64>) -> usize {
    let leads: Vec<usize> = events.iter().map(|(_, t)| lead(t)).collect();
    let mut count = 0;
    for (i, &(t, text)) in events.iter().enumerate() {
        if text.is_empty() {
            continue;
        }
        if duration.is_some_and(|d| t > d + DURATION_TOLERANCE) {
            count += 1;
            continue;
        }
        if leads[i] == 0 {
            continue;
        }
        let next = (i + 1..events.len()).find(|&k| if events[k].1.is_empty() { events[k].0 >= t } else { events[k].0 > t && leads[k] > 0 });
        if next.is_some_and(|k| leads[i] as f64 > (events[k].0 - t) * MAX_LETTERS_PER_SECOND) {
            count += 1;
        }
    }
    count
}

/// Lo que se apartan entre sí como mucho dos copias de los mismos tiempos (o corridas todas lo mismo), en segundos. Medido con
/// las 46 letras de una canción: las copias, hasta 0,04; las que ha puesto a mano gente distinta, 0,19 o más.
const COPY_SPREAD: f64 = 0.1;

/// Cómo son los tiempos de una letra al lado de los de otra: `None` si no tienen en común ni la mitad de las líneas; si no, si
/// van a la vez y si una es copia de la otra.
fn versus(a: &[(f64, &str)], b: &[(f64, &str)]) -> Option<(bool, bool)> {
    // cada línea por su texto y cuántas veces ha salido ya
    let keyed = |e: &[(f64, &str)]| {
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut lines = HashMap::new();
        for &(t, text) in e {
            let k = letters(&strip_brackets(text, &[("(", ")")], ""));
            if !k.is_empty() {
                let n = seen.entry(k.clone()).or_default();
                lines.insert((k, *n), t);
                *n += 1;
            }
        }
        lines
    };
    let (a, b) = (keyed(a), keyed(b));
    let diffs: Vec<f64> = a.iter().filter_map(|(k, t)| Some(t - b.get(k)?)).collect();
    if diffs.is_empty() || diffs.len() * 2 < a.len().min(b.len()) {
        return None;
    }
    let median = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let shift = median(&mut diffs.clone());
    let apart = median(&mut diffs.iter().map(|d| d.abs()).collect());
    let spread = median(&mut diffs.iter().map(|d| (d - shift).abs()).collect());
    Some((apart <= DURATION_TOLERANCE, spread < COPY_SPREAD))
}

fn field<'a>(rec: &'a Value, name: &str) -> Option<&'a str> {
    rec.get(name)?.as_str().filter(|t| !t.trim().is_empty())
}

/// La mejor entre todas las encontradas. Solo cuentan las del mismo título (sin paréntesis ni coletilla tras « - »: una
/// versión con apellido es otra canción) y la misma duración, con la tolerancia de LRCLIB (sin duración no se sabe de qué
/// versión es). Sincronizada siempre que haya alguna, y de ellas la que menos líneas imposibles tiene ([`impossible`]); luego
/// las que no van a destiempo de dos que ha hecho gente distinta y van a la vez (en LRCLIB hay letras con los tiempos de media
/// canción mal, subidas en muchos discos: la mayoría no sirve de prueba, porque son copias); luego
/// la del mismo álbum y luego la que llega más lejos en la canción (en LRCLIB está la letra de la versión corta subida con la
/// duración de la larga, que se queda a medias). Si no, el texto sin tiempos.
pub(crate) fn best(pool: &[Value], title: &str, album: &str, duration: Option<f64>) -> Option<OnlineLyrics> {
    let (wanted, want_album) = (letters(&simplify(title)), letters(album));
    let mut seen = HashSet::new();
    // cada una con cuánto se aparta su duración y si es de otro álbum
    let mut candidates: Vec<(&Value, f64, bool)> = pool
        .iter()
        .filter(|r| r.get("id").and_then(Value::as_i64).is_none_or(|id| seen.insert(id)))
        .filter(|r| r.get("trackName").and_then(Value::as_str).is_some_and(|t| letters(&simplify(t)) == wanted))
        .map(|r| {
            let diff = duration.map_or(0.0, |d| r.get("duration").and_then(Value::as_f64).map_or(f64::MAX, |x| (x - d).abs()));
            (r, diff, !same_album(&want_album, r))
        })
        .filter(|c| c.1 <= DURATION_TOLERANCE)
        .collect();
    let mut synced: Vec<_> = candidates
        .iter()
        .filter_map(|&(r, diff, other)| {
            let text = field(r, "syncedLyrics")?;
            let events = events(text);
            // el segundo de la última línea con texto
            let last = events.iter().rev().find(|e| !e.1.is_empty())?.0;
            (last > 0.0).then(|| (impossible(&events, duration), false, other, last, diff, text, r))
        })
        .collect();
    if synced.len() > 1 {
        // las que confirman: del mismo título y lo que duran, con la tolerancia, como la que se confirma
        let long = |r: &Value| r.get("duration").and_then(Value::as_f64).unwrap_or(f64::MAX);
        let mut seen = HashSet::new();
        let all: Vec<_> = pool
            .iter()
            .filter(|r| r.get("trackName").and_then(Value::as_str).is_some_and(|t| letters(&simplify(t)) == wanted))
            .filter_map(|r| Some((long(r), field(r, "syncedLyrics")?)))
            .filter(|x| seen.insert(x.1))
            .map(|(d, text)| (d, text, events(text)))
            .collect();
        let own: Vec<_> = synced.iter().map(|s| (all.iter().find(|x| x.1 == s.5).map_or(f64::MAX, |x| x.0), events(s.5))).collect();
        let sure: Vec<bool> = own.iter().map(|(d, e)| all.iter().any(|x| (x.0 - d).abs() <= DURATION_TOLERANCE && versus(e, &x.2) == Some((true, false)))).collect();
        for i in 0..synced.len() {
            synced[i].1 = !sure[i] && (0..synced.len()).any(|k| sure[k] && versus(&own[i].1, &own[k].1).is_some_and(|v| !v.0));
        }
    }
    synced.sort_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)).then(b.3.total_cmp(&a.3)).then(a.4.total_cmp(&b.4)));
    if let Some(s) = synced.first() {
        return Some(OnlineLyrics::of(s.5).from(Entry::of(s.6)));
    }
    candidates.sort_by(|a, b| a.2.cmp(&b.2).then(a.1.total_cmp(&b.1)));
    if let Some((text, r)) = candidates.iter().find_map(|c| Some((plain_text(c.0)?, c.0))) {
        return Some(OnlineLyrics::of(text).from(Entry::of(r)));
    }
    candidates.iter().any(|c| c.0.get("instrumental") == Some(&Value::Bool(true))).then(|| OnlineLyrics { instrumental: true, ..Default::default() })
}

/// El texto sin tiempos de una entrada: el suyo o, si no lo trae, las líneas de la sincronizada.
fn plain_text(rec: &Value) -> Option<String> {
    if let Some(t) = field(rec, "plainLyrics") {
        return Some(t.to_owned());
    }
    Some(lrc_lines(field(rec, "syncedLyrics")?).map(|(_, t)| t).collect::<Vec<_>>().join("\n"))
}

/// Título sin lo que va entre paréntesis o corchetes ni una coletilla tras « - ».
pub(crate) fn simplify(title: &str) -> String {
    let s = strip_brackets(title, &[("(", ")"), ("[", "]")], " ");
    let end = s.find(" - ").filter(|&i| i > 0).unwrap_or(s.len());
    squeeze(&s[..end])
}

/// ¿La entrada es del mismo álbum, sin contar signos?
fn same_album(want: &str, rec: &Value) -> bool {
    // tres letras o más, contadas como en C#
    let long = |s: &str| crate::text::utf16_len(s) >= 3;
    if !long(want) {
        return false;
    }
    let album = letters(rec.get("albumName").and_then(Value::as_str).unwrap_or(""));
    long(&album) && (album.contains(want) || want.contains(&album))
}
