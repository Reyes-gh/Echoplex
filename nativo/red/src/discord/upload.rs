//! URL de la carátula para Discord, que solo enseña imágenes que estén en internet. En este orden:
//!   1. las que ya se subieron, reconocidas por el contenido de la imagen (cada portada distinta se sube una vez, aunque dos
//!      álbumes se llamen igual o cada canción suelta traiga la suya),
//!   2. las que subió foo_discord_rich (su JSON álbum → URL), si se usa en este PC,
//!   3. si hay programa de subida, la imagen original tal cual (sin reducir ni recomprimir), que se le pasa como a
//!      foo_discord_rich: la ruta por la entrada estándar y la URL de vuelta por la salida.

use super::presence::CoverBytes;
use crate::cancel::{Cancel, Gate, lock};
use crate::net::{Net, read_text, write_atomic};
use crate::process::{self, Failure};
use crate::song::Song;
use crate::text::{self, extension, hex, sha256, utf16_len};
use crate::url::Url;
use crate::{NetError, image};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const UPLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const FOOBAR_RECHECK: Duration = Duration::from_secs(30);
/// Canciones que se miran como mucho al volver a subir, y carátulas distintas que se suben.
const MAX_REFRESH_SONGS: usize = 400;
const MAX_REFRESH_COVERS: usize = 25;

/// Una carátula subida: su URL y, para que el JSON se entienda al abrirlo, de qué álbum es.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Entry {
    #[serde(skip_serializing_if = "Option::is_none")]
    album: Option<String>,
    url: String,
    /// Subida por Echoplex con la imagen original (desde la 1.1.14).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    original: bool,
    #[serde(flatten)]
    other: Map<String, Value>,
}

impl Entry {
    /// La subió reducida (JPEG de 512 px) una versión anterior: se reconoce por el nombre que le daba Echoplex,
    /// echoplex_<huella>….jpg. Se vuelve a subir la original la próxima vez que suene.
    fn reduced(&self) -> bool {
        let name = self.url.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
        let hash = name.strip_prefix("echoplex_").filter(|n| n.ends_with(".jpg")).and_then(|n| n.as_bytes().get(..16));
        !self.original && hash.is_some_and(|h| h.iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')))
    }
}

#[derive(Default)]
struct Foobar {
    /// Álbum (en minúsculas) → URL.
    urls: HashMap<String, String>,
    file: Option<(PathBuf, SystemTime)>,
    checked: Option<Instant>,
}

#[derive(Default)]
struct State {
    urls: Option<Map<String, Value>>,
    command: Option<String>,
    /// Imágenes cuya subida falló: no se reintentan hasta que cambie el programa (o se reinicie Echoplex).
    failed: HashSet<String>,
    foobar: Foobar,
}

pub(super) struct DiscordCovers {
    net: Arc<Net>,
    bytes: CoverBytes,
    log: Arc<dyn Fn(&str) + Send + Sync>,
    /// Empieza (texto) o acaba (`None`) una subida.
    uploading: Box<dyn Fn(Option<String>) + Send + Sync>,
    /// `%AppData%`, donde guarda sus cosas foobar2000.
    app_data: PathBuf,
    st: Mutex<State>,
    gate: Gate,
}

impl DiscordCovers {
    pub fn new(net: Arc<Net>, bytes: CoverBytes, log: Arc<dyn Fn(&str) + Send + Sync>, uploading: Box<dyn Fn(Option<String>) + Send + Sync>, app_data: PathBuf) -> Self {
        DiscordCovers { net, bytes, log, uploading, app_data, st: Mutex::default(), gate: Gate::new(1) }
    }

    /// Programa que sube una imagen y escribe su URL; `None` = no se sube nada.
    pub fn command(&self) -> Option<String> {
        lock(&self.st).command.clone()
    }

    pub fn set_command(&self, value: Option<&str>) {
        let value = value.map(str::trim).filter(|v| !v.is_empty()).map(str::to_owned);
        let mut st = lock(&self.st);
        if value != st.command {
            st.command = value;
            st.failed.clear();
            st.foobar.checked = None; // con otro programa puede cambiar dónde está foobar2000
        }
    }

    fn cover_of(&self, song: &Song) -> Option<Vec<u8>> {
        (self.bytes)(song).filter(|b| !b.is_empty())
    }

