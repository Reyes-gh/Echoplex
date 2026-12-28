//! La conexión, las subidas de carátulas y los límites de Discord van en segundo plano; la interfaz solo llama a
//! [`DiscordPresence::update`] cuando cambia algo del reproductor.

use super::ipc::{DiscordIpc, Event};
use super::upload::DiscordCovers;
use crate::cancel::{Cancel, lock, spawn};
use crate::covers::OnlineCovers;
use crate::http::Request;
use crate::log::DiscordLog;
use crate::net::Net;
use crate::song::Song;
use crate::text::{cut_utf16, escape, squeeze, utf16_len};
use crate::{NetError, time};
use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};
use windows::Win32::System::Threading::{SetEvent, WaitForMultipleObjects};

/// Bytes de la portada de una canción (la imagen de su carpeta o la incrustada).
pub type CoverBytes = Arc<dyn Fn(&Song) -> Option<Vec<u8>> + Send + Sync>;

/// Lo que suena, copiado en el hilo de la interfaz para pasarlo a Discord.
#[derive(Clone, Debug)]
pub struct NowPlaying {
    pub song: Arc<Song>,
    /// Como se enseñan (el título puede ser el nombre del archivo).
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    /// Segundos.
    pub position: f64,
    pub duration: f64,
}

/// Lo que sale en la lista de miembros tras «Escuchando a»: el artista, la canción o Echoplex.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    #[default]
    Artist,
    Title,
    App,
}

const MAX_TEXT: usize = 128;
/// Aplicación «Echoplex» del portal de desarrolladores de Discord: su nombre es el de la tarjeta.
const APPLICATION_ID: &str = "1556108452797878272";
// Discord admite 5 cambios de estado cada 20 s: se agrupan los que lleguen seguidos y se manda el último
const BURST_MAX: usize = 5;
const BURST_WINDOW: Duration = Duration::from_secs(20);
const MIN_GAP: Duration = Duration::from_secs(1);
/// Tras un cambio del reproductor se espera esto por si llega otro (pasar de canción son varios seguidos).
const SETTLE: Duration = Duration::from_millis(400);
const HTTP_LIMIT: Duration = Duration::from_secs(6);

/// Tiempos que las pruebas acortan.
pub(crate) struct Tuning {
    /// En pausa, el estado se mantiene este tiempo y luego se quita.
    pub pause_keep: Duration,
    /// Sin Discord abierto, cada cuánto se vuelve a probar (solo mientras haya algo que enseñar).
    pub retry_delay: Duration,
    /// Al cambiar de canción se espera la carátula como mucho esto antes de mandar el estado: si se manda primero con el logo
    /// y enseguida con la carátula, Discord a menudo se queda con el primero.
    pub cover_wait: Duration,
    /// Tras varios cambios seguidos, el último se vuelve a mandar una vez pasado esto, por si Discord se saltó alguno.
    pub confirm_after: Duration,
    /// Mientras suena, cada cuánto se vuelve a mandar el estado con la carátula recién comprobada y su URL renovada: si Discord
    /// se quedó con una interrogación (pidió la imagen cuando aún no estaba o falló al traerla), la vuelve a pedir.
    pub refresh_every: Duration,
    /// Carátula que no responde (recién subida, sin conexión…): cada cuánto se vuelve a mirar. Mientras, el logo.
    pub cover_recheck: Duration,
    /// Las pruebas sustituyen la comprobación de que una imagen responde.
    #[allow(clippy::type_complexity)]
    pub image_ok: Option<Box<dyn Fn(&str) -> bool + Send + Sync>>,
    /// `%AppData%` (para las carátulas que ya subió foobar2000).
    pub app_data: PathBuf,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            pause_keep: Duration::from_secs(60),
            retry_delay: Duration::from_secs(20),
            cover_wait: Duration::from_secs(5),
            confirm_after: Duration::from_secs(16),
            refresh_every: Duration::from_secs(60),
            cover_recheck: Duration::from_secs(15),
            image_ok: None,
            app_data: std::env::var_os("APPDATA").unwrap_or_default().into(),
        }
    }
}

