//! Lo común a todas las peticiones: quién es Echoplex, a dónde se pregunta y dónde se guardan los datos.

use crate::cancel::Cancel;
use crate::http::{self, Request, Response};
use crate::onedrive::OneDrive;
use crate::{NetError, time};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Dónde se publica Echoplex.
pub const REPOSITORY: &str = "Reyes-gh/echoplex";

pub type Trace = Arc<dyn Fn(&str) + Send + Sync>;

/// Las direcciones de los servicios. Solo las cambian las pruebas (a un servidor falso en este PC).
#[derive(Clone, Debug)]
pub struct Sites {
    /// Servidores cuyas direcciones se tratan como de Google Drive.
    pub drive_hosts: Vec<String>,
    pub drive: String,
    pub drive_download: String,
    pub onedrive_api: String,
    pub onedrive_host: String,
    pub onedrive_token: String,
    pub deezer: String,
    pub itunes: String,
    pub lrclib: String,
    pub lastfm: String,
    pub listenbrainz: String,
    pub releases: String,
    /// Las imágenes de Echoplex que enseña Discord.
    pub assets: String,
    /// Nombre de las tuberías de Discord, sin el número.
    pub discord_pipe: String,
}

impl Default for Sites {
    fn default() -> Self {
        Sites {
            drive_hosts: vec!["drive.google.com".into(), "docs.google.com".into()],
            drive: "https://drive.google.com".into(),
            drive_download: "https://drive.usercontent.google.com".into(),
            onedrive_api: "https://my.microsoftpersonalcontent.com/_api/v2.0".into(),
            onedrive_host: "my.microsoftpersonalcontent.com".into(),
            onedrive_token: "https://api-badgerp.svc.ms/v1.0/token".into(),
            deezer: "https://api.deezer.com".into(),
            itunes: "https://itunes.apple.com".into(),
            lrclib: "https://lrclib.net/api".into(),
            lastfm: "https://ws.audioscrobbler.com/2.0/".into(),
            listenbrainz: "https://api.listenbrainz.org/1/".into(),
            releases: format!("https://api.github.com/repos/{REPOSITORY}/releases/latest"),
            assets: format!("https://raw.githubusercontent.com/{REPOSITORY}/main/Assets"),
            discord_pipe: "discord-ipc-".into(),
        }
    }
}

pub struct Config {
    /// `%LocalAppData%\Echoplex` (o la carpeta de `ECHOPLEX_DATA`).
    pub data_dir: PathBuf,
    /// La carpeta con la que se nombran las canciones en línea en lo guardado (etiquetas, favoritas, listas…); `None`: `online`
    /// en la de datos. Con una copia de los datos en otro sitio tiene que ser la de los originales, o no se reconoce ninguna.
    pub online_names: Option<String>,
    /// La versión del programa: con ella se presenta a los servicios.
    pub version: (u32, u32, u32),
    /// Una línea por cada cosa que pasa con las carpetas en línea (para `online.log`).
    pub trace: Option<Trace>,
    pub sites: Sites,
}

impl Config {
    pub fn new(data_dir: impl Into<PathBuf>, version: (u32, u32, u32)) -> Self {
        Config { data_dir: data_dir.into(), online_names: None, version, trace: None, sites: Sites::default() }
    }
}

/// Se crea uno al arrancar y lo comparten todos los servicios.
pub struct Net {
    pub(crate) cfg: Config,
    pub(crate) onedrive: OneDrive,
}

const RETRIES: u32 = 4;
const CONNECTION_RETRIES: u32 = 2;

impl Net {
    pub fn new(cfg: Config) -> Arc<Net> {
        Arc::new(Net { onedrive: OneDrive::new(&cfg), cfg })
    }

    pub fn sites(&self) -> &Sites {
        &self.cfg.sites
    }

    pub(crate) fn file(&self, name: &str) -> PathBuf {
        self.cfg.data_dir.join(name)
    }

    pub fn version_text(&self) -> String {
        let (a, b, c) = self.cfg.version;
        format!("{a}.{b}.{c}")
    }

    /// Solo se compone la línea si alguien la va a guardar.
    pub(crate) fn trace(&self, line: impl FnOnce() -> String) {
        if let Some(t) = &self.cfg.trace {
            t(&line());
        }
    }

    pub(crate) fn short_agent(&self) -> String {
        format!("Echoplex/{}", self.version_text())
    }

    /// Los servicios gratuitos piden identificar la aplicación: nombre, versión y dirección del proyecto.
    fn agent(&self) -> String {
        format!("Echoplex/{} (+https://github.com/{REPOSITORY})", self.version_text())
    }

