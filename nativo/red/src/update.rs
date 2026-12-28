//! Actualizaciones desde GitHub Releases: mira la última release publicada, descarga su zip
//! (Echoplex-<versión>-win-x64.zip) y cambia los archivos del programa.
//!
//! Windows no deja sobrescribir un .exe/.dll en uso, pero sí renombrarlo: los actuales pasan a *.old y los nuevos ocupan su
//! sitio; la versión nueva arranca al reiniciar y borra los *.old. Si algo falla a medias se deshace todo.

use crate::cancel::{Cancel, lock};
use crate::http::Request;
use crate::net::{Net, read_text};
use crate::text::{Sha256, ends_ic, eq_ic, hex, starts_ic, wide};
use crate::{NetError, zip};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

pub type Version = (u32, u32, u32);

const OLD_SUFFIX: &str = ".old";
/// Los .old que dejó la actualización.
const OLD_LIST: &str = "echoplex-old.txt";
/// Los de las versiones de .NET (hasta la 2.0.5), que ya no hacen falta: al pasar de una de ellas a esta se quedan al lado.
/// `Echoplex.dll` va en el zip solo porque ellas lo exigen para actualizarse (ver `publica.ps1`).
const NET_FILES: [&str; 8] = [
    "Echoplex.dll",
    "Echoplex.deps.json",
    "Echoplex.runtimeconfig.json",
    "CommunityToolkit.Mvvm.dll",
    "NAudio.Core.dll",
    "NAudio.Wasapi.dll",
    "QRCoder.dll",
    "TagLibSharp.dll",
];
/// La limpieza (en segundo plano) y el cambio de archivos no pueden ir a la vez.
static FILES: Mutex<()> = Mutex::new(());
const LIMIT: Duration = Duration::from_secs(5 * 60);
/// Sin que llegue nada durante la descarga.
const IDLE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateState {
    UpToDate,
    Available,
    Installed,
    Failed,
}

/// Una versión publicada: su zip y la huella SHA-256 que da GitHub (si la da).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: Version,
    pub zip_url: String,
    pub digest: Option<String>,
}

/// Resultado de buscar o instalar una actualización.
#[derive(Clone, Debug)]
pub struct UpdateResult {
    pub state: UpdateState,
    pub version: Option<Version>,
    pub message: String,
    pub release: Option<ReleaseInfo>,
}

fn result(state: UpdateState, version: Option<Version>, message: impl Into<String>) -> UpdateResult {
    UpdateResult { state, version, message: message.into(), release: None }
}

fn show((a, b, c): Version) -> String {
    format!("{a}.{b}.{c}")
}

/// «v2.0.6», «2.1» o «2.0.6.0».
pub(crate) fn parse_version(tag: &str) -> Option<Version> {
    let parts: Vec<u32> = tag.trim_start_matches(['v', 'V']).split('.').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    match parts[..] {
        [a, b] => Some((a, b, 0)),
        [a, b, c] | [a, b, c, _] => Some((a, b, c)),
        _ => None,
    }
}

pub struct UpdateService {
    net: Arc<Net>,
    app_dir: PathBuf,
}

/// La carpeta del ejecutable.
fn own_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default()
}

impl UpdateService {
    /// `app_dir`: carpeta del programa (`None` = la del ejecutable).
    pub fn new(net: Arc<Net>, app_dir: Option<PathBuf>) -> Self {
        UpdateService { net, app_dir: app_dir.unwrap_or_else(own_dir) }
    }

    fn get(&self, url: &str) -> Request {
        Request::get(url).header("User-Agent", self.net.short_agent()).header("Accept", "application/vnd.github+json")
    }