/// Lo que se quiere enseñar.
struct State {
    enabled: bool,
    show: Show,
    play_state: bool,
    /// Los iconos de sonando/pausa se han encontrado en internet: si no están (sin conexión…), Discord pondría una
    /// interrogación en la esquina, así que se omiten hasta que aparezcan.
    icons_ok: bool,
    np: Option<NowPlaying>,
    /// Marcas de la barra de progreso (ms Unix); solo cambian al saltar, no con el avance normal.
    start_ms: i64,
    end_ms: i64,
    paused_at: Option<Instant>,
    changed_at: Instant,
    /// La última canción que llegó a sonar: una preparada al abrir Echoplex y sin tocar no se anuncia.
    played: Option<Arc<Song>>,
    /// Carátulas manuales (programa de subida del usuario); si no, se buscan en internet.
    manual: bool,
    cover: Cover,
    uploading: Option<String>,
    /// Discord rechazó un estado: se manda sin lo más nuevo (texto de la lista de miembros, botón).
    plain: bool,
    /// Conectado a Discord, y con qué usuario.
    connected: Option<Option<String>>,
    status: String,
    running: bool,
}

/// La carátula de la canción actual.
#[derive(Default)]
struct Cover {
    song: Option<Arc<Song>>,
    /// La URL que se manda: la de la carátula (con su versión) si responde; `None` = el logo.
    url: Option<String>,
    /// La URL de la carátula tal como se encontró, sin versión (`None` = no tiene).
    base: Option<String>,
    /// Versión en la URL que se manda (?v=…): al cambiarla, Discord vuelve a pedir la imagen.
    version: u32,
    /// Cuándo volver a probar la carátula que no respondía.
    retry_at: Option<Instant>,
    /// Desde cuándo se busca (o sube); `None` si ya se sabe.
    pending_since: Option<Instant>,
    /// Se buscó con la canción aún solo en OneDrive: su imagen incrustada no se podía leer sin descargarla. Si no se encontró,
    /// se vuelve a buscar en cuanto termine de bajar.
    from_cloud: bool,
}

fn same(a: &Option<Arc<Song>>, b: &Song) -> bool {
    a.as_ref().is_some_and(|a| a.path == b.path)
}

struct Core {
    net: Arc<Net>,
    tuning: Tuning,
    log: Arc<DiscordLog>,
    covers: DiscordCovers,
    online: OnlineCovers,
    status_changed: Box<dyn Fn(&str) + Send + Sync>,
    st: Mutex<State>,
    wake: Event,
    ct: Cancel,
}

pub struct DiscordPresence(Arc<Core>);

impl DiscordPresence {
    /// `status_changed`: texto para Ajustes (conectado, sin Discord, subiendo…), desde segundo plano.
    pub fn new(net: Arc<Net>, covers: CoverBytes, status_changed: Box<dyn Fn(&str) + Send + Sync>) -> Result<Self, NetError> {
        Self::with(net, covers, status_changed, Tuning::default())
    }

    pub(crate) fn with(net: Arc<Net>, covers: CoverBytes, status_changed: Box<dyn Fn(&str) + Send + Sync>, tuning: Tuning) -> Result<Self, NetError> {
        let wake = Event::new(false).ok_or_else(|| NetError::msg("Windows no puede crear un evento"))?;
        let log = Arc::new(DiscordLog::new(net.file("discord.log")));
        let core = Arc::new_cyclic(|me: &Weak<Core>| {
            let (l1, l2, me) = (log.clone(), log.clone(), me.clone());
            let uploading = Box::new(move |text| {
                if let Some(c) = me.upgrade() {
                    lock(&c.st).uploading = text;
                    c.refresh_status();
                }
            });
            Core {
                covers: DiscordCovers::new(net.clone(), covers, Arc::new(move |t| l1.write(t)), uploading, tuning.app_data.clone()),
                online: OnlineCovers::new(net.clone(), Box::new(move |t| l2.write(t))),
                net,
                tuning,
                log,
                status_changed,
                wake,
                ct: Cancel::new(),
                st: Mutex::new(State {
                    enabled: false,
                    show: Show::Artist,
                    play_state: true,
                    icons_ok: false,
                    np: None,
                    start_ms: 0,
                    end_ms: 0,
                    paused_at: None,
                    changed_at: Instant::now(),
                    played: None,
                    manual: false,
                    cover: Cover::default(),
                    uploading: None,
                    plain: false,
                    connected: None,
                    status: String::new(),
                    running: false,
                }),
            }
        });
        Ok(DiscordPresence(core))
    }

    pub fn status(&self) -> String {
        lock(&self.0.st).status.clone()
    }

