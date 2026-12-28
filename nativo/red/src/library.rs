//! Carpetas en línea (una carpeta compartida de Google Drive o de OneDrive, el listado de carpetas de un servidor web o
//! enlaces directos a archivos de audio). Las canciones se reproducen directamente de la nube, sin copiarlas al PC: en la
//! biblioteca tienen una ruta propia bajo `online\<id>` que no existe en el disco y solo sirve para ordenarlas en carpetas
//! como las demás. Aquí se guarda únicamente el índice (nombres y enlaces) y, en pequeño, las carátulas.

mod drive;
mod onedrive_list;
mod web;

use crate::cancel::{Cancel, Gate, lock};
use crate::http::Request;
use crate::net::{Net, read_text, write_atomic};
use crate::remote::{DownloadedStream, OpenOptions, RemoteFile, RemoteFiles, RemoteStream};
use crate::text::{self, eq_ic, extension, file_name, file_stem, hash_ic, starts_ic};
use crate::url::Url;
use crate::{NetError, image, onedrive, time};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

/// Los formatos que se escuchan.
pub const AUDIO_EXTENSIONS: [&str; 10] = [".mp3", ".flac", ".m4a", ".aac", ".wav", ".ogg", ".opus", ".wma", ".aiff", ".aif"];
const IMAGE_EXTENSIONS: [&str; 6] = [".jpg", ".jpeg", ".png", ".webp", ".bmp", ".gif"];
/// Lo que se apunta al listar: audio, letras e imágenes.
const WANTED: [&str; 19] = [
    ".mp3", ".flac", ".m4a", ".aac", ".wav", ".wma", ".ogg", ".opus", ".aiff", ".aif", ".alac", ".mp4", ".lrc", ".jpg", ".jpeg", ".png", ".webp",
    ".bmp", ".gif",
];

fn one_of(path: &str, list: &[&str]) -> bool {
    let e = extension(path);
    !e.is_empty() && list.iter().any(|x| eq_ic(x, e))
}

/// Una carpeta en línea: el nombre que le pone el usuario (el de la raíz en el árbol) y su URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnlineSource {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Conectada: sus canciones se ven y suenan. Desconectada, sigue en el panel lateral (atenuada, con el mundo tachado)
    /// pero no aporta canciones ni se le pide nada a la nube.
    pub enabled: bool,
}

/// Un archivo de una carpeta en línea: dónde está dentro de ella y de dónde se descarga.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct OnlineEntry {
    /// Ruta dentro de la carpeta en línea, con «\» (como en el disco).
    pub path: String,
    pub url: String,
    /// Página para abrirlo en el navegador, si la hay.
    pub web: Option<String>,
}

/// Índice guardado de una carpeta en línea (solo nombres y enlaces: la música nunca se guarda).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct OnlineIndex {
    /// Cuándo se leyó (ISO 8601, UTC).
    pub updated: String,
    pub files: Vec<OnlineEntry>,
    /// Página de cada subcarpeta (ruta dentro → URL), para «Abrir en el navegador».
    pub folders: BTreeMap<String, String>,
    /// OneDrive: dirección para preguntar solo por lo que ha cambiado desde este listado (una petición en vez de cientos).
    pub delta: Option<String>,
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

/// Por dónde va un listado: canciones encontradas hasta ahora y la carpeta que está leyendo.
pub type Progress<'a> = &'a (dyn Fn(usize, &str) + Sync);

/// Lee la imagen incrustada en una canción. `Err` = no se pudo leer (red): se probará otra vez. `Ok(None)` = no trae.
pub type PictureReader<'a> = &'a dyn Fn(RemoteStream) -> Result<Option<Vec<u8>>, ()>;

/// Un índice en memoria, con sus archivos ordenados por la huella de su ruta: se busca por mitades sin guardar cada ruta
/// otra vez.
struct Loaded {
    index: OnlineIndex,
    by_path: Vec<(u64, u32)>,
    /// Huella de la carpeta → imágenes y letras que hay en ella.
    extras: Vec<(u64, u32)>,
    /// Huella de la carpeta de encima → sus subcarpetas (el principio de la ruta de un archivo: cuál y hasta dónde).
    dirs: Vec<(u64, u32, u32)>,
}