    /// Solo mira si hay una versión más nueva (no descarga ni instala nada).
    pub fn check(&self, ct: &Cancel) -> Result<UpdateResult, NetError> {
        use UpdateState::*;
        let current = self.net.cfg.version;
        // 1. ¿hay una release más nueva?
        let until = Instant::now() + LIMIT;
        let release = match self.net.send(self.get(&self.net.cfg.sites.releases), ct, until) {
            Ok(r) if r.status == 404 => return Ok(result(UpToDate, Some(current), "Aún no hay versiones publicadas")),
            other => other.and_then(|r| r.check()).and_then(|mut r| r.json(Some(until))),
        };
        let release = match release {
            Ok(r) => r,
            Err(NetError::Cancelled) => return Err(NetError::Cancelled),
            Err(e) => return Ok(result(Failed, None, format!("No se pudo consultar GitHub: {e}"))),
        };
        let tag = release["tag_name"].as_str().unwrap_or("");
        let Some(latest) = parse_version(tag) else {
            return Ok(result(Failed, None, format!("La última release tiene una etiqueta que no es una versión: «{tag}»")));
        };
        if latest <= current {
            return Ok(result(UpToDate, Some(current), format!("Tienes la última versión ({})", show(current))));
        }
        // 2. el zip de la release (el portable solo si esta instalación es autocontenida)
        let portable = self.app_dir.join("coreclr.dll").is_file();
        let asset = release["assets"].as_array().map(Vec::as_slice).unwrap_or_default().iter().find_map(|a| {
            let name = a["name"].as_str()?;
            let ours = ends_ic(name, "-win-x64.zip") && name.to_ascii_lowercase().contains("portable") == portable;
            ours.then(|| Some((a["browser_download_url"].as_str()?, a["digest"].as_str())))?
        });
        let v = show(latest);
        let Some((url, digest)) = asset else {
            return Ok(result(Failed, Some(latest), format!("La versión {v} no incluye el archivo Echoplex-{v}-win-x64.zip")));
        };
        let info = ReleaseInfo { version: latest, zip_url: url.into(), digest: digest.map(str::to_owned) };
        Ok(UpdateResult { release: Some(info), ..result(Available, Some(latest), format!("Echoplex {v} está disponible")) })
    }

    /// Descarga, comprueba e instala esa versión (queda lista para el siguiente arranque). Solo se llama cuando el usuario lo
    /// pide: nada se instala solo.
    pub fn install(&self, release: &ReleaseInfo, ct: &Cancel) -> Result<UpdateResult, NetError> {
        use UpdateState::*;
        let (latest, v) = (Some(release.version), show(release.version));
        if !can_write(&self.app_dir) {
            let why = format!("Hay una versión nueva ({v}), pero no se puede escribir en la carpeta del programa. Descárgala desde GitHub.");
            return Ok(result(Failed, latest, why));
        }
        let work = self.net.file("updates");
        let staging = work.join(&v);
        let done = match self.prepare(release, &work, &staging, ct) {
            Err(NetError::Cancelled) => Err(NetError::Cancelled),
            Err(e) => Ok(result(Failed, latest, format!("No se pudo descargar la actualización: {e}"))),
            Ok(Some(problem)) => Ok(result(Failed, latest, problem)),
            // cambio de archivos (con marcha atrás)
            Ok(None) => Ok(match swap(&staging, &self.app_dir) {
                Ok(()) => result(Installed, latest, format!("Echoplex {v} instalado: se usará al reiniciar")),
                Err(e) => result(Failed, latest, format!("No se pudo instalar la actualización: {e}")),
            }),
        };
        let _ = fs::remove_dir_all(&work);
        done
    }