    pub fn enabled(&self) -> bool {
        lock(&self.0.st).enabled
    }

    pub fn set_enabled(&self, on: bool) {
        {
            let mut st = lock(&self.0.st);
            if st.enabled == on {
                return;
            }
            st.enabled = on;
            if on {
                self.0.start_cover_if_new(&mut st);
            }
            if !st.running {
                let me = self.0.clone();
                st.running = spawn("discord", move || Loop::new(me).run());
            }
        }
        self.0.refresh_status();
        self.0.signal();
    }

    pub fn show(&self) -> Show {
        lock(&self.0.st).show
    }

    pub fn set_show(&self, show: Show) {
        lock(&self.0.st).show = show;
        self.0.signal();
    }

    /// Icono de sonando / en pausa en la esquina de la carátula (sin él se ve la carátula entera).
    pub fn set_show_play_state(&self, on: bool) {
        lock(&self.0.st).play_state = on;
        self.0.signal();
    }

    pub fn upload_command(&self) -> Option<String> {
        self.0.covers.command()
    }

    /// Programa de subida de carátulas (como el de foo_discord_rich); vacío = sin subidas.
    pub fn set_upload_command(&self, command: Option<&str>) {
        self.0.covers.set_command(command);
        let mut st = lock(&self.0.st);
        // con programa nuevo, la canción actual vuelve a intentarlo
        if st.cover.url.is_none() {
            st.cover.song = None;
        }
        if st.enabled {
            self.0.start_cover_if_new(&mut st);
        }
    }

    pub fn manual_covers(&self) -> bool {
        lock(&self.0.st).manual
    }

    /// Carátulas manuales: se suben con el programa del usuario (y se guardan en su JSON local). Sin ellas, se buscan en
    /// internet por artista y álbum.
    pub fn set_manual_covers(&self, on: bool) {
        {
            let mut st = lock(&self.0.st);
            if st.manual == on {
                return;
            }
            st.manual = on;
            // la canción que suena busca otra vez su carátula con el modo nuevo
            st.cover.song = None;
            if st.enabled {
                self.0.start_cover_if_new(&mut st);
            }
        }
        self.0.signal();
    }

    /// Lo que suena ahora (`None` = nada). Desde el hilo de la interfaz, tantas veces como cambie; aquí se filtra.
    pub fn update(&self, np: Option<NowPlaying>) {
        {
            let mut guard = lock(&self.0.st);
            let st = &mut *guard;
            let old = st.np.take();
            let Some(np) = np else {
                if old.is_some() {
                    st.paused_at = None;
                    st.changed_at = Instant::now();
                    drop(guard);
                    self.0.signal();
                }
                return;
            };
            let mut changed = old.is_none_or(|o| {
                o.song.path != np.song.path || o.playing != np.playing || o.title != np.title || o.artist != np.artist || o.album != np.album
            });
            if np.playing {
                st.played = Some(np.song.clone());
                st.paused_at = None;
                // barra de progreso: se recoloca si salta (búsqueda, otra canción, reanudar) o cambia la duración
                let start = time::unix_ms() - (np.position * 1000.0) as i64;
                let end = if np.duration > 0.0 { start + (np.duration * 1000.0) as i64 } else { 0 };
                if changed
                    || (start - st.start_ms).abs() > 2000
                    || (end == 0) != (st.end_ms == 0)
                    || ((end - start) - (st.end_ms - st.start_ms)).abs() > 1000
                {
                    (st.start_ms, st.end_ms) = (start, end);
                    changed = true;
                }
            } else if changed {
                st.paused_at = Some(Instant::now());
            }
            // la canción que suena acaba de bajar de OneDrive y al empezar no se encontró su carátula (la incrustada no se
            // podía leer): toca buscarla otra vez, ya con el archivo y sus etiquetas
            let c = &mut st.cover;
            if c.from_cloud && !np.song.is_cloud && same(&c.song, &np.song) && c.base.is_none() && c.pending_since.is_none() {
                c.song = None;
            }
            st.np = Some(np);
            if st.enabled {
                self.0.start_cover_if_new(st);
            }
            if !changed {
                return;
            }
            st.changed_at = Instant::now();
        }
        self.0.signal();
    }

    /// Hay programa de subida: se puede forzar que se vuelvan a subir las carátulas.
    pub fn can_upload(&self) -> bool {
        self.manual_covers() && self.0.covers.command().is_some()
    }