impl Loaded {
    fn new(mut index: OnlineIndex) -> Loaded {
        index.files.shrink_to_fit();
        let (mut by_path, mut extras, mut dirs) = (Vec::with_capacity(index.files.len()), Vec::new(), Vec::new());
        let mut seen = HashSet::new();
        for (i, f) in index.files.iter().enumerate() {
            let i = i as u32;
            by_path.push((hash_ic(&f.path), i));
            // cada carpeta del camino, colgada de la de encima
            let mut d = text::parent(&f.path);
            while let Some(dir) = d.filter(|d| !d.is_empty()) {
                if !seen.insert(hash_ic(dir)) {
                    break; // lo de más arriba ya está
                }
                d = text::parent(dir);
                dirs.push((hash_ic(d.unwrap_or("")), i, dir.len() as u32));
            }
            if one_of(&f.path, &IMAGE_EXTENSIONS) || eq_ic(extension(&f.path), ".lrc") {
                extras.push((hash_ic(text::parent(&f.path).unwrap_or("")), i));
            }
        }
        // estables: dentro de cada carpeta, en el orden del índice
        by_path.sort_by_key(|x| x.0);
        extras.sort_by_key(|x| x.0);
        dirs.sort_by_key(|x| x.0);
        extras.shrink_to_fit();
        dirs.shrink_to_fit();
        Loaded { index, by_path, extras, dirs }
    }

    fn file(&self, i: u32) -> &OnlineEntry {
        &self.index.files[i as usize]
    }

    fn find(&self, rel: &str) -> Option<&OnlineEntry> {
        let h = hash_ic(rel);
        let from = self.by_path.partition_point(|x| x.0 < h);
        // dos con la misma ruta: el último, como un diccionario
        self.by_path[from..].iter().take_while(|x| x.0 == h).map(|x| self.file(x.1)).filter(|f| eq_ic(&f.path, rel)).last()
    }

    fn extras<'a>(&'a self, rel: &'a str) -> impl Iterator<Item = &'a str> {
        let h = hash_ic(rel);
        let from = self.extras.partition_point(|x| x.0 < h);
        self.extras[from..]
            .iter()
            .take_while(move |x| x.0 == h)
            .map(|x| self.file(x.1).path.as_str())
            .filter(move |p| eq_ic(text::parent(p).unwrap_or(""), rel))
    }

    fn subfolders<'a>(&'a self, rel: &'a str) -> impl Iterator<Item = &'a str> {
        let h = hash_ic(rel);
        let from = self.dirs.partition_point(|x| x.0 < h);
        self.dirs[from..]
            .iter()
            .take_while(move |x| x.0 == h)
            .map(|x| &self.file(x.1).path[..x.2 as usize])
            .filter(move |d| eq_ic(text::parent(d).unwrap_or(""), rel))
    }
}

#[derive(Default)]
struct Sources {
    list: Vec<OnlineSource>,
    /// Por el id de la carpeta, en minúsculas.
    loaded: HashMap<String, Loaded>,
}

/// Carátulas y letras ya bajadas en esta sesión: solo en memoria. Las carátulas se sueltan en cuanto están en el disco, así
/// que aquí casi siempre hay letras y lo que no se pudo guardar.
#[derive(Default)]
struct Small {
    bytes: HashMap<String, Arc<Vec<u8>>>,
    order: VecDeque<String>,
    total: usize,
}
const SMALL_MAX_FILES: usize = 120;
const SMALL_MAX_BYTES: usize = 8 << 20;

const COVER_MAX_WIDTH: u32 = 640; // basta para la cabecera grande (500 px) y el reproductor
const COVER_KEEP_AS_IS: usize = 300 * 1024; // las pequeñas se guardan tal cual

