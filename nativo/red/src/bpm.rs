//! El BPM de Deezer (api.deezer.com, gratis y sin cuenta) para las canciones que no lo traen en sus etiquetas (encendido de
//! serie; se apaga en Ajustes). Se pregunta en segundo plano y sin prisa (Deezer admite unas 50 peticiones cada 5 s; aquí van
//! muy por debajo), primero las de la lista que se está viendo, y lo encontrado se guarda en bpm-online.json para no volver a
//! preguntar. Lo que Deezer no tiene se vuelve a mirar pasado un mes. No toca los archivos.

use crate::NetError;
use crate::cancel::{Cancel, lock, spawn};
use crate::http::Request;
use crate::net::{Net, pause, read_text, write_atomic};
use crate::song::Song;
use crate::text::{escape, letters, lower, squeeze, strip_brackets};
use crate::time::{self, DAY};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RETRY_NOT_FOUND: i64 = 30 * DAY;
const PACE: Duration = Duration::from_millis(400);
const LIMIT: Duration = Duration::from_secs(12);

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
struct Entry {
    /// BPM (0 = Deezer no lo tiene).
    #[serde(rename = "B")]
    bpm: u32,
    /// Cuándo se preguntó (ticks UTC).
    #[serde(rename = "T")]
    asked: i64,
}

/// La biblioteca, vista desde aquí: se le piden las canciones de una en una, sin copiarla entera.
pub trait BpmLibrary: Send + Sync {
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn song(&self, index: usize) -> Option<Song>;
    /// Ha llegado el BPM de esta canción (desde otro hilo).
    fn found(&self, path: &str, bpm: u32);
}

struct State {
    library: Option<Arc<dyn BpmLibrary>>,
    cache: BTreeMap<String, Entry>,
    /// Primero estas (la lista que se está viendo).
    priority: VecDeque<usize>,
    index: usize,
    enabled: bool,
    running: bool,
    unsaved: u32,
}

pub struct OnlineBpmService {
    net: Arc<Net>,
    st: Mutex<State>,
    stop: Cancel,
    /// Entre una petición y la siguiente (y, si falla, hasta volver a probar). Las pruebas los acortan.
    pub(crate) pace: Duration,
    pub(crate) retry: Duration,
}

impl OnlineBpmService {
    pub fn new(net: Arc<Net>) -> Arc<Self> {
        Arc::new(Self::create(net))
    }