    /// Vuelve a subir las carátulas de estas canciones (cambiaste la imagen y Discord seguía con la vieja): cuántas se
    /// subieron y cuántas fallaron. Si suena una de ellas, su estado cambia ya a la carátula nueva. Tarda: fuera del hilo de
    /// la interfaz.
    pub fn refresh_covers(&self, songs: &[Arc<Song>]) -> Result<(usize, usize), NetError> {
        let result = self.0.covers.refresh(songs, &self.0.ct)?;
        {
            let mut st = lock(&self.0.st);
            if st.np.as_ref().is_some_and(|np| songs.iter().any(|s| s.path == np.song.path)) {
                st.cover.song = None;
                if st.enabled {
                    self.0.start_cover_if_new(&mut st);
                }
            }
        }
        self.0.signal();
        Ok(result)
    }

    /// Al cerrar el programa: se corta todo, y al cerrarse la tubería Discord quita el estado.
    pub fn stop(&self) {
        self.0.ct.cancel();
        self.0.signal();
    }
}

impl Drop for DiscordPresence {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Core {
    fn signal(&self) {
        let _ = unsafe { SetEvent(self.wake.0) };
    }

    fn logo(&self) -> String {
        // para fondos oscuros (Discord suele estar en oscuro)
        format!("{}/echoplex-logo-light.png", self.net.cfg.sites.assets)
    }
    fn playing_icon(&self) -> String {
        format!("{}/discord-playing.png", self.net.cfg.sites.assets)
    }
    fn paused_icon(&self) -> String {
        format!("{}/discord-paused.png", self.net.cfg.sites.assets)
    }

    /// Busca la URL de la carátula de lo que suena (ya subida, de foobar2000 o subiéndola), si no se está buscando ya.
    fn start_cover_if_new(self: &Arc<Self>, st: &mut State) {
        let Some(np) = st.np.as_ref().filter(|n| n.playing && !same(&st.cover.song, &n.song)) else { return };
        let (song, album, title, manual) = (np.song.clone(), np.album.clone(), np.title.clone(), st.manual);
        st.cover = Cover { song: Some(song.clone()), pending_since: Some(Instant::now()), from_cloud: song.is_cloud, ..Default::default() };
        let me = self.clone();
        let started = spawn("caratula", move || {
            let found = if manual { me.covers.resolve(&song, &album, &me.ct) } else { me.online.find(song.primary_artist(), &album, &title, &me.ct) };
            let Ok(url) = found else { return }; // cancelado: se está cerrando
            // recién subida, la imagen puede tardar un poco en estar: si Discord la pide antes, enseña una interrogación
            let ok = url.as_ref().is_some_and(|u| me.image_ok(u));
            {
                let mut st = lock(&me.st);
                // ya suena otra (o se volvió a buscar con otro modo)
                if !same(&st.cover.song, &song) || st.manual != manual {
                    return;
                }
                let c = &mut st.cover;
                c.retry_at = (url.is_some() && !ok).then(|| Instant::now() + me.tuning.cover_recheck);
                c.url = url.clone().filter(|_| ok);
                c.base = url.clone();
                c.pending_since = None;
            }
            if let Some(u) = url.filter(|_| !ok) {
                me.log.write(&format!("La carátula aún no responde ({u}): el logo hasta que esté"));
            }
            me.signal();
        });
        if !started {
            st.cover.pending_since = None;
        }
    }

    /// ¿Responde la imagen (como la pedirá Discord)? Sin cuerpo: basta con la respuesta.
    fn image_ok(&self, url: &str) -> bool {
        if let Some(fake) = &self.tuning.image_ok {
            return fake(url);
        }
        let resp = self.net.send(Request::get(url), &self.ct, Instant::now() + HTTP_LIMIT);
        resp.is_ok_and(|r| r.ok() && r.media_type().is_none_or(|t| t.starts_with("image/")))
    }

    // ---------- estado para Ajustes ----------

    fn refresh_status(&self) {
        let text = {
            let st = lock(&self.st);
            if !st.enabled {
                "Desactivado".into()
            } else if let Some(u) = &st.uploading {
                u.clone()
            } else {
                match &st.connected {
                    Some(Some(user)) => format!("Conectado a Discord como {user}"),
                    Some(None) => "Conectado a Discord".into(),
                    None if st.announced().is_some() => "Discord no está abierto: se vuelve a probar cada poco".into(),
                    None => "Se conectará con Discord al reproducir".into(),
                }
            }
        };
        self.set_status(text);
    }

