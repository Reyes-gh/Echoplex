//! Vigila las carpetas de música: lo que se añada, borre o cambie sale solo, sin pedir que se vuelvan a mirar. Un hilo para todas,
//! dormido mientras no pase nada.
use datos::portadas::es_imagen;
use datos::rutas::{AUDIO, del_disco, extension, nombre, unir};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects};
use windows::core::PCWSTR;

/// Lo que no cambia la biblioteca.
const DA_IGUAL: [&str; 34] = [
    ".jpg", ".jpeg", ".png", ".bmp", ".gif", ".webp", ".tif", ".tiff", ".lrc", ".log", ".cue", ".txt", ".nfo", ".tmp", ".db", ".ini", ".m3u",
    ".m3u8", ".url", ".sfk", ".afpk", ".torrent", ".md", ".py", ".sqlite", ".zip", ".rar", ".7z", ".iso", ".xml", ".pdf", ".accurip", ".sfv", ".md5",
];
const ESPERA: Duration = Duration::from_secs(4);
/// Una copia larga no puede retrasarlo sin fin.
const COMO_MUCHO: Duration = Duration::from_secs(30);
/// Windows no admite más en las carpetas de red.
const HUECO: usize = 64 * 1024;
/// Las que puede esperar un hilo, menos el aviso de parar.
const MAXIMO: usize = 63;

pub enum Cambio {
    /// Hay que volver a mirar las carpetas. `perdida`: alguna ya no se puede vigilar.
    Canciones { perdida: bool },
    /// Una imagen de esa carpeta es otra.
    Imagen(String),
}