    pub fn resolve(&self, song: &Song, album: &str, ct: &Cancel) -> Result<Option<String>, NetError> {
        let Some(bytes) = self.cover_of(song) else { return Ok(None) };
        let key = key_of(&bytes);
        let entry = self.entry(&key);
        if let Some(e) = entry.as_ref().filter(|e| !e.reduced() && discord_shows(&e.url)) {
            return Ok(Some(e.url.clone()));
        }
        if entry.is_none()
            && let Some(url) = self.foobar_url(album)
        {
            self.remember(&key, &url, album, false);
            return Ok(Some(url));
        }
        // sin subir aún, subida reducida por una versión anterior o en un formato que Discord no enseña: se sube la original
        // (si no se puede, vale la que hay, si Discord la enseña)
        let fallback = entry.map(|e| e.url).filter(|u| discord_shows(u));
        let command = {
            let st = lock(&self.st);
            match &st.command {
                Some(c) if !st.failed.contains(&key) => c.clone(),
                _ => return Ok(fallback),
            }
        };
        let _turn = self.gate.enter(ct, None)?;
        // la subió otra canción del mismo álbum mientras esperaba
        if let Some(e) = self.entry(&key).filter(|e| !e.reduced() && discord_shows(&e.url)) {
            return Ok(Some(e.url));
        }
        Ok(self.upload_cover(&bytes, &key, album, &command, ct)?.or(fallback))
    }

    /// Vuelve a subir las carátulas de estas canciones aunque ya estuvieran subidas o las tuviera foo_discord_rich (cambiaste
    /// la imagen y Discord sigue enseñando la de antes). Cada imagen distinta se sube una sola vez.
    pub fn refresh(&self, songs: &[Arc<Song>], ct: &Cancel) -> Result<(usize, usize), NetError> {
        let Some(command) = self.command() else { return Ok((0, 0)) };
        let mut seen = HashSet::new();
        let (mut uploaded, mut failed) = (0, 0);
        for song in songs.iter().take(MAX_REFRESH_SONGS) {
            let Some(bytes) = self.cover_of(song) else { continue };
            let key = key_of(&bytes);
            if !seen.insert(key.clone()) {
                continue;
            }
            if seen.len() > MAX_REFRESH_COVERS {
                break;
            }
            let _turn = self.gate.enter(ct, None)?;
            if self.upload_cover(&bytes, &key, &song.album, &command, ct)?.is_some() {
                lock(&self.st).failed.remove(&key);
                uploaded += 1;
            } else {
                failed += 1;
            }
        }
        Ok((uploaded, failed))
    }

    /// Deja la imagen en un archivo, la sube y guarda su URL (`None` si falla). Con el turno cogido.
    fn upload_cover(&self, bytes: &[u8], key: &str, album: &str, command: &str, ct: &Cancel) -> Result<Option<String>, NetError> {
        let title = album.trim();
        (self.uploading)(Some(if title.is_empty() { "Subiendo la carátula…".into() } else { format!("Subiendo la carátula de «{title}»…") }));
        let file = save_original(bytes, key, &self.net.file("discord"));
        let url = match &file {
            None => {
                (self.log)("No se pudo preparar la imagen para subirla");
                Ok(None)
            }
            Some(f) => self.upload(command, f, ct),
        };
        if let Some(f) = file {
            let _ = std::fs::remove_file(f); // si se queda, se sobrescribe la próxima vez
        }
        (self.uploading)(None);
        let url = url?;
        match &url {
            Some(u) => self.remember(key, u, album, true),
            None => {
                lock(&self.st).failed.insert(key.into());
            }
        }
        Ok(url)
    }

    // ---------- URL ya conocidas ----------

    fn cache_file(&self) -> PathBuf {
        self.net.file("discord-covers.json")
    }