pub struct OnlineLibrary {
    net: Arc<Net>,
    /// Con la que empiezan las rutas de las canciones: solo un nombre, ahí no hay música.
    base: String,
    /// Donde se guardan de verdad los índices y las carátulas.
    dir: PathBuf,
    st: RwLock<Sources>,
    files: RemoteFiles,
    small: Mutex<Small>,
    cover_locks: Mutex<HashMap<String, (Arc<Gate>, usize)>>,
}

fn read<T>(l: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(|e| e.into_inner())
}
fn write<T>(l: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(|e| e.into_inner())
}

impl OnlineLibrary {
    pub fn new(net: Arc<Net>) -> Self {
        let dir = net.file("online");
        let base = net.cfg.online_names.clone().unwrap_or_else(|| dir.to_string_lossy().into_owned());
        OnlineLibrary { net, base, dir, st: RwLock::default(), files: RemoteFiles::default(), small: Mutex::default(), cover_locks: Mutex::default() }
    }

    pub fn net(&self) -> &Arc<Net> {
        &self.net
    }

    // ---------- rutas ----------

    /// La carpeta (en la biblioteca) de la que cuelgan todas.
    pub fn base_dir(&self) -> &str {
        &self.base
    }

    pub fn root_path(&self, s: &OnlineSource) -> String {
        format!("{}\\{}", self.base, s.id)
    }

    fn index_file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    pub fn sources(&self) -> Vec<OnlineSource> {
        read(&self.st).list.clone()
    }

    pub fn is_online(&self, path: &str) -> bool {
        self.inside(path).is_some()
    }