    fn set_status(&self, text: String) {
        {
            let mut st = lock(&self.st);
            if st.status == text {
                return;
            }
            st.status.clone_from(&text);
        }
        (self.status_changed)(&text);
    }
}

impl State {
    /// Lo que hay en el reproductor, si llegó a sonar.
    fn announced(&self) -> Option<&NowPlaying> {
        self.np.as_ref().filter(|n| same(&self.played, &n.song))
    }

    /// Lo que suena y su carátula, si es la suya y tiene una.
    fn playing_cover(&self) -> Option<(&NowPlaying, &str)> {
        let np = self.np.as_ref().filter(|n| self.enabled && n.playing && same(&self.cover.song, &n.song))?;
        Some((np, self.cover.base.as_deref()?))
    }
}

/// Lo que lleva el hilo de Discord: lo enviado y cuándo toca lo siguiente.
struct Loop {
    core: Arc<Core>,
    ipc: DiscordIpc,
    sends: VecDeque<Instant>,
    sent: Option<String>,
    /// Discord dijo que iba demasiado rápido: se vuelve a intentar más tarde.
    slow_down: bool,
    /// Cuándo toca renovar la carátula que se enseña (desde el último envío).
    next_refresh: Instant,
    /// El próximo envío solo renueva la carátula: no hace falta apuntarlo en el registro.
    quiet: bool,
    icons_next: Instant,
    next_connect: Instant,
    /// Cuándo volver a mandar el último estado (tras varios seguidos, o si Discord pidió calma).
    confirm_at: Option<Instant>,
    last_error: String,
}

/// El estado que debería verse ahora.
struct Desired {
    activity: Option<Value>,
    /// Cuándo volver a mirarlo aunque no cambie nada.
    recheck: Option<Instant>,
    /// Hay que esperar antes de mandarlo (la carátula de la canción nueva está a punto de llegar).
    hold: bool,
}

fn earlier(a: &mut Option<Instant>, b: Instant) {
    *a = Some(a.map_or(b, |a| a.min(b)));
}

impl Loop {
    fn new(core: Arc<Core>) -> Self {
        let now = Instant::now();
        Loop {
            ipc: DiscordIpc::new(&core.net.cfg.sites.discord_pipe),
            core,
            sends: VecDeque::new(),
            sent: None,
            slow_down: false,
            next_refresh: now,
            quiet: false,
            icons_next: now,
            next_connect: now,
            confirm_at: None,
            last_error: String::new(),
        }
    }

    fn st(&self) -> MutexGuard<'_, State> {
        lock(&self.core.st)
    }