    /// Lo guardado, tal cual (el formato de la primera 1.1.12 era huella → URL, sin álbum: también vale).
    fn urls<'a>(&self, st: &'a mut State) -> &'a mut Map<String, Value> {
        st.urls.get_or_insert_with(|| read_text(&self.cache_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
    }

    fn entry(&self, key: &str) -> Option<Entry> {
        let mut st = lock(&self.st);
        let e = match self.urls(&mut st).get(key)? {
            Value::String(url) => Entry { url: url.clone(), ..Default::default() },
            v => Entry::deserialize(v).ok()?,
        };
        (!e.url.is_empty()).then_some(e)
    }

    /// Guarda (o sustituye) la URL de esta imagen en el JSON local.
    fn remember(&self, key: &str, url: &str, album: &str, original: bool) {
        let album = Some(album.trim()).filter(|a| !a.is_empty()).map(str::to_owned);
        let json = {
            let mut st = lock(&self.st);
            let urls = self.urls(&mut st);
            let entry = Entry { album, url: url.into(), original, other: Map::new() };
            urls.insert(key.into(), serde_json::to_value(entry).unwrap_or_default());
            serde_json::to_vec_pretty(urls)
        };
        if let Ok(b) = json {
            let _ = write_atomic(&self.cache_file(), &b); // sin guardar: se volverá a buscar la próxima vez
        }
    }

    // ---------- foo_discord_rich ----------

    /// La URL que subió foo_discord_rich para ese álbum (su JSON se relee si cambia: foobar2000 puede seguir subiendo).
    fn foobar_url(&self, album: &str) -> Option<String> {
        let album = text::lower(album.trim());
        if album.is_empty() {
            return None;
        }
        let mut st = lock(&self.st);
        if st.foobar.checked.is_none_or(|t| t.elapsed() > FOOBAR_RECHECK) {
            st.foobar.checked = Some(Instant::now());
            let command = st.command.clone();
            self.reload_foobar(&mut st.foobar, command.as_deref());
        }
        st.foobar.urls.get(&album).cloned()
    }

    fn reload_foobar(&self, f: &mut Foobar, command: Option<&str>) {
        let Some(found) = self.find_foobar_file(command) else {
            f.urls.clear();
            f.file = None;
            return;
        };
        if f.file.as_ref() == Some(&found) {
            return;
        }
        let raw = read_text(&found.0).map_err(|e| e.to_string());
        match raw.and_then(|t| serde_json::from_str::<HashMap<String, Option<String>>>(&t).map_err(|e| e.to_string())) {
            Ok(raw) => {
                f.urls = raw
                    .into_iter()
                    .filter_map(|(album, url)| Some((text::lower(album.trim()), url.filter(|u| is_image_url(u) && discord_shows(u))?)))
                    .collect();
                (self.log)(&format!("Carátulas ya subidas con foo_discord_rich: {} ({})", f.urls.len(), found.0.display()));
                f.file = Some(found);
            }
            Err(e) => (self.log)(&format!("No se pudo leer el JSON de foo_discord_rich: {e}")),
        }
    }

    /// art_urls*.json de foo_discord_rich: en foobar2000 instalado está en %AppData%; en uno portable se busca junto a las
    /// rutas del programa de subida (suele estar en la carpeta de foobar2000, junto a foobar2000.exe).
    fn find_foobar_file(&self, command: Option<&str>) -> Option<(PathBuf, SystemTime)> {
        let images = |d: &Path| d.join("foo_discord_rich").join("images");
        let mut dirs = vec![images(&self.app_data.join("foobar2000-v2")), images(&self.app_data.join("foobar2000"))];
        for path in absolute_paths(command.unwrap_or("")) {
            for up in Path::new(&path).ancestors().skip(1).take(3) {
                dirs.push(images(&up.join("profile")));
                dirs.push(images(up));
            }
        }
        dirs.iter()
            .filter_map(|d| std::fs::read_dir(d).ok())
            .flat_map(|d| d.flatten())
            .filter(|e| {
                let n = e.file_name().to_string_lossy().to_ascii_lowercase();
                n.starts_with("art_urls") && n.ends_with(".json")
            })
            .filter_map(|e| Some((e.path(), e.metadata().ok()?.modified().ok()?)))
            .max_by_key(|x| x.1)
    }

    // ---------- subida ----------

    fn upload(&self, command: &str, file: &Path, ct: &Cancel) -> Result<Option<String>, NetError> {
        let (exe, args) = split_command(command);
        let clock = Instant::now();
        // como foo_discord_rich: la ruta de la imagen por la entrada estándar (UTF-8 sin marca)
        let out = match process::run(&exe, &args, file.to_string_lossy().as_bytes(), UPLOAD_TIMEOUT, ct) {
            Ok(o) => o,
            Err(Failure::Cancelled) => return Err(NetError::Cancelled),
            Err(Failure::Timeout) => {
                (self.log)("La subida tardó más de 2 minutos y se canceló");
                return Ok(None);
            }
            Err(Failure::NotStarted(e)) => {
                (self.log)(&format!("No se pudo ejecutar «{exe}»: {e}"));
                return Ok(None);
            }
        };
        let url = out.stdout.lines().map(str::trim).rfind(|l| is_image_url(l)).map(str::to_owned);
        match url.filter(|_| out.code == 0) {
            Some(u) => {
                (self.log)(&format!("Carátula subida en {:.1} s: {u}", clock.elapsed().as_secs_f32()));
                Ok(Some(u))
            }
            None => {
                (self.log)(&format!("La subida falló (código {}): {}", out.code, excerpt(&format!("{} {}", out.stdout, out.stderr))));
                Ok(None)
            }
        }
    }
}

/// Huella del contenido de la imagen: la misma portada da la misma clave aunque venga de otra canción.
fn key_of(bytes: &[u8]) -> String {
    hex(&sha256(bytes)[..16])
}

/// ¿La enseña Discord? Las BMP y TIFF (algunas que subió foo_discord_rich) salen como una interrogación.
pub(crate) fn discord_shows(url: &str) -> bool {
    let parsed = Url::parse(url);
    let path = parsed.as_ref().map_or(url, |u| u.path.as_str());
    !matches!(extension(path).to_ascii_lowercase().as_str(), ".bmp" | ".tif" | ".tiff")
}

pub(crate) fn is_image_url(s: &str) -> bool {
    (11..=256).contains(&utf16_len(s)) && Url::parse(s).is_some_and(|u| u.https)
}

/// Extensión de las imágenes que Discord enseña, por sus primeros bytes; `None` si es otro formato.
pub(crate) fn web_image_extension(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(".jpg")
    } else if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(".png")
    } else if b.starts_with(b"GIF8") {
        Some(".gif")
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        Some(".webp")
    } else {
        None
    }
}

