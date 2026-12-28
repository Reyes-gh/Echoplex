//! Registros para entender qué pasó: uno de las carpetas en línea y otro de Discord.

use crate::cancel::lock;
use crate::time;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use windows::Win32::System::Threading::GetCurrentThreadId;

fn append(file: &PathBuf, line: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    OpenOptions::new().create(true).append(true).open(file)?.write_all(line.as_bytes())
}

fn size(file: &PathBuf) -> u64 {
    std::fs::metadata(file).map_or(0, |m| m.len())
}

/// Registro de lo que pasa con las carpetas en línea (`online.log`): cada petición a la nube, lo que tarda y cuándo empieza a
/// sonar una canción. Sirve para ver por qué algo tarda en cargar. Solo guarda nombres de archivo y tiempos; si crece de más,
/// empieza de nuevo. Es lo que se pone en [`crate::Config::trace`].
pub struct OnlineLog(Mutex<PathBuf>);

impl OnlineLog {
    pub fn new(data_dir: &std::path::Path) -> Self {
        OnlineLog(Mutex::new(data_dir.join("online.log")))
    }

    pub fn write(&self, line: &str) {
        let [.., h, m, s, ms] = time::local();
        let file = lock(&self.0);
        if size(&file) > 1024 * 1024 {
            let _ = std::fs::remove_file(&*file);
        }
        let _ = append(&file, &format!("{h:02}:{m:02}:{s:02}.{ms:03} [{:>3}] {line}\r\n", unsafe { GetCurrentThreadId() }));
    }
}

/// `discord.log`: qué recibió Discord y cuándo.
pub(crate) struct DiscordLog(Mutex<PathBuf>);

impl DiscordLog {
    pub fn new(file: PathBuf) -> Self {
        DiscordLog(Mutex::new(file))
    }

    pub fn write(&self, line: &str) {
        let [y, mo, d, h, m, s, _] = time::local();
        let file = lock(&self.0);
        if size(&file) > 256 * 1024 {
            let _ = std::fs::rename(&*file, file.with_extension("log.old"));
        }
        let _ = append(&file, &format!("[{y:04}-{mo:02}-{d:02} {h:02}:{m:02}:{s:02}] {line}\n"));
    }
}