struct Asa(HANDLE);
// SAFETY: un HANDLE de Windows vale en cualquier hilo.
unsafe impl Send for Asa {}
unsafe impl Sync for Asa {}
impl Drop for Asa {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Deja de vigilar al soltarla.
pub struct Vigia {
    para: Arc<Asa>,
    pub raices: Vec<String>,
}
impl Drop for Vigia {
    fn drop(&mut self) {
        let _ = unsafe { SetEvent(self.para.0) };
    }
}

struct Raiz {
    dir: Asa,
    evento: Asa,
    ruta: String,
    // Windows escribe aquí mientras dura la espera: no se pueden mover
    hueco: Box<[u32; HUECO / 4]>,
    io: Box<OVERLAPPED>,
    esperando: bool,
}

impl Raiz {
    fn abrir(ruta: &str) -> Option<Self> {
        let w: Vec<u16> = del_disco(ruta).as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `w` acaba en cero; las asas se cierran solas.
        unsafe {
            let dir = Asa(CreateFileW(PCWSTR(w.as_ptr()), FILE_LIST_DIRECTORY.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, None).ok()?);
            let evento = Asa(CreateEventW(None, true, false, None).ok()?);
            Some(Self { dir, evento, ruta: ruta.into(), hueco: Box::new([0; HUECO / 4]), io: Box::default(), esperando: false })
        }
    }
    fn espera(&mut self, escrituras: bool) -> bool {
        let mut que = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_ATTRIBUTES;
        if escrituras {
            que |= FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
        }
        *self.io = OVERLAPPED { hEvent: self.evento.0, ..Default::default() };
        // SAFETY: `hueco` e `io` viven en el montón hasta que `Drop` ha cancelado la espera.
        self.esperando = unsafe {
            let _ = ResetEvent(self.evento.0);
            ReadDirectoryChangesW(self.dir.0, self.hueco.as_mut_ptr().cast(), HUECO as u32, true, que, None, Some(&mut *self.io), None).is_ok()
        };
        self.esperando
    }
    /// Lo que ha pasado. `None`: ya no se puede vigilar; vacío: demasiadas cosas para apuntarlas.
    fn recoge(&mut self) -> Option<Vec<(FILE_ACTION, String)>> {
        self.esperando = false;
        let mut n = 0u32;
        // SAFETY: la espera ha acabado, y Windows ha escrito `n` bytes con registros enteros.
        unsafe {
            GetOverlappedResult(self.dir.0, &*self.io, &mut n, false).ok()?;
            let (mut v, mut p, base) = (vec![], 0usize, self.hueco.as_ptr().cast::<u8>());
            while p + size_of::<FILE_NOTIFY_INFORMATION>() <= n as usize {
                let x = &*base.add(p).cast::<FILE_NOTIFY_INFORMATION>();
                let nombre = std::slice::from_raw_parts((&raw const x.FileName).cast::<u16>(), x.FileNameLength as usize / 2);
                v.push((x.Action, unir(&self.ruta, &String::from_utf16_lossy(nombre))));
                if x.NextEntryOffset == 0 {
                    break;
                }
                p += x.NextEntryOffset as usize;
            }
            Some(v)
        }
    }
}
impl Drop for Raiz {
    fn drop(&mut self) {
        if self.esperando {
            // SAFETY: hasta que no acabe, Windows aún puede escribir en `hueco`.
            unsafe {
                let _ = CancelIoEx(self.dir.0, Some(&*self.io));
                let _ = GetOverlappedResult(self.dir.0, &*self.io, &mut 0, true);
            }
        }
    }
}

fn padre(r: &str) -> Option<&str> {
    r.rsplit_once('\\').map(|x| x.0)
}
/// Dentro de una carpeta oculta o de sistema el escaneo no entra: lo que pase ahí da igual.
fn escondida(raiz: &str, ruta: &str) -> bool {
    let mut d = Some(ruta);
    while let Some(x) = d.filter(|x| x.len() > raiz.len()) {
        if std::fs::symlink_metadata(del_disco(x)).is_ok_and(|m| m.file_attributes() & 0x6 != 0) {
            return true;
        }
        d = padre(x);
    }
    false
}
fn entre(ext: &str, v: &[&str]) -> bool {
    v.iter().any(|x| x.eq_ignore_ascii_case(ext))
}
/// ¿Puede cambiar la biblioteca?
fn importa(accion: FILE_ACTION, ruta: &str) -> bool {
    let n = nombre(ruta);
    if n.starts_with(['~', '.']) {
        return false;
    }
    let ext = extension(ruta);
    // cambiada: solo una canción (otras etiquetas, o descargada o liberada por OneDrive); lo demás, también lo que parezca una carpeta
    entre(ext, &AUDIO) || accion != FILE_ACTION_MODIFIED && !entre(ext, &DA_IGUAL)
}

impl Vigia {
    pub fn nueva(raices: Vec<String>, avisa: impl Fn(Cambio) + Send + 'static) -> Option<Self> {
        let para = Arc::new(Asa(unsafe { CreateEventW(None, true, false, None) }.ok()?));
        let (p, r) = (para.clone(), raices.clone());
        crate::nucleo::hilo("vigía", move || vigila(&p, r, avisa));
        Some(Self { para, raices })
    }
}

fn vigila(para: &Asa, raices: Vec<String>, avisa: impl Fn(Cambio)) {
    let mut escrituras = true;
    let mut v: Vec<Raiz> = raices.iter().take(MAXIMO).filter_map(|r| Raiz::abrir(r)).collect();
    v.retain_mut(|r| r.espera(true));
    // (cuándo empezó, cuándo toca)
    let mut toca: Option<(Instant, Instant)> = None;
    let mut perdida = false;
    loop {
        if v.is_empty() && toca.is_none() {
            return;
        }
        let asas: Vec<HANDLE> = std::iter::once(para.0).chain(v.iter().map(|r| r.evento.0)).collect();
        let ms = toca.map_or(INFINITE, |t| t.1.saturating_duration_since(Instant::now()).as_millis() as u32 + 1);
        let q = unsafe { WaitForMultipleObjects(&asas, false, ms) };
        if q == WAIT_TIMEOUT {
            toca = None;
            avisa(Cambio::Canciones { perdida: std::mem::take(&mut perdida) });
            continue;
        }
        let i = q.0 as usize;
        if i == 0 || i > v.len() {
            return;
        }
        let r = &mut v[i - 1];
        let (mut mirar, mut rota) = (false, false);
        match r.recoge() {
            None => rota = true,
            Some(x) if x.is_empty() => {
                // una unidad entera donde escriben otros programas: sin los avisos de escritura, o se miraría una y otra vez
                escrituras = false;
                mirar = true;
            }
            Some(x) => {
                let mut antes = String::new();
                for (accion, ruta) in x {
                    if es_imagen(&ruta) && let Some(d) = padre(&ruta) && d != antes {
                        antes = d.to_owned();
                        avisa(Cambio::Imagen(antes.clone()));
                    }
                    mirar = mirar || importa(accion, &ruta) && !escondida(&r.ruta, &ruta);
                }
            }
        }
        if rota || !r.espera(escrituras) {
            (perdida, mirar) = (true, true);
            v.remove(i - 1);
        }
        if mirar {
            let ya = Instant::now();
            let desde = toca.map_or(ya, |t| t.0);
            if toca.is_none() || ya - desde <= COMO_MUCHO {
                toca = Some((desde, ya + ESPERA));
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn avisa_de_lo_que_importa() {
        let d = std::env::temp_dir().join(format!("echoplex-vigia-{}", std::process::id()));
        std::fs::create_dir_all(d.join("a")).unwrap();
        let (tx, rx) = mpsc::channel();
        let v = Vigia::nueva(vec![d.to_string_lossy().into_owned()], move |c| { let _ = tx.send(c); }).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(d.join("a/nota.txt"), b"x").unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_err(), "un .txt no cambia nada");
        std::fs::write(d.join("a/cover.jpg"), b"x").unwrap();
        assert!(matches!(rx.recv_timeout(Duration::from_secs(2)), Ok(Cambio::Imagen(x)) if x.ends_with("\\a")));
        while rx.try_recv().is_ok() {}
        std::fs::write(d.join("a/uno.mp3"), b"x").unwrap();
        std::fs::write(d.join("a/dos.mp3"), b"x").unwrap();
        assert!(matches!(rx.recv_timeout(Duration::from_secs(6)), Ok(Cambio::Canciones { perdida: false })));
        assert!(rx.recv_timeout(Duration::from_secs(1)).is_err(), "las dos se juntan en un aviso");
        drop(v);
        std::thread::sleep(Duration::from_millis(200));
        // suelta la carpeta: se puede borrar
        std::fs::remove_dir_all(&d).unwrap();
    }
}