    /// Duerme hasta que cambie algo del reproductor, Discord diga algo o llegue la hora de lo siguiente.
    fn run(mut self) {
        while !self.core.ct.is_cancelled() {
            self.listen();
            let next = match self.step() {
                Ok(next) => next,
                Err(e) => {
                    self.core.log.write(&format!("Error con Discord: {e}"));
                    self.disconnect();
                    self.core.refresh_status();
                    Some(Instant::now() + Duration::from_secs(5))
                }
            };
            // redondeado hacia arriba: despertarse un poco antes sería dar una vuelta de más
            let ms = next.map_or(u32::MAX, |t| t.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000).min(i32::MAX as u128) as u32);
            let mut events = vec![self.core.wake.0];
            events.extend(self.ipc.event());
            unsafe { WaitForMultipleObjects(&events, false, ms) };
        }
        self.st().running = false;
    }

    fn disconnect(&mut self) {
        self.ipc.close();
        self.st().connected = None;
    }

    /// Lo que haya dicho Discord.
    fn listen(&mut self) {
        let errors = match self.ipc.poll() {
            Ok(e) => e,
            Err(_) => {
                self.core.log.write("Discord cerró la conexión");
                self.disconnect();
                self.core.refresh_status();
                return;
            }
        };
        for message in errors {
            self.core.log.write(&format!("Discord rechazó el estado: {message}"));
            let low = message.to_ascii_lowercase();
            if low.contains("rate") || low.contains("limit") {
                self.slow_down = true; // demasiado rápido: no es culpa del contenido, se vuelve a mandar en un rato
            } else if !std::mem::replace(&mut self.st().plain, true) {
                self.sent = None; // se reintenta con lo básico
            } else {
                self.core.set_status(format!("Discord rechazó el estado: {message}"));
            }
        }
    }

    fn step(&mut self) -> Result<Option<Instant>, String> {
        let mut next = None;
        if self.st().enabled && Instant::now() >= self.icons_next {
            self.check_icons();
        }
        self.maintain_cover();
        let quiet = std::mem::take(&mut self.quiet); // solo vale para lo que se mande ahora mismo
        let want = self.desired();
        if want.activity.is_some() {
            earlier(&mut next, self.icons_next); // por si los iconos aparecen
        }
        if let Some(t) = want.recheck {
            earlier(&mut next, t);
        }
        if std::mem::take(&mut self.slow_down) {
            self.confirm_at = Some(Instant::now() + self.core.tuning.confirm_after); // Discord pidió calma: se repite en un rato
        }
        if !want.hold {
            self.deliver(want.activity, quiet, &mut next)?;
        }
        // después de enviar: el envío fija cuándo toca renovar la carátula
        if let Some(t) = self.next_cover_check() {
            earlier(&mut next, t);
        }
        self.core.refresh_status();
        Ok(next)
    }

    fn deliver(&mut self, activity: Option<Value>, quiet: bool, next: &mut Option<Instant>) -> Result<(), String> {
        let json = activity.as_ref().map(Value::to_string);
        if !self.ipc.is_connected() {
            self.sent = None; // tras reconectar hay que volver a mandarlo
            self.confirm_at = None;
            if json.is_some() {
                if Instant::now() >= self.next_connect {
                    self.connect();
                }
                if !self.ipc.is_connected() {
                    earlier(next, self.next_connect);
                }
            }
        }
        // tras varios cambios seguidos, el último se repite una vez: Discord a veces se salta alguno
        let mut again = false;
        if let Some(c) = self.confirm_at.filter(|_| self.ipc.is_connected()) {
            again = Instant::now() >= c;
            if !again {
                earlier(next, c);
            }
        }
        if self.ipc.is_connected() && (json != self.sent || again) {
            match self.send_at() {
                Some(t) => earlier(next, t),
                None => {
                    let now = Instant::now();
                    let burst = self.sends.back().is_some_and(|t| now - *t < BURST_WINDOW);
                    self.ipc.send(&set_activity(activity.as_ref()))?;
                    self.sends.push_back(now);
                    self.sent.clone_from(&json);
                    self.next_refresh = now + self.core.tuning.refresh_every;
                    if !quiet || again {
                        self.log_send(activity.as_ref(), again);
                    }
                    // la repetición no programa otra; un cambio seguido de otro sí
                    self.confirm_at = (burst && !again).then(|| now + self.core.tuning.confirm_after);
                    if let Some(t) = self.confirm_at {
                        earlier(next, t);
                    }
                }
            }
        }
        // desactivado y ya sin nada en Discord: no hace falta seguir conectado (al cerrar, Discord lo quita igualmente)
        if json.is_none() && self.sent.is_none() && self.ipc.is_connected() && !self.st().enabled {
            self.confirm_at = None;
            self.disconnect();
        }
        Ok(())
    }

    fn connect(&mut self) {
        match self.ipc.connect(APPLICATION_ID) {
            Ok(()) => {
                let user = self.ipc.user.clone();
                self.core.log.write(&format!("Conectado a Discord{}", user.as_ref().map(|u| format!(" ({u})")).unwrap_or_default()));
                self.st().connected = Some(user);
                self.last_error.clear();
            }
            Err(e) => {
                self.next_connect = Instant::now() + self.core.tuning.retry_delay;
                if e != self.last_error {
                    self.core.log.write(&format!("Sin conexión con Discord: {e}"));
                }
                self.last_error = e;
            }
        }
    }

    /// ¿Están los iconos de sonando/pausa en internet? Si no, se vuelve a mirar cada 10 minutos (aparecen solos en cuanto se
    /// suben); si sí, cada pocas horas.
    fn check_icons(&mut self) {
        let c = &self.core;
        let ok = [c.playing_icon(), c.paused_icon()].into_iter().all(|url| {
            let req = Request { method: "HEAD", url, headers: Vec::new(), body: None };
            c.net.send(req, &c.ct, Instant::now() + HTTP_LIMIT).is_ok_and(|r| r.ok())
        });
        self.icons_next = Instant::now() + Duration::from_secs(if ok { 6 * 3600 } else { 600 });
        if std::mem::replace(&mut self.st().icons_ok, ok) != ok {
            c.log.write(if ok { "Iconos de sonando/pausa disponibles" } else { "Los iconos de sonando/pausa aún no están en internet: se omiten" });
        }
    }

    /// Mientras suena: vuelve a probar la carátula que no respondía y, cada cierto tiempo, renueva la que se enseña (comprobando
    /// que sigue respondiendo) para que Discord la vuelva a pedir. Si deja de responder, el logo hasta que vuelva.
    fn maintain_cover(&mut self) {
        let now = Instant::now();
        let (url, song, version, refresh) = {
            let st = self.st();
            let Some((np, base)) = st.playing_cover() else { return };
            let retry = st.cover.retry_at.is_some_and(|t| now >= t);
            let refresh = st.cover.url.is_some() && self.ipc.is_connected() && self.sent.is_some() && now >= self.next_refresh;
            if !retry && !refresh {
                return;
            }
            (base.to_owned(), np.song.clone(), st.cover.version + 1, refresh)
        };
        if refresh {
            // la siguiente cuenta desde ahora, aunque el envío espere al límite de Discord o no cambie nada
            self.next_refresh = now + self.core.tuning.refresh_every;
        }
        // la URL renovada; si ese servidor no la acepta, la de siempre
        let renewed = with_version(&url, version);
        let shown = if self.core.image_ok(&renewed) {
            Some(renewed)
        } else if renewed != url && self.core.image_ok(&url) {
            Some(url.clone())
        } else {
            None
        };
        let (recovered, lost) = {
            let mut st = self.st();
            let c = &mut st.cover;
            if !same(&c.song, &song) || c.base.as_deref() != Some(&url) {
                return; // cambió de canción mientras tanto
            }
            let had = c.url.is_some();
            if shown.as_ref().is_some_and(|s| *s != url) {
                c.version = version;
            }
            c.retry_at = shown.is_none().then(|| Instant::now() + self.core.tuning.cover_recheck);
            c.url = shown;
            (!had && c.url.is_some(), had && c.url.is_none())
        };
        self.quiet = refresh && !recovered && !lost;
        if recovered {
            self.core.log.write(&format!("La carátula ya responde: {url}"));
        }
        if lost {
            self.core.log.write(&format!("La carátula ha dejado de responder ({url}): el logo hasta que vuelva"));
        }
    }

    /// Cuándo toca volver a probar o renovar la carátula de lo que suena.
    fn next_cover_check(&self) -> Option<Instant> {
        let st = self.st();
        st.playing_cover()?;
        let mut next = st.cover.retry_at;
        if st.cover.url.is_some() && self.sent.is_some() && self.ipc.is_connected() {
            earlier(&mut next, self.next_refresh);
        }
        next
    }

    /// Una línea por estado mandado (para ver en discord.log qué recibió Discord y cuándo).
    fn log_send(&self, activity: Option<&Value>, again: bool) {
        let what = match activity {
            None => "quitado".to_owned(),
            Some(a) => format!(
                "{} — {}{}{}",
                a["details"].as_str().unwrap_or(""),
                a["state"].as_str().unwrap_or("?"),
                if a.get("timestamps").is_none() { " · en pausa" } else { "" },
                if a["assets"]["large_image"].as_str() == Some(&self.core.logo()) { " · logo" } else { " · carátula" }
            ),
        };
        self.core.log.write(&if again { format!("Estado (repetido por si acaso): {what}") } else { format!("Estado: {what}") });
    }

    /// Cuándo se puede mandar (`None` = ya): que el reproductor se asiente (al pasar de canción hay un instante sin sonar que no
    /// debe quitar el estado) y no pasarse del límite de Discord.
    fn send_at(&mut self) -> Option<Instant> {
        let now = Instant::now();
        let mut at = self.st().changed_at + SETTLE;
        while self.sends.front().is_some_and(|t| now - *t > BURST_WINDOW) {
            self.sends.pop_front();
        }
        if self.sends.len() >= BURST_MAX {
            at = at.max(self.sends[0] + BURST_WINDOW); // 5 cada 20 s
        }
        if let Some(t) = self.sends.back() {
            at = at.max(*t + MIN_GAP); // y al menos 1 s entre uno y otro
        }
        (at > now).then_some(at)
    }

    fn desired(&self) -> Desired {
        let st = self.st();
        let nothing = Desired { activity: None, recheck: None, hold: false };
        let Some(np) = st.announced().filter(|_| st.enabled) else { return nothing };
        let mut recheck = None;
        if !np.playing {
            let until = st.paused_at.unwrap_or_else(Instant::now) + self.core.tuning.pause_keep;
            if Instant::now() >= until {
                return nothing;
            }
            recheck = Some(until);
        } else if same(&st.cover.song, &np.song) && st.cover.url.is_none() {
            // canción nueva cuya carátula aún se busca o se sube: mejor un solo cambio con todo que logo y luego carátula
            if let Some(until) = st.cover.pending_since.map(|t| t + self.core.tuning.cover_wait).filter(|t| Instant::now() < *t) {
                return Desired { activity: None, recheck: Some(until), hold: true };
            }
        }
        Desired { activity: Some(self.build(&st, np)), recheck, hold: false }
    }

    fn build(&self, st: &State, np: &NowPlaying) -> Value {
        let title = clean(&np.title).or_else(|| clean(np.song.file_title())).unwrap_or_else(|| "Sin título".into());
        let (artist, album) = (clean(&np.artist), clean(&np.album));
        let mut a = Map::new();
        a.insert("type".into(), json!(2)); // «Escuchando a»
        if !st.plain {
            // qué va tras «Escuchando a» en la lista de miembros: 0 = Echoplex, 1 = state (artista), 2 = details (canción)
            let display = match st.show {
                Show::App => 0,
                Show::Artist if artist.is_some() => 1,
                _ => 2,
            };
            a.insert("status_display_type".into(), json!(display));
        }
        a.insert("details".into(), json!(fit(&title)));
        if let Some(x) = &artist {
            a.insert("state".into(), json!(fit(x)));
        }
        if np.playing {
            let mut t = json!({ "start": st.start_ms });
            if st.end_ms > st.start_ms {
                t["end"] = json!(st.end_ms);
            }
            a.insert("timestamps".into(), t);
        }
        let cover = st.cover.url.clone().filter(|_| same(&st.cover.song, &np.song));
        let mut assets = json!({ "large_image": cover.unwrap_or_else(|| self.core.logo()) });
        if let Some(x) = album {
            assets["large_text"] = json!(fit(&x));
        }
        if st.play_state && st.icons_ok {
            assets["small_image"] = json!(if np.playing { self.core.playing_icon() } else { self.core.paused_icon() });
            assets["small_text"] = json!(if np.playing { "Reproduciendo" } else { "En pausa" });
        }
        a.insert("assets".into(), assets);
        if !st.plain {
            let query = artist.map_or(title.clone(), |x| format!("{x} {title}"));
            let url = format!("https://www.youtube.com/results?search_query={}", escape(&query));
            a.insert("buttons".into(), json!([{ "label": "Buscar en YouTube", "url": url }]));
        }
        Value::Object(a)
    }
}

fn set_activity(activity: Option<&Value>) -> Value {
    let mut args = json!({ "pid": std::process::id() }); // Discord lo quita solo si Echoplex se cierra
    if let Some(a) = activity {
        args["activity"] = a.clone();
    }
    // basta con que no se repita: Discord lo devuelve en su respuesta
    json!({ "cmd": "SET_ACTIVITY", "args": args, "nonce": format!("{:x}-{:x}", std::process::id(), time::now()) })
}

/// La URL con su versión (?v=…). Las que ya llevan parámetros se dejan como están, por si van firmadas.
fn with_version(url: &str, version: u32) -> String {
    if version == 0 || url.contains('?') { url.to_owned() } else { format!("{url}?v={version}") }
}

pub(crate) fn clean(s: &str) -> Option<String> {
    Some(squeeze(s)).filter(|s| !s.is_empty())
}

/// Discord pide textos de 2 a 128 caracteres.
pub(crate) fn fit(s: &str) -> String {
    match utf16_len(s) {
        0..=1 => format!("{s}⠀"), // relleno invisible para títulos de una letra
        2..=MAX_TEXT => s.to_owned(),
        _ => format!("{}…", cut_utf16(s, MAX_TEXT - 1).trim_end()),
    }
}