    /// Una petición normal, presentándose, con un límite para la respuesta entera.
    pub(crate) fn send(&self, req: Request, ct: &Cancel, until: Instant) -> Result<Response, NetError> {
        http::send(&self.named(req), ct, Some(until))
    }

    fn named(&self, req: Request) -> Request {
        if req.has("User-Agent") { req } else { req.header("User-Agent", self.agent()) }
    }

    /// Lo que pasa por todas las peticiones de las carpetas en línea: pone el permiso de invitado de OneDrive a las que lo
    /// necesitan (y, si OneDrive lo rechaza porque caducó o el enlace no estaba canjeado, pide otro y repite una vez); si el
    /// servidor pide calma (429/503, pasa al leer miles de canciones seguidas), espera lo que diga y repite; y si se corta
    /// la conexión, lo vuelve a intentar (un corte suelto no tumba un listado de cientos de carpetas).
    pub(crate) fn send_online(&self, req: Request, ct: &Cancel, until: Option<Instant>) -> Result<Response, NetError> {
        let req = self.named(req);
        let mut resp = self.send_once(&req, ct, until)?;
        for attempt in 1..=RETRIES {
            if req.body.is_some() || !matches!(resp.status, 429 | 503) {
                break;
            }
            let wait = retry_after(&resp).unwrap_or(f64::from(1u32 << attempt)).clamp(0.5, 20.0);
            let host = std::mem::take(&mut resp.url.host);
            drop(resp);
            self.trace(|| format!("{host} pide esperar {wait:.1} s (intento {attempt} de {RETRIES})"));
            pause(Duration::from_secs_f64(wait), ct, until)?;
            resp = self.send_once(&req, ct, until)?;
        }
        Ok(resp)
    }

    fn send_once(&self, req: &Request, ct: &Cancel, until: Option<Instant>) -> Result<Response, NetError> {
        let mut attempt = 1;
        loop {
            match self.send_authorized(req, ct, until) {
                Err(NetError::Connection(why)) if attempt <= CONNECTION_RETRIES && req.body.is_none() => {
                    self.trace(|| format!("se cortó la conexión ({why}), otra vez (intento {attempt} de {CONNECTION_RETRIES})"));
                    pause(Duration::from_millis(600 * u64::from(attempt)), ct, until)?;
                    attempt += 1;
                }
                other => return other,
            }
        }
    }

    fn send_authorized(&self, req: &Request, ct: &Cancel, until: Option<Instant>) -> Result<Response, NetError> {
        // el permiso que ya trae (al canjear un enlace) se respeta tal cual
        let ours = crate::url::Url::parse(&req.url).is_some_and(|u| u.is_host(&self.cfg.sites.onedrive_host));
        if !ours || req.has("Authorization") {
            return http::send(req, ct, until);
        }
        let with = |token: String| {
            let mut headers = req.headers.clone();
            headers.push(("Authorization", format!("Badger {token}")));
            Request { method: req.method, url: req.url.clone(), headers, body: req.body.clone() }
        };
        let resp = http::send(&with(self.onedrive.token(self, false, ct, until)?), ct, until)?;
        if !matches!(resp.status, 401 | 403) || req.body.is_some() {
            return Ok(resp);
        }
        drop(resp);
        http::send(&with(self.onedrive.token(self, true, ct, until)?), ct, until)
    }
}

/// Duerme, sin pasarse del plazo de quien espera.
pub(crate) fn pause(time: Duration, ct: &Cancel, until: Option<Instant>) -> Result<(), NetError> {
    let left = until.map(|u| u.saturating_duration_since(Instant::now()));
    if ct.sleep(left.map_or(time, |l| l.min(time))) {
        return Err(NetError::Cancelled);
    }
    if left.is_some_and(|l| l < time) { Err(NetError::Timeout) } else { Ok(()) }
}

/// Segundos que pide esperar el servidor (un número o una fecha).
pub(crate) fn retry_after(resp: &Response) -> Option<f64> {
    let v = resp.header("Retry-After")?.trim();
    match v.parse::<u32>() {
        Ok(s) => Some(f64::from(s)),
        Err(_) => Some((time::from_http(v)? - time::now()) as f64 / time::SECOND as f64),
    }
}

/// A un temporal, hasta el disco, y luego a su sitio: ni un cierre a medias ni un apagón dejan el archivo roto.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // cada uno el suyo: dos a la vez con el mismo archivo no se mezclan
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let write = || {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    };
    write().inspect_err(|_| _ = std::fs::remove_file(&tmp))
}

/// Un archivo de texto como lo lee .NET (con o sin marca de UTF-8).
pub(crate) fn read_text(path: &Path) -> std::io::Result<String> {
    std::fs::read(path).map(http::decode)
}