    /// Deja la versión nueva en `staging`. Devuelve qué le pasa si no es de fiar.
    fn prepare(&self, release: &ReleaseInfo, work: &Path, staging: &Path, ct: &Cancel) -> Result<Option<String>, NetError> {
        let io = |e: io::Error| NetError::msg(e.to_string());
        if work.exists() {
            fs::remove_dir_all(work).map_err(io)?;
        }
        fs::create_dir_all(staging).map_err(io)?;
        let v = show(release.version);
        let zip_path = work.join(format!("Echoplex-{v}.zip"));
        let mut resp = self.net.send(self.get(&release.zip_url), ct, Instant::now() + LIMIT)?.check()?;
        let mut file = fs::File::create(&zip_path).map_err(io)?;
        let mut hash = Sha256::new();
        let mut buf = vec![0; 64 * 1024];
        loop {
            let n = resp.read(&mut buf, Some(Instant::now() + IDLE))?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            file.write_all(&buf[..n]).map_err(io)?;
        }
        drop((resp, file));
        if let Some(d) = release.digest.as_deref().filter(|d| starts_ic(d, "sha256:"))
            && !eq_ic(&hex(&hash.finish()), &d[7..])
        {
            return Ok(Some("La descarga no coincide con la huella publicada en GitHub; no se ha instalado".into()));
        }
        zip::extract(&zip_path, staging).map_err(io)?;
        let (exe, dll) = (staging.join("Echoplex.exe"), staging.join("Echoplex.dll"));
        if !exe.is_file() {
            return Ok(Some("El zip de la release no contiene Echoplex.exe".into()));
        }
        // la versión: en las de .NET la lleva la dll; en las nativas, el propio ejecutable
        let found = file_version(if dll.is_file() { &dll } else { &exe });
        if found != Some(release.version) {
            let found = found.map_or_else(|| "sin versión".into(), show);
            return Ok(Some(format!("El zip dice ser la versión {v} pero contiene la {found}")));
        }
        Ok(None)
    }

    /// Borra los archivos *.old que dejó la actualización anterior y los de las versiones de .NET (al arrancar la versión nueva).
    pub fn cleanup_old_files(app_dir: Option<&Path>) {
        let _one = lock(&FILES);
        let dir = app_dir.map_or_else(own_dir, Path::to_path_buf);
        let list = dir.join(OLD_LIST);
        let Ok(text) = read_text(&list) else {
            for f in unlisted_old_files(&dir) {
                delete(&f);
            }
            return;
        };
        // con la lista: solo si se ha llegado aquí actualizando
        let net_left = NET_FILES.iter().filter(|f| !delete(&dir.join(f))).count();
        let left: Vec<&str> = text.lines().filter(|rel| ends_ic(rel, OLD_SUFFIX) && !delete(&dir.join(rel))).collect();
        let _ = if left.is_empty() && net_left == 0 { fs::remove_file(&list) } else { fs::write(&list, lines(&left)) };
    }