    /// Lo que va detrás de la carpeta de todas: «id» o «id\lo demás».
    fn inside<'a>(&self, path: &'a str) -> Option<&'a str> {
        // lo primero, lo barato: se pregunta por cada canción de la biblioteca
        let rest = path.get(self.base.len()..)?.strip_prefix('\\')?;
        (!rest.is_empty() && starts_ic(path, &self.base)).then_some(rest)
    }

    /// El id de la carpeta en línea y la ruta dentro de ella («» = su raíz).
    fn split<'a>(&self, path: &'a str) -> Option<(&'a str, &'a str)> {
        let rest = self.inside(path)?;
        Some(rest.split_once('\\').unwrap_or((rest, "")))
    }

    pub fn source_of(&self, path: &str) -> Option<OnlineSource> {
        let (id, _) = self.split(path)?;
        read(&self.st).list.iter().find(|s| eq_ic(&s.id, id)).cloned()
    }

    pub fn is_online_root(&self, path: &str) -> bool {
        self.root_name(path).is_some()
    }

    /// El nombre que le puso el usuario, si es la raíz de una carpeta en línea.
    pub fn root_name(&self, path: &str) -> Option<String> {
        let rest = self.inside(path)?;
        read(&self.st).list.iter().find(|s| eq_ic(&s.id, rest)).map(|s| s.name.clone())
    }

    /// ¿Está conectada la carpeta en línea de esta ruta? (las del disco, siempre)
    pub fn is_connected(&self, path: &str) -> bool {
        let Some((id, _)) = self.split(path) else { return true };
        read(&self.st).list.iter().find(|s| eq_ic(&s.id, id)).is_none_or(|s| s.enabled)
    }

    fn with<T>(&self, path: &str, f: impl FnOnce(&Loaded, &str) -> Option<T>) -> Option<T> {
        let (id, rel) = self.split(path)?;
        let st = read(&self.st);
        // una que ya se quitó no cuenta aunque quede su índice
        f(st.loaded.get(&text::lower(id)).filter(|_| st.list.iter().any(|s| eq_ic(&s.id, id)))?, rel)
    }

    fn full(&self, path: &str, rel: &str) -> String {
        let id = self.split(path).map_or("", |x| x.0);
        format!("{}\\{id}\\{rel}", self.base)
    }

    pub fn find(&self, path: &str) -> Option<OnlineEntry> {
        self.with(path, |l, rel| l.find(rel).cloned())
    }

    pub(crate) fn url_of(&self, path: &str) -> Option<String> {
        self.with(path, |l, rel| l.find(rel).map(|f| f.url.clone()))
    }

    /// Subcarpetas de una carpeta en línea, según su índice (en el disco no existen).
    pub fn subfolders_of(&self, dir: &str) -> Vec<String> {
        self.with(dir, |l, rel| Some(l.subfolders(rel).map(|d| self.full(dir, d)).collect())).unwrap_or_default()
    }

    /// Página web de un archivo o carpeta en línea (para abrirla en el navegador), o la URL de la carpeta.
    pub fn web_url(&self, path: &str) -> Option<String> {
        let own = self.with(path, |l, rel| {
            l.find(rel).and_then(|f| f.web.clone()).or_else(|| if rel.is_empty() { None } else { l.index.folders.get(rel).cloned() })
        });
        own.or_else(|| self.source_of(path).map(|s| s.url))
    }

    /// Imágenes (posibles carátulas) de una carpeta en línea, por su ruta en la biblioteca.
    pub fn images_in(&self, dir: &str) -> Vec<String> {
        self.with(dir, |l, rel| Some(l.extras(rel).filter(|p| one_of(p, &IMAGE_EXTENSIONS)).map(|p| self.full(dir, p)).collect()))
            .unwrap_or_default()
    }

    /// El .lrc con el mismo nombre que la canción, si lo hay en la carpeta en línea.
    pub fn lrc_for(&self, song: &str) -> Option<String> {
        self.with(song, |l, rel| {
            let name = file_stem(rel);
            l.extras(text::parent(rel).unwrap_or(""))
                .find(|p| eq_ic(extension(p), ".lrc") && eq_ic(file_stem(p), name))
                .map(|p| self.full(song, p))
        })
    }

    /// Canciones de una carpeta en línea (rutas en la biblioteca), para el escaneo de la biblioteca.
    pub fn audio_files(&self, root: &str) -> Vec<String> {
        if !self.source_of(root).is_some_and(|s| s.enabled) {
            return Vec::new();
        }
        self.with(root, |l, _| {
            Some(l.index.files.iter().filter(|f| one_of(&f.path, &AUDIO_EXTENSIONS)).map(|f| format!("{root}\\{}", f.path)).collect())
        })
        .unwrap_or_default()
    }

    // ---------- leer ----------

    /// Un archivo pequeño entero (carátula, letra), descargado a memoria.
    pub fn read_all_bytes(&self, path: &str, ct: &Cancel) -> Option<Arc<Vec<u8>>> {
        let url = self.url_of(path)?;
        if let Some(b) = lock(&self.small).bytes.get(&url) {
            return Some(b.clone());
        }
        let until = Instant::now() + Duration::from_secs(30);
        let bytes = self.net.send_online(Request::get(&url), ct, Some(until)).and_then(|r| r.check()?.bytes(256 << 20, Some(until))).ok()?;
        let bytes = Arc::new(bytes);
        let mut s = lock(&self.small);
        if !s.bytes.contains_key(&url) {
            s.total += bytes.len();
            s.order.push_back(url.clone());
            s.bytes.insert(url, bytes.clone());
        }
        while s.order.len() > SMALL_MAX_FILES || s.total > SMALL_MAX_BYTES {
            let Some(old) = s.order.pop_front() else { break };
            if let Some(b) = s.bytes.remove(&old) {
                s.total -= b.len();
            }
        }
        Some(bytes)
    }

    /// Ya está guardado en el disco y se leerá de ahí: no hace falta también en memoria.
    fn forget_bytes(&self, url: &str) {
        let mut s = lock(&self.small);
        if let Some(b) = s.bytes.remove(url) {
            s.total -= b.len();
            s.order.retain(|u| u != url);
        }
    }

    /// Abre un archivo en línea para leer sus etiquetas (pidiendo solo los trozos que hagan falta).
    pub fn open_tags(&self, path: &str, ct: &Cancel) -> Result<RemoteStream, NetError> {
        let url = self.url_of(path).ok_or_else(gone)?;
        let until = Instant::now() + Duration::from_secs(30);
        let name = format!("etiquetas {}", file_name(path));
        Ok(RemoteStream::new(RemoteFile::open(&self.net, &url, &name, OpenOptions::default(), ct, Some(until))?))
    }

    /// Lo que se reproduce: un flujo que va leyendo de la nube (y bajando por delante para no cortarse).
    pub fn open_stream(&self, path: &str, ct: &Cancel) -> Result<RemoteStream, NetError> {
        let url = self.url_of(path).ok_or_else(gone)?;
        Ok(RemoteStream::new(self.files.get(&self.net, &url, file_name(path), ct)?))
    }

    /// Lo ya bajado de la que suena, para analizarla según llega sin pedir nada aparte (`None` si no está abierta para
    /// sonar).
    pub fn open_downloaded(&self, path: &str, ct: &Cancel) -> Option<DownloadedStream> {
        Some(DownloadedStream::new(self.files.opened(&self.url_of(path)?)?, ct.clone()))
    }

    /// Esta es la que suena: el resto de canciones en línea abiertas dejan de descargarse.
    pub fn focus(&self, path: &str) {
        if let Some(url) = self.url_of(path) {
            self.files.focus(&url);
        }
    }

    /// Las canciones en línea abiertas para sonar.
    pub fn open_files(&self) -> &RemoteFiles {
        &self.files
    }

    // ---------- carátulas ----------

    fn cover_dir(&self, id: &str) -> PathBuf {
        self.dir.join("covers").join(id)
    }

    /// Una imagen de la carpeta, como carátula (ver [`Self::embedded_cover`]).
    pub fn image_cover(&self, path: &str, ct: &Cancel) -> Option<Vec<u8>> {
        self.cover(path, None, ct)
    }

    /// Carátula de un archivo en línea: una imagen de la carpeta o la incrustada en una canción. La primera vez se baja
    /// (las incrustadas en un FLAC pueden pesar varios MB) y se guarda en pequeño en el disco; las siguientes, también al
    /// volver a abrir Echoplex, salen de ahí al momento. Solo carátulas: la música nunca se guarda.
    pub fn embedded_cover(&self, path: &str, reader: PictureReader, ct: &Cancel) -> Option<Vec<u8>> {
        self.cover(path, Some(reader), ct)
    }

    fn cover(&self, path: &str, embedded: Option<PictureReader>, ct: &Cancel) -> Option<Vec<u8>> {
        let url = self.url_of(path)?;
        let dir = self.cover_dir(&self.source_of(path)?.id);
        let kind = if embedded.is_some() { "incrustada|" } else { "imagen|" };
        let name = cover_name(kind, &url);
        let file = dir.join(format!("{name}.jpg"));
        let none = dir.join(format!("{name}.none")); // la canción no trae carátula: no se vuelve a mirar
        // la misma carátula pedida a la vez (a dos tamaños, desde dos sitios): se baja una vez y la otra la lee del disco
        let _turn = CoverTurn::take(self, name, ct)?;
        if let Ok(b) = std::fs::read(&file) {
            return Some(b);
        }
        if none.exists() {
            return None;
        }
        let bytes = match embedded {
            Some(read_picture) => read_picture(self.open_tags(path, ct).ok()?).ok()?,
            None => {
                let b = self.read_all_bytes(path, ct)?;
                Some(b.as_ref().clone())
            }
        };
        let _ = std::fs::create_dir_all(&dir);
        let Some(bytes) = bytes else {
            let _ = std::fs::write(&none, []);
            return None;
        };
        let small = image::shrink(bytes, COVER_KEEP_AS_IS, COVER_MAX_WIDTH);
        // sin guardar, la próxima vez se baja otra vez
        if write_atomic(&file, &small).is_ok() && embedded.is_none() {
            self.forget_bytes(&url);
        }
        Some(small)
    }

    // ---------- configuración e índices ----------

    /// Carga las carpetas configuradas y sus índices guardados (al abrir: así se ven al momento, sin red).
    pub fn load(&self, sources: Vec<OnlineSource>) {
        let list: Vec<_> = sources.into_iter().filter(|s| !s.id.is_empty()).collect();
        let mut loaded = HashMap::new();
        for s in &list {
            if self.is_onedrive(&s.url) {
                self.net.onedrive.register(&s.url);
            }
            // si está dañado, se volverá a leer de internet
            if let Some(index) = read_text(&self.index_file(&s.id)).ok().and_then(|t| serde_json::from_str(&t).ok()) {
                loaded.insert(text::lower(&s.id), Loaded::new(index));
            }
        }
        *write(&self.st) = Sources { list, loaded };
    }

    fn is_onedrive(&self, url: &str) -> bool {
        Url::parse(url).is_some_and(|u| onedrive::is_link(&u, &self.net.cfg.sites.onedrive_host))
    }

    /// ¿Tiene ya un índice (guardado o recién leído)?
    pub fn has_index(&self, s: &OnlineSource) -> bool {
        read(&self.st).loaded.contains_key(&text::lower(&s.id))
    }

    /// Cuántas canciones tiene su índice.
    pub fn song_count(&self, s: &OnlineSource) -> usize {
        read(&self.st).loaded.get(&text::lower(&s.id)).map_or(0, |l| songs_in(&l.index.files))
    }

    /// Guarda el índice nuevo de una carpeta. Devuelve si cambió algo (archivos nuevos, quitados o movidos).
    pub fn set_index(&self, s: &OnlineSource, mut index: OnlineIndex) -> bool {
        let id = text::lower(&s.id);
        let changed = {
            let st = read(&self.st);
            match st.loaded.get(&id) {
                None => true,
                Some(old) => {
                    if index.other.is_empty() {
                        index.other = old.index.other.clone();
                    }
                    !old.index.files.iter().map(|f| (&f.path, &f.url)).eq(index.files.iter().map(|f| (&f.path, &f.url)))
                }
            }
        };
        self.save_index(&s.id, &index);
        let loaded = Loaded::new(index);
        write(&self.st).loaded.insert(id, loaded);
        changed
    }

    fn save_index(&self, id: &str, index: &OnlineIndex) {
        if let Ok(b) = serde_json::to_vec(index) {
            let _ = write_atomic(&self.index_file(id), &b); // sin índice guardado, se volverá a leer al abrir
        }
    }

    pub fn add(&self, s: OnlineSource) {
        if self.is_onedrive(&s.url) {
            self.net.onedrive.register(&s.url);
        }
        let mut st = write(&self.st);
        st.list.retain(|x| x.id != s.id);
        st.list.push(s);
    }

    /// Al quitar una carpeta en línea, su índice y sus carátulas guardadas también se van.
    pub fn forget(&self, s: &OnlineSource) {
        {
            let mut st = write(&self.st);
            st.list.retain(|x| x.id != s.id);
            st.loaded.remove(&text::lower(&s.id));
            if !st.list.iter().any(|x| x.url.trim() == s.url.trim()) {
                self.net.onedrive.unregister(&s.url);
            }
        }
        if s.id.is_empty() || s.id.contains(['\\', '/', ':']) || s.id.contains("..") {
            return; // un id raro no puede acabar borrando otra carpeta
        }
        let _ = std::fs::remove_file(self.index_file(&s.id));
        let _ = std::fs::remove_dir_all(self.cover_dir(&s.id));
    }

    // ---------- leer qué hay en una URL ----------

    /// Lee el contenido de una URL: una carpeta compartida de Google Drive o de OneDrive (con sus subcarpetas), un archivo de
    /// Drive, el listado de carpetas de un servidor web (con sus subcarpetas) o un enlace directo a un archivo de audio.
    pub fn list(&self, url: &str, progress: Progress, ct: &Cancel) -> Result<OnlineIndex, NetError> {
        let url = url.trim();
        let uri = Url::parse(url).ok_or_else(|| NetError::msg("Eso no es una dirección web (tiene que empezar por http:// o https://)"))?;
        let sites = &self.net.cfg.sites;
        let mut index = OnlineIndex { updated: time::to_iso(time::now()), ..Default::default() };
        let is_drive = sites.drive_hosts.iter().any(|h| uri.is_host(h) || text::ends_ic(&uri.host, h));
        let empty;
        if onedrive::is_link(&uri, &sites.onedrive_host) {
            self.list_onedrive(url, &mut index, progress, ct)?;
            empty = "En esa carpeta de OneDrive no hay archivos de audio que Echoplex pueda leer";
        } else if let Some(folder) = drive::folder_id(url).filter(|_| is_drive && !url.contains("/file/d/")) {
            self.list_drive(folder, drive::resource_key(url), &mut index, progress, ct)?;
            empty = "No se ve ningún archivo: comprueba que la carpeta está compartida como «Cualquier persona con el enlace» y que tiene música";
        } else if let Some(id) = drive::file_id(url).filter(|_| is_drive) {
            index.files.push(self.drive_file(id, ct)?);
            empty = "";
        } else {
            self.list_web(&uri, &mut index, progress, ct)?;
            empty = "En esa dirección no hay archivos de audio que Echoplex pueda leer";
        }
        if index.files.is_empty() {
            return Err(NetError::msg(empty));
        }
        if songs_in(&index.files) == 0 {
            return Err(NetError::msg("En esa dirección no hay ninguna canción (solo otros archivos)"));
        }
        Ok(index)
    }
}

