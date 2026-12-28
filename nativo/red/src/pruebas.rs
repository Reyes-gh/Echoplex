//! Pruebas contra un servidor falso en este mismo PC (nunca contra los servicios de verdad) y comparación con lo que hace la
//! versión en C# (`pruebas/oro.json`, sacado de su dll con las mismas páginas inventadas).

mod actualizar;
mod discord;
mod envios;
mod falso;
mod oro;
mod remoto;
mod servidor;

use crate::{Config, Net, Sites};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Una carpeta nueva para cada prueba, que se borra al acabar.
pub struct Dir(pub PathBuf);

impl Dir {
    pub fn new() -> Dir {
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!("echoplex-red-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Todos los servicios, en el servidor falso: `http://127.0.0.1:puerto/<servidor de verdad>/…`. OneDrive, en 127.0.0.2.
pub fn sites(port: u16) -> Sites {
    let b = format!("http://127.0.0.1:{port}");
    Sites {
        drive_hosts: vec!["drive.google.com".into()],
        drive: format!("{b}/drive.google.com"),
        drive_download: format!("{b}/drive.usercontent.google.com"),
        onedrive_api: format!("http://127.0.0.2:{port}/my.microsoftpersonalcontent.com/_api/v2.0"),
        onedrive_host: format!("127.0.0.2:{port}"),
        onedrive_token: format!("{b}/api-badgerp.svc.ms/v1.0/token"),
        deezer: format!("{b}/api.deezer.com"),
        itunes: format!("{b}/itunes.apple.com"),
        lrclib: format!("{b}/lrclib.net/api"),
        lastfm: format!("{b}/ws.audioscrobbler.com/2.0/"),
        listenbrainz: format!("{b}/api.listenbrainz.org/1/"),
        releases: format!("{b}/api.github.com/latest"),
        assets: format!("{b}/raw.githubusercontent.com/Reyes-gh/echoplex/main/Assets"),
        discord_pipe: "echoplex-prueba-ninguna-".into(),
    }
}

pub fn net(dir: &Dir, port: u16) -> Arc<Net> {
    Net::new(Config { sites: sites(port), ..Config::new(&dir.0, (2, 0, 5)) })
}

/// Espera a que se cumpla (o falla).
pub fn wait(what: &str, limit: Duration, ok: impl Fn() -> bool) {
    let t = Instant::now();
    while !ok() {
        assert!(t.elapsed() < limit, "no llegó: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
