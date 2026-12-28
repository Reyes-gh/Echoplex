//! Scrobbling: apunta en Last.fm y/o ListenBrainz cada canción escuchada (la mitad o 4 minutos, lo que llegue antes, como
//! piden los dos). Las escuchas se guardan primero en scrobbles.json y se envían desde ahí, así no se pierde ninguna sin
//! conexión o con el servicio caído: se reintenta cada vez más espaciado (de 1 a 30 minutos). Apagado de serie: solo envía
//! algo con una cuenta conectada, y solo entonces hay un hilo.

use crate::NetError;
use crate::cancel::{Cancel, lock, spawn};
use crate::http::Request;
use crate::net::{Net, read_text, write_atomic};
use crate::song::Song;
use crate::text::{escape, hex, md5};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const MAX_QUEUED: usize = 10_000;
const LIMIT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    LastFm,
    ListenBrainz,
}

/// Una escucha: lo que se envía (sin rutas ni nada del PC).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Listen {
    pub artist: String,
    pub track: String,
    pub album: String,
    pub album_artist: String,
    /// Segundos (0 si no se sabe).
    pub duration: i32,
    pub track_number: u32,
    /// Cuándo empezó, en segundos Unix.
    pub played_at: i64,
}

impl Listen {
    /// Lo que se envía de una canción, o `None` si no se puede (sin artista o sin título en las etiquetas).
    pub fn of(song: &Song, started_unix: i64) -> Option<Listen> {
        let (artist, track, album_artist) = (song.artist.trim(), song.title.trim(), song.album_artist.trim());
        if artist.is_empty() || artist == "Artista desconocido" || track.is_empty() {
            return None;
        }
        Some(Listen {
            artist: artist.into(),
            track: track.into(),
            album: song.album.trim().into(),
            album_artist: if album_artist == artist { "" } else { album_artist }.into(),
            duration: song.duration.unwrap_or(0.0).round_ties_even() as i32,
            track_number: song.track_number,
            played_at: started_unix,
        })
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Queues {
    last_fm: Vec<Listen>,
    listen_brainz: Vec<Listen>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

/// Las cuentas conectadas, con sus claves ya descifradas. Vacío = sin conectar.
#[derive(Clone, Default)]
pub struct Accounts {
    pub lastfm_key: String,
    pub lastfm_secret: String,
    pub lastfm_session: String,
    pub listenbrainz_token: String,
}

impl Accounts {
    fn on(&self, s: Service) -> bool {
        match s {
            Service::LastFm => !self.lastfm_key.is_empty() && !self.lastfm_secret.is_empty() && !self.lastfm_session.is_empty(),
            Service::ListenBrainz => !self.listenbrainz_token.is_empty(),
        }
    }
}

/// Avisos para Ajustes. Llegan desde otro hilo.
pub trait ScrobblerEvents: Send + Sync {
    /// Cambió lo pendiente o el último error.
    fn changed(&self) {}
    /// El servicio ya no acepta la sesión o el token (se revocó el permiso): hay que volver a conectar.
    fn auth_lost(&self, _service: Service) {}
}

/// Para quien no necesite avisos.
pub struct Quiet;
impl ScrobblerEvents for Quiet {}

struct State {
    queues: Queues,
    accounts: Accounts,
    last_error: Option<String>,
    retry_at: Option<Instant>,
    failures: u32,
    running: bool,
    /// Hay algo nuevo que mirar (lo despierta).
    signal: bool,
    stop: bool,
}

pub struct Scrobbler {
    net: Arc<Net>,
    events: Box<dyn ScrobblerEvents>,
    st: Mutex<State>,
    cv: Condvar,
    saving: Mutex<()>, // un guardado cada vez: comparten el .tmp
    ct: Cancel,
    /// La primera espera tras un fallo; cada una dobla la anterior hasta 30 veces esta. Las pruebas la acortan.
    pub(crate) retry: Duration,
}

pub(crate) enum Sent {
    Ok,
    /// Datos que el servicio no quiere (no se van a arreglar reintentando).
    Rejected,
    Retry(String),
    AuthLost(&'static str),
}

#[cfg(test)]
impl Sent {
    pub fn name(&self) -> &'static str {
        match self {
            Sent::Ok => "Ok",
            Sent::Rejected => "Rejected",
            Sent::Retry(_) => "Retry",
            Sent::AuthLost(_) => "AuthLost",
        }
    }
}

/// El resultado de un paso de la conexión con Last.fm.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LastFmSession {
    Connected { session: String, user: String },
    /// Aún no se ha dado permiso en el navegador: se vuelve a preguntar.
    Pending,
    Failed(String),
}

impl Scrobbler {
    pub fn new(net: Arc<Net>, accounts: Accounts, events: Box<dyn ScrobblerEvents>) -> Arc<Self> {
        let s = Arc::new(Self::create(net, accounts, events));
        s.kick(); // lo que quedó pendiente de la otra vez
        s
    }

    pub(crate) fn create(net: Arc<Net>, accounts: Accounts, events: Box<dyn ScrobblerEvents>) -> Self {
        // ilegible: se empieza de cero
        let queues = read_text(&net.file("scrobbles.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let st = State { queues, accounts, last_error: None, retry_at: None, failures: 0, running: false, signal: false, stop: false };
        Scrobbler { net, events, st: Mutex::new(st), cv: Condvar::new(), saving: Mutex::new(()), ct: Cancel::new(), retry: Duration::from_secs(60) }
    }

    pub fn is_on(&self, service: Service) -> bool {
        lock(&self.st).accounts.on(service)
    }

    pub fn set_accounts(&self, accounts: Accounts) {
        lock(&self.st).accounts = accounts;
    }

    /// Por qué no se pudo enviar lo último, o `None` si todo fue bien.
    pub fn last_error(&self) -> Option<String> {
        lock(&self.st).last_error.clone()
    }

    /// Escuchas pendientes de enviar (de la cuenta que más tenga).
    pub fn pending_count(&self) -> usize {
        let st = lock(&self.st);
        let of = |s: Service, q: &Vec<Listen>| if st.accounts.on(s) { q.len() } else { 0 };
        of(Service::LastFm, &st.queues.last_fm).max(of(Service::ListenBrainz, &st.queues.listen_brainz))
    }

    /// Una canción se escuchó lo bastante: a la cola de cada cuenta conectada, y a enviar.
    pub fn scrobble(self: &Arc<Self>, listen: Listen) {
        {
            let mut st = lock(&self.st);
            let st = &mut *st;
            for (service, queue) in [(Service::LastFm, &mut st.queues.last_fm), (Service::ListenBrainz, &mut st.queues.listen_brainz)] {
                if st.accounts.on(service) && queue.last() != Some(&listen) {
                    queue.push(listen.clone());
                    let extra = queue.len().saturating_sub(MAX_QUEUED);
                    queue.drain(..extra);
                }
            }
        }
        self.save();
        self.events.changed();
        self.kick();
    }

    /// «Escuchando ahora» en el perfil (no cuenta como escucha; si falla, da igual).
    pub fn now_playing(self: &Arc<Self>, listen: &Listen) {
        let accounts = lock(&self.st).accounts.clone();
        if accounts.on(Service::LastFm) {
            let p = now_playing_params(&accounts, listen);
            let (me, secret) = (self.clone(), accounts.lastfm_secret.clone());
            spawn("ahora", move || drop(lastfm_call(&me.net, p, &secret, true, &me.ct)));
        }
        if accounts.on(Service::ListenBrainz) {
            let body = json!({ "listen_type": "playing_now", "payload": [listen_json(listen, false, &self.net.version_text())] });
            let me = self.clone();
            spawn("ahora", move || drop(me.listenbrainz_post(&body, &accounts.listenbrainz_token)));
        }
    }

    /// Al desconectar una cuenta, lo suyo pendiente se descarta.
    pub fn forget(&self, service: Service) {
        lock(&self.st).queues.of(service).clear();
        self.save();
        self.events.changed();
    }

    /// Reintentar ya (al conectar una cuenta, o con «Enviar ahora»).
    pub fn flush(self: &Arc<Self>) {
        lock(&self.st).retry_at = None;
        self.kick();
    }

    /// Al cerrar el programa. Lo pendiente ya está en el disco.
    pub fn stop(&self) {
        lock(&self.st).stop = true;
        self.ct.cancel();
        self.cv.notify_all();
    }

    fn kick(self: &Arc<Self>) {
        let mut st = lock(&self.st);
        if st.running {
            st.signal = true;
            self.cv.notify_all();
        } else if st.has_work() && !st.stop {
            st.running = true;
            let me = self.clone();
            if !spawn("scrobbler", move || me.run()) {
                st.running = false;
            }
        }
    }

    /// Envía lo pendiente y, si falla, espera para volver a probar. Sin nada que enviar, el hilo se acaba.
    fn run(self: Arc<Self>) {
        loop {
            {
                let mut st = lock(&self.st);
                loop {
                    if st.stop || !st.has_work() {
                        st.running = false;
                        return;
                    }
                    let (g, waiting) = match st.retry_at {
                        Some(t) => crate::cancel::wait_until(&self.cv, st, Some(t)),
                        None => (st, false),
                    };
                    st = g;
                    if !waiting {
                        break;
                    }
                }
                st.signal = false;
            }
            let ok = self.send_all();
            {
                let mut st = lock(&self.st);
                if ok {
                    st.failures = 0;
                    st.retry_at = None;
                } else {
                    st.failures += 1;
                    let times = 1u32 << (st.failures - 1).min(5);
                    st.retry_at = Some(Instant::now() + self.retry * times.min(30));
                }
            }
            self.events.changed();
            // una cuenta que ya no vale: no hay nada que hacer hasta que se vuelva a conectar
            let mut st = lock(&self.st);
            if ok && !st.signal {
                st.running = false;
                return;
            }
        }
    }

    /// Envía lo pendiente de cada cuenta, en tandas. `false` si algo hay que reintentarlo más tarde.
    fn send_all(&self) -> bool {
        let mut ok = true;
        for (service, batch) in [(Service::LastFm, 50), (Service::ListenBrainz, 100)] {
            if self.is_on(service) {
                ok &= self.send_queue(service, batch);
            }
        }
        if ok {
            let mut st = lock(&self.st);
            // si se perdió el permiso, que siga diciéndolo
            if !st.auth_lost_text() {
                st.last_error = None;
            }
        }
        ok
    }

    fn send_queue(&self, service: Service, size: usize) -> bool {
        loop {
            let (batch, accounts) = {
                let mut st = lock(&self.st);
                let accounts = st.accounts.clone();
                let queue = st.queues.of(service);
                if queue.is_empty() || !accounts.on(service) {
                    return true;
                }
                (queue[..queue.len().min(size)].to_vec(), accounts)
            };
            let sent = match service {
                Service::LastFm => {
                    lastfm_call(&self.net, scrobble_params(&accounts, &batch), &accounts.lastfm_secret, true, &self.ct).map(|(s, j)| lastfm_result(s, &j))
                }
                Service::ListenBrainz => self.listenbrainz_post(&listens_json(&batch, &self.net.version_text()), &accounts.listenbrainz_token).map(listenbrainz_result),
            };
            match sent.unwrap_or_else(|_| Sent::Retry("sin conexión".into())) {
                Sent::Ok | Sent::Rejected => {
                    {
                        let mut st = lock(&self.st);
                        let queue = st.queues.of(service);
                        // la cola pudo vaciarse mientras (se desconectó la cuenta)
                        if queue.starts_with(&batch) {
                            queue.drain(..batch.len());
                        }
                    }
                    self.save();
                    self.events.changed();
                }
                Sent::AuthLost(text) => {
                    lock(&self.st).last_error = Some(text.into());
                    self.events.auth_lost(service);
                    return true;
                }
                Sent::Retry(text) => {
                    lock(&self.st).last_error = Some(text);
                    return false;
                }
            }
        }
    }

    fn listenbrainz_post(&self, body: &Value, token: &str) -> Result<u16, NetError> {
        let until = Instant::now() + LIMIT;
        let req = Request::post(format!("{}submit-listens", self.net.cfg.sites.listenbrainz), "application/json; charset=utf-8", body.to_string().into_bytes())
            .header("Authorization", format!("Token {token}"))
            .header("User-Agent", self.net.short_agent());
        Ok(self.net.send(req, &self.ct, until)?.status)
    }

    fn save(&self) {
        let _one = lock(&self.saving);
        let text = serde_json::to_vec(&lock(&self.st).queues);
        if let Ok(b) = text {
            let _ = write_atomic(&self.net.file("scrobbles.json"), &b); // sin guardar, se quedan en memoria y se envían igual
        }
    }

    // ---------- conectar ----------

    /// Paso 1 de conectar Last.fm: un permiso pendiente que el usuario aprueba en el navegador.
    pub fn lastfm_token(net: &Net, key: &str, secret: &str, ct: &Cancel) -> Result<String, String> {
        let p = BTreeMap::from([("method".into(), "auth.getToken".into()), ("api_key".into(), key.into())]);
        let (_, json) = lastfm_call(net, p, secret, false, ct).map_err(|_| "No se pudo conectar con Last.fm.")?;
        json["token"].as_str().filter(|t| !t.is_empty()).map(str::to_owned).ok_or_else(|| lastfm_error(&json))
    }

    pub fn lastfm_auth_url(key: &str, token: &str) -> String {
        format!("https://www.last.fm/api/auth/?api_key={}&token={}", escape(key), escape(token))
    }

    /// Paso 2: la sesión, cuando ya se dio permiso en el navegador.
    pub fn lastfm_session(net: &Net, key: &str, secret: &str, token: &str, ct: &Cancel) -> LastFmSession {
        let p = BTreeMap::from([("method".into(), "auth.getSession".into()), ("api_key".into(), key.into()), ("token".into(), token.into())]);
        let Ok((_, json)) = lastfm_call(net, p, secret, false, ct) else { return LastFmSession::Pending }; // sin red un momento
        if let Some(session) = json["session"]["key"].as_str().filter(|k| !k.is_empty()) {
            return LastFmSession::Connected { session: session.into(), user: json["session"]["name"].as_str().unwrap_or("").into() };
        }
        if json["error"].as_i64() == Some(14) { LastFmSession::Pending } else { LastFmSession::Failed(lastfm_error(&json)) }
    }

    /// Comprueba un token de ListenBrainz: el nombre de usuario si vale.
    pub fn listenbrainz_validate(net: &Net, token: &str, ct: &Cancel) -> Result<String, String> {
        let until = Instant::now() + LIMIT;
        let req = Request::get(format!("{}validate-token", net.cfg.sites.listenbrainz))
            .header("Authorization", format!("Token {token}"))
            .header("User-Agent", net.short_agent());
        let json = net.send(req, ct, until).and_then(|mut r| r.json(Some(until))).map_err(|_| "No se pudo conectar con ListenBrainz.")?;
        if json["valid"] == Value::Bool(true) {
            Ok(json["user_name"].as_str().unwrap_or("").into())
        } else {
            Err("ListenBrainz no reconoce ese token.".into())
        }
    }
}

impl Queues {
    fn of(&mut self, s: Service) -> &mut Vec<Listen> {
        match s {
            Service::LastFm => &mut self.last_fm,
            Service::ListenBrainz => &mut self.listen_brainz,
        }
    }
}

const LASTFM_LOST: &str = "Last.fm ya no acepta la conexión: vuelve a conectar.";
const LISTENBRAINZ_LOST: &str = "ListenBrainz ya no acepta el token: vuelve a conectar.";

impl State {
    fn has_work(&self) -> bool {
        (self.accounts.on(Service::LastFm) && !self.queues.last_fm.is_empty())
            || (self.accounts.on(Service::ListenBrainz) && !self.queues.listen_brainz.is_empty())
    }

    fn auth_lost_text(&self) -> bool {
        self.has_work() && matches!(self.last_error.as_deref(), Some(LASTFM_LOST | LISTENBRAINZ_LOST))
    }
}

// ---------- Last.fm ----------

type Params = BTreeMap<String, String>;

fn lastfm_params(method: &str, a: &Accounts) -> Params {
    BTreeMap::from([("method".into(), method.into()), ("api_key".into(), a.lastfm_key.clone()), ("sk".into(), a.lastfm_session.clone())])
}

pub(crate) fn now_playing_params(a: &Accounts, l: &Listen) -> Params {
    let mut p = lastfm_params("track.updateNowPlaying", a);
    listen_params(&mut p, l, "");
    p
}

fn listen_params(p: &mut Params, l: &Listen, suffix: &str) {
    let mut set = |k: &str, v: String| {
        if !v.is_empty() && v != "0" {
            p.insert(format!("{k}{suffix}"), v);
        }
    };
    set("album", l.album.clone());
    set("albumArtist", l.album_artist.clone());
    set("duration", l.duration.max(0).to_string());
    p.insert(format!("artist{suffix}"), l.artist.clone());
    p.insert(format!("track{suffix}"), l.track.clone());
}

pub(crate) fn scrobble_params(a: &Accounts, batch: &[Listen]) -> Params {
    let mut p = lastfm_params("track.scrobble", a);
    for (i, l) in batch.iter().enumerate() {
        let suffix = format!("[{i}]");
        listen_params(&mut p, l, &suffix);
        p.insert(format!("timestamp{suffix}"), l.played_at.to_string());
        if l.track_number > 0 {
            p.insert(format!("trackNumber{suffix}"), l.track_number.to_string());
        }
    }
    p
}

/// Firma de Last.fm: los parámetros ordenados (nombre y valor seguidos, sin format), el secreto y MD5.
pub fn lastfm_sign<'a>(params: impl IntoIterator<Item = (&'a str, &'a str)>, secret: &str) -> String {
    let mut all: Vec<_> = params.into_iter().filter(|(k, _)| !matches!(*k, "format" | "callback")).collect();
    all.sort_by_key(|(k, _)| *k);
    let mut text: String = all.into_iter().flat_map(|(k, v)| [k, v]).collect();
    text.push_str(secret);
    hex(&md5(text.as_bytes()))
}

/// Los parámetros firmados, listos para el cuerpo (`form`) o para la dirección.
pub(crate) fn lastfm_query(mut p: Params, secret: &str, form: bool) -> String {
    if p.get("sk").is_some_and(String::is_empty) {
        p.remove("sk");
    }
    let sign = lastfm_sign(p.iter().map(|(k, v)| (k.as_str(), v.as_str())), secret);
    let mut out = String::new();
    for (k, v) in p.iter().map(|(k, v)| (k.as_str(), v.as_str())).chain([("api_sig", sign.as_str()), ("format", "json")]) {
        if !out.is_empty() {
            out.push('&');
        }
        let (k, v) = if form { (escape(k).replace("%20", "+"), escape(v).replace("%20", "+")) } else { (k.to_owned(), escape(v)) };
        out.push_str(&k);
        out.push('=');
        out.push_str(&v);
    }
    out
}

fn lastfm_call(net: &Net, p: Params, secret: &str, post: bool, ct: &Cancel) -> Result<(u16, Value), NetError> {
    let api = &net.cfg.sites.lastfm;
    let query = lastfm_query(p, secret, post);
    let req = if post { Request::post(api, "application/x-www-form-urlencoded", query.into_bytes()) } else { Request::get(format!("{api}?{query}")) };
    let until = Instant::now() + LIMIT;
    let mut resp = net.send(req.header("User-Agent", net.short_agent()), ct, until)?;
    let text = resp.text(Some(until))?;
    Ok((resp.status, serde_json::from_str(&text).unwrap_or_default()))
}

pub(crate) fn lastfm_result(status: u16, json: &Value) -> Sent {
    match json["error"].as_i64().unwrap_or(0) {
        0 if status == 200 => Sent::Ok,
        0 if matches!(status, 403 | 429 | 500..) => Sent::Retry(format!("Last.fm: error {status}")),
        4 | 9 | 10 | 14 | 26 => Sent::AuthLost(LASTFM_LOST),
        8 | 11 | 16 | 29 => Sent::Retry("Last.fm no responde ahora mismo".into()),
        _ => Sent::Rejected,
    }
}

fn lastfm_error(json: &Value) -> String {
    match json["error"].as_i64().unwrap_or(0) {
        10 | 26 => "Last.fm no reconoce esa API key.",
        13 => "El «Shared secret» no corresponde a esa API key.",
        15 => "El permiso caducó: vuelve a pulsar Conectar.",
        0 => "Last.fm no responde ahora mismo.",
        _ => json["message"].as_str().unwrap_or("Last.fm no aceptó la conexión."),
    }
    .into()
}

// ---------- ListenBrainz ----------

fn listen_json(l: &Listen, with_time: bool, version: &str) -> Value {
    let mut info = json!({ "media_player": "Echoplex", "submission_client": "Echoplex", "submission_client_version": version });
    if l.duration > 0 {
        info["duration_ms"] = json!(i64::from(l.duration) * 1000);
    }
    if l.track_number > 0 {
        info["tracknumber"] = json!(l.track_number);
    }
    if !l.album_artist.is_empty() {
        info["release_artist_name"] = json!(l.album_artist);
    }
    let mut meta = json!({ "artist_name": l.artist, "track_name": l.track });
    if !l.album.is_empty() {
        meta["release_name"] = json!(l.album);
    }
    meta["additional_info"] = info;
    if with_time { json!({ "listened_at": l.played_at, "track_metadata": meta }) } else { json!({ "track_metadata": meta }) }
}

pub(crate) fn listens_json(batch: &[Listen], version: &str) -> Value {
    json!({
        "listen_type": if batch.len() == 1 { "single" } else { "import" },
        "payload": batch.iter().map(|l| listen_json(l, true, version)).collect::<Vec<_>>(),
    })
}

fn listenbrainz_result(status: u16) -> Sent {
    match status {
        200 => Sent::Ok,
        401 => Sent::AuthLost(LISTENBRAINZ_LOST),
        429 | 500.. => Sent::Retry("ListenBrainz no responde ahora mismo".into()),
        _ => Sent::Rejected,
    }
}