/// Turno para una carátula; al soltarlo se olvida, para no guardar uno por cada carátula vista.
struct CoverTurn<'a> {
    lib: &'a OnlineLibrary,
    name: String,
    pass: Option<crate::cancel::Pass>,
}

impl<'a> CoverTurn<'a> {
    fn take(lib: &'a OnlineLibrary, name: String, ct: &Cancel) -> Option<Self> {
        let gate = {
            let mut l = lock(&lib.cover_locks);
            let e = l.entry(name.clone()).or_insert_with(|| (Arc::new(Gate::new(1)), 0));
            e.1 += 1;
            e.0.clone()
        };
        let mut turn = CoverTurn { lib, name, pass: None };
        turn.pass = Some(gate.enter(ct, None).ok()?);
        Some(turn)
    }
}

impl Drop for CoverTurn<'_> {
    fn drop(&mut self) {
        self.pass = None;
        let mut l = lock(&self.lib.cover_locks);
        if let Some(e) = l.get_mut(&self.name) {
            e.1 -= 1;
            if e.1 == 0 {
                l.remove(&self.name);
            }
        }
    }
}

fn gone() -> NetError {
    NetError::msg("La canción ya no está en la carpeta en línea")
}

pub(crate) fn cover_name(kind: &str, url: &str) -> String {
    let mut h = text::hex(&text::sha1(format!("{kind}{url}").as_bytes()));
    h.truncate(24);
    h
}

fn songs_in(files: &[OnlineEntry]) -> usize {
    files.iter().filter(|f| one_of(&f.path, &AUDIO_EXTENSIONS)).count()
}

/// Nombre válido como nombre de archivo o carpeta en Windows (para la ruta en la biblioteca).
pub(crate) fn clean(name: &str) -> String {
    let s: String = name.chars().map(|c| if (c as u32) < 32 || "\"<>|:*?\\/".contains(c) { '_' } else { c }).collect();
    let s = s.trim().trim_end_matches('.');
    if s.is_empty() { "_".into() } else { s.into() }
}

fn join(rel: &str, name: &str) -> String {
    if rel.is_empty() { clean(name) } else { format!("{rel}\\{}", clean(name)) }
}