/// La imagen tal cual (los mismos bytes: ni se reduce ni se recomprime), con la extensión de su formato. Solo si no es un
/// formato que Discord enseñe (p. ej. un .bmp o .tif de carpeta) se pasa a PNG, que no pierde nada, con su tamaño original.
fn save_original(bytes: &[u8], key: &str, dir: &Path) -> Option<PathBuf> {
    let ext = web_image_extension(bytes);
    let file = dir.join(format!("echoplex_{}{}", &key[..16], ext.unwrap_or(".png")));
    std::fs::create_dir_all(dir).ok()?;
    match ext {
        Some(_) => std::fs::write(&file, bytes),
        None => std::fs::write(&file, image::to_png(bytes)?),
    }
    .ok()?;
    Some(file)
}

/// Programa y argumentos de una línea de órdenes: «"C:\ruta con espacios\x.exe" args», «C:\Programas\subir.exe --modo imagen» o
/// «programa args».
pub(crate) fn split_command(command: &str) -> (String, String) {
    let c = command.trim();
    let pair = |exe: &str, args: &str| (exe.to_owned(), args.trim().to_owned());
    if let Some((exe, args)) = c.strip_prefix('"').and_then(|r| r.split_once('"')) {
        return pair(exe, args);
    }
    let low = c.to_ascii_lowercase();
    let end = (2..=low.len()).find(|&i| {
        [".exe", ".bat", ".cmd", ".com"].iter().any(|e| low.as_bytes()[..i].ends_with(e.as_bytes()))
            && i > 4
            && low[i..].chars().next().is_none_or(char::is_whitespace)
    });
    if let Some(i) = end {
        return pair(&c[..i], &c[i..]);
    }
    c.split_once(' ').map_or_else(|| pair(c, ""), |(a, b)| pair(a, b))
}

/// Las rutas de archivos completas («C:\…\x.ext») que hay en una línea de órdenes.
pub(crate) fn absolute_paths(command: &str) -> Vec<String> {
    let b = command.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 3 < b.len() {
        if !(b[i].is_ascii_alphabetic() && b[i + 1] == b':' && b[i + 2] == b'\\') {
            i += 1;
            continue;
        }
        let stop = command[i..].find('"').map_or(b.len(), |q| i + q);
        // el primer «.ext» (1 a 4 letras) seguido de comilla, espacio o el final
        let end = (i + 4..stop).filter(|&p| b[p] == b'.').find_map(|p| {
            let ext: String = command[p + 1..stop].chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            let end = p + 1 + ext.len();
            let after = command[end..].chars().next();
            ((1..=4).contains(&ext.chars().count()) && after.is_none_or(|c| c == '"' || c.is_whitespace())).then_some(end)
        });
        match end {
            Some(e) => {
                out.push(command[i..e].to_owned());
                i = e;
            }
            None => i += 1,
        }
    }
    out
}

/// Un trozo corto de la salida para el registro, sin nada que parezca una clave.
pub(crate) fn excerpt(text: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let clean = text.replace("\r\n", " ").replace(['\r', '\n', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'], " ");
    let mut rest = clean.trim();
    let mut out = String::new();
    while let Some(c) = rest.chars().next() {
        let run = |s: &str, ok: &dyn Fn(char) -> bool| s.find(|c| !ok(c)).unwrap_or(s.len());
        let secret = if let Some(r) = rest.strip_prefix("github_pat_") {
            Some(run(r, &word)).filter(|&n| n >= 10).map(|n| n + 11)
        } else if rest.len() > 4 && rest.starts_with("gh") && b"pousr".contains(&rest.as_bytes()[2]) && rest.as_bytes()[3] == b'_' {
            Some(run(&rest[4..], &|c| c.is_ascii_alphanumeric())).filter(|&n| n >= 10).map(|n| n + 4)
        } else {
            ["bearer", "token"].iter().find(|w| text::starts_ic(rest, w)).and_then(|w| {
                let r = &rest[w.len()..];
                let value = r.trim_start();
                let n = run(value, &|c| word(c) || c == '-' || c == '.');
                (value.len() < r.len() && n >= 16).then(|| w.len() + r.len() - value.len() + n)
            })
        };
        match secret {
            Some(n) => {
                out.push_str("***");
                rest = &rest[n..];
            }
            None => {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    if utf16_len(&out) > 300 { format!("{}…", text::cut_utf16(&out, 300)) } else { out }
}