    /// Arranca la versión instalada. `release_instance`: suelta la marca de «ya está abierto» para que la nueva pueda
    /// abrirse. Después, quien llama cierra el programa.
    pub fn restart(release_instance: impl FnOnce()) -> io::Result<()> {
        let exe = wide(&std::env::current_exe()?.to_string_lossy());
        release_instance();
        let r = unsafe { ShellExecuteW(None, PCWSTR::null(), PCWSTR(exe.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
        if r.0 as usize > 32 { Ok(()) } else { Err(io::Error::from_raw_os_error(r.0 as i32)) }
    }
}

fn lines<S: AsRef<str>>(all: &[S]) -> String {
    all.iter().map(|l| format!("{}\r\n", l.as_ref())).collect()
}

/// `false` = aún en uso: la próxima vez.
fn delete(file: &Path) -> bool {
    fs::remove_file(file).map_or_else(|e| e.kind() == io::ErrorKind::NotFound, |()| true)
}

fn old_of(file: &Path) -> PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(OLD_SUFFIX);
    s.into()
}

/// Actualizaciones hechas por versiones que no dejaban lista: solo «x.old» con su «x» al lado, y de los que trae el zip.
fn unlisted_old_files(dir: &Path) -> Vec<PathBuf> {
    let files = |d: &Path| fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let ours = |f: &PathBuf, ok: &dyn Fn(&str) -> bool| {
        let Some(name) = f.file_name().and_then(|n| n.to_str()).filter(|n| ends_ic(n, OLD_SUFFIX)) else { return false };
        let name = &name[..name.len() - OLD_SUFFIX.len()];
        ok(name) && f.with_file_name(name).is_file()
    };
    let top = files(dir);
    let mut found: Vec<PathBuf> = top
        .iter()
        .filter(|f| ours(f, &|n| ends_ic(n, ".dll") || ends_ic(n, ".exe") || matches!(n, "Echoplex.deps.json" | "Echoplex.runtimeconfig.json")))
        .cloned()
        .collect();
    // los idiomas («es\*.resources.dll»)
    for d in top.iter().filter(|p| p.is_dir()) {
        found.extend(files(d).into_iter().filter(|f| ours(f, &|n| ends_ic(n, ".resources.dll"))));
    }
    found
}

/// Pone los archivos de `staging` en `app_dir`; los actuales quedan como *.old.
fn swap(staging: &Path, app_dir: &Path) -> io::Result<()> {
    let _one = lock(&FILES);
    let mut done: Vec<(PathBuf, bool)> = Vec::new();
    let Err(e) = swap_dir(staging, app_dir, &mut done) else {
        list_old_files(app_dir, &done);
        return Ok(());
    };
    // marcha atrás: se restauran los archivos originales
    for (target, had) in done.iter().rev() {
        let _ = fs::remove_file(target);
        if *had {
            let _ = fs::rename(old_of(target), target);
        }
    }
    Err(e)
}

fn swap_dir(from: &Path, to: &Path, done: &mut Vec<(PathBuf, bool)>) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            swap_dir(&entry.path(), &target, done)?;
            continue;
        }
        let had = target.is_file();
        let old = old_of(&target);
        if old.exists() {
            fs::remove_file(&old)?;
        }
        if had {
            fs::rename(&target, &old)?; // permitido aunque esté en uso
        }
        done.push((target, had));
        if let Some((target, _)) = done.last() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Sin lista, los .old se quedan hasta la próxima actualización.
fn list_old_files(app_dir: &Path, done: &[(PathBuf, bool)]) {
    let list = app_dir.join(OLD_LIST);
    let mut all: Vec<String> = read_text(&list).unwrap_or_default().lines().map(str::to_owned).collect();
    for (target, _) in done.iter().filter(|d| d.1) {
        let old = old_of(target);
        let Ok(rel) = old.strip_prefix(app_dir) else { continue };
        let rel = rel.to_string_lossy();
        if !all.iter().any(|l| eq_ic(l, &rel)) {
            all.push(rel.into_owned());
        }
    }
    let _ = fs::write(list, lines(&all));
}

fn can_write(dir: &Path) -> bool {
    let probe = dir.join(format!(".echoplex-write-{}-{:x}", std::process::id(), crate::time::now()));
    fs::write(&probe, "").is_ok() && fs::remove_file(&probe).is_ok()
}

/// La versión que lleva grabada un .exe o .dll.
pub(crate) fn file_version(file: &Path) -> Option<Version> {
    let path = wide(&file.to_string_lossy());
    let path = PCWSTR(path.as_ptr());
    let root = wide("\\");
    unsafe {
        let size = GetFileVersionInfoSizeW(path, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u64; (size as usize).div_ceil(8)]; // alineado: dentro hay enteros
        GetFileVersionInfoW(path, None, size, data.as_mut_ptr().cast()).ok()?;
        let (mut info, mut len) = (std::ptr::null_mut(), 0);
        if !VerQueryValueW(data.as_ptr().cast(), PCWSTR(root.as_ptr()), &mut info, &mut len).as_bool()
            || info.is_null()
            || (len as usize) < size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let v = info.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        Some((v.dwFileVersionMS >> 16, v.dwFileVersionMS & 0xFFFF, v.dwFileVersionLS >> 16))
    }
}