    pub(crate) fn create(net: Arc<Net>) -> Self {
        let cache = read_text(&net.file("bpm-online.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let st = State { library: None, cache, priority: VecDeque::new(), index: 0, enabled: false, running: false, unsaved: 0 };
        OnlineBpmService { net, st: Mutex::new(st), stop: Cancel::new(), pace: PACE, retry: Duration::from_secs(60) }
    }

    /// El BPM de Deezer ya guardado de esta canción (0 si no se sabe o está apagado).
    pub fn cached(&self, path: &str) -> u32 {
        let st = lock(&self.st);
        if st.enabled { st.cache.get(&lower(path)).map_or(0, |e| e.bpm) } else { 0 }
    }

    pub fn enabled(&self) -> bool {
        lock(&self.st).enabled
    }

    /// Encendido o apagado (Ajustes). Apagado no pregunta nada y [`Self::cached`] da 0.
    pub fn set_enabled(self: &Arc<Self>, on: bool) {
        lock(&self.st).enabled = on;
        self.kick();
    }

    pub fn start(self: &Arc<Self>, library: Arc<dyn BpmLibrary>, enabled: bool) {
        {
            let mut st = lock(&self.st);
            st.library = Some(library);
            st.index = 0;
            st.priority.clear();
            st.enabled = enabled;
        }
        self.kick();
    }

    /// Primero estas (la lista que se está viendo), por su posición en la biblioteca.
    pub fn prioritize(self: &Arc<Self>, songs: Vec<usize>) {
        lock(&self.st).priority = songs.into();
        self.kick();
    }

    /// Han llegado etiquetas nuevas: puede que ahora se sepa que alguna no trae el BPM.
    pub fn wake(self: &Arc<Self>) {
        lock(&self.st).index = 0;
        self.kick();
    }

    /// Al cerrar el programa: para y guarda lo que falte.
    pub fn stop(&self) {
        self.stop.cancel();
        self.save();
    }

    /// El hilo solo existe mientras queda algo por preguntar.
    fn kick(self: &Arc<Self>) {
        let mut st = lock(&self.st);
        if !st.enabled || st.running || st.library.is_none() || self.stop.is_cancelled() {
            return;
        }
        st.running = true;
        let me = self.clone();
        if !spawn("bpm", move || me.run()) {
            st.running = false;
        }
    }

    /// ¿Hay que preguntar por ella? Con las etiquetas ya leídas y sin BPM en ellas, y sin respuesta reciente.
    fn needs(st: &State, s: &Song) -> bool {
        s.tag_bpm == 0
            && s.metadata_loaded
            && !s.title.trim().is_empty()
            && st.cache.get(&lower(&s.path)).is_none_or(|e| e.bpm == 0 && time::now() - e.asked > RETRY_NOT_FOUND)
    }

    /// La siguiente y de dónde salió. Sin ninguna, el hilo queda dado por acabado (en el mismo cerrojo: si llega algo justo
    /// ahora, se crea otro).
    fn next(&self) -> Option<Song> {
        loop {
            // la canción se pide sin el cerrojo cogido: la biblioteca tiene el suyo
            let (library, i) = {
                let mut st = lock(&self.st);
                let library = st.library.clone().filter(|_| st.enabled && !self.stop.is_cancelled());
                let from_list = st.index;
                let next = library.and_then(|l| match st.priority.pop_front() {
                    Some(i) => Some((l, i)),
                    None if from_list < l.len() => {
                        st.index += 1;
                        Some((l, from_list))
                    }
                    None => None,
                });
                let Some(next) = next else {
                    st.running = false;
                    return None;
                };
                next
            };
            if let Some(s) = library.song(i).filter(|s| Self::needs(&lock(&self.st), s)) {
                return Some(s);
            }
        }
    }

    fn run(self: Arc<Self>) {
        while let Some(song) = self.next() {
            let wait = match self.lookup(song.title.trim(), song.primary_artist(), song.duration) {
                Ok(bpm) => {
                    let (library, save) = {
                        let mut st = lock(&self.st);
                        st.cache.insert(lower(&song.path), Entry { bpm, asked: time::now() });
                        st.unsaved += 1;
                        (st.library.clone().filter(|_| bpm > 0 && st.enabled), st.unsaved >= 25)
                    };
                    if let Some(l) = library {
                        l.found(&song.path, bpm);
                    }
                    if save {
                        self.save();
                    }
                    self.pace
                }
                Err(_) => {
                    // sin conexión o Deezer saturado: no se apunta nada y se espera un rato antes de seguir
                    let mut st = lock(&self.st);
                    st.index = st.index.saturating_sub(1);
                    self.retry
                }
            };
            if pause(wait, &self.stop, None).is_err() {
                lock(&self.st).running = false;
                break;
            }
        }
        self.save();
    }

    /// Busca en Deezer por artista y título y, entre los resultados del mismo título y artista (y duración parecida, ±15 s,
    /// si se sabe), pide el BPM de los primeros hasta dar con uno. 0 si Deezer no lo tiene.
    pub(crate) fn lookup(&self, title: &str, artist: &str, duration: Option<f64>) -> Result<u32, NetError> {
        let simple = simplify(title);
        let (want_title, want_artist) = (letters(&simple), letters(artist));
        if want_title.is_empty() {
            return Ok(0); // solo signos («???»): no hay con qué comparar y valdría cualquiera del artista
        }
        let api = &self.net.cfg.sites.deezer;
        let search = self.json(format!("{api}/search?limit=15&q={}", escape(&format!("{artist} {simple}"))))?;
        for id in candidates(&search, &want_title, &want_artist, duration) {
            let track = self.json(format!("{api}/track/{id}"))?;
            if let Some(v) = track["bpm"].as_f64().filter(|v| *v > 20.0 && *v < 400.0) {
                return Ok(v.round_ties_even() as u32);
            }
        }
        Ok(0)
    }

    /// Su error de cuota (código 4) llega con 200: se trata como fallo para no apuntar «no lo tiene».
    fn json(&self, url: String) -> Result<Value, NetError> {
        let until = Instant::now() + LIMIT;
        let v = self.net.send(Request::get(url), &self.stop, until)?.check()?.json(Some(until))?;
        if matches!(v["error"]["code"].as_i64(), Some(4 | 700)) {
            return Err(NetError::msg("Deezer está saturado"));
        }
        Ok(v)
    }

    pub fn save(&self) {
        let json = {
            let mut st = lock(&self.st);
            if st.unsaved == 0 {
                return;
            }
            st.unsaved = 0;
            serde_json::to_vec(&st.cache)
        };
        if let Ok(b) = json {
            let _ = write_atomic(&self.net.file("bpm-online.json"), &b); // se guardará la próxima vez
        }
    }
}

/// Los resultados que pueden ser la canción (como mucho tres), el de duración más parecida primero.
pub(crate) fn candidates(search: &Value, want_title: &str, want_artist: &str, duration: Option<f64>) -> Vec<i64> {
    let data = search["data"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut found: Vec<(i64, f64)> = data
        .iter()
        .filter_map(|t| {
            let id = t["id"].as_i64().filter(|&i| i != 0)?;
            let title = letters(t["title_short"].as_str().or(t["title"].as_str())?);
            let artist = letters(t["artist"]["name"].as_str().unwrap_or(""));
            let same = |a: &str, b: &str| a.contains(b) || b.contains(a);
            let diff = duration.zip(t["duration"].as_f64()).map_or(0.0, |(a, b)| (a - b).abs());
            (!title.is_empty() && same(&title, want_title) && (want_artist.is_empty() || same(&artist, want_artist)) && diff <= 15.0).then_some((id, diff))
        })
        .collect();
    found.sort_by(|a, b| a.1.total_cmp(&b.1));
    found.truncate(3);
    found.into_iter().map(|c| c.0).collect()
}

/// El título sin lo que va entre paréntesis o corchetes («(Remastered)», «[Live]»…).
pub(crate) fn simplify(title: &str) -> String {
    let s = squeeze(&strip_brackets(title, &[("(", ")"), ("[", "]")], " "));
    if s.is_empty() { title.to_owned() } else { s }
}
