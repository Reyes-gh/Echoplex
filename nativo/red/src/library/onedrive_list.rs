//! Una carpeta (o un archivo) compartida de OneDrive con sus subcarpetas, y si ha cambiado algo desde la última vez.

use super::*;
use crate::cancel::wait_until;
use serde_json::Value;
use std::sync::Condvar;

/// Subcarpetas que se leen a la vez: cada una tarda medio segundo en contestar, y con muchos álbumes en fila se haría eterno.
const PARALLEL: usize = 4;

fn string(v: &Value, key: &str) -> Option<String> {
    v.get(key)?.as_str().map(str::to_owned)
}

/// Lo que queda por recorrer (carpeta y profundidad) y lo encontrado hasta ahora.
struct Work {
    pending: VecDeque<(String, String, u32)>,
    busy: usize,
    files: Vec<OnlineEntry>,
    folders: BTreeMap<String, String>,
    songs: usize,
    error: Option<NetError>,
}

impl OnlineLibrary {
    fn onedrive_json(&self, url: &str, ct: &Cancel, root: bool) -> Result<Value, NetError> {
        let until = Some(Instant::now() + Duration::from_secs(90));
        let resp = self.net.send_online(Request::get(url), ct, until)?;
        if matches!(resp.status, 400 | 401 | 403 | 404) {
            let text = if root {
                "OneDrive no deja ver la carpeta: compártela como «Cualquier persona con el enlace» y pega el enlace de «Copiar vínculo»"
            } else {
                "OneDrive dejó de dejar ver una de las subcarpetas (¿se ha dejado de compartir?)"
            };
            return Err(NetError::Message(text.into(), Some(resp.status)));
        }
        resp.check()?.json(until)
    }

    // dirección fija de descarga (la otra caduca a la hora); se descarga con el permiso de invitado en la cabecera
    fn onedrive_download(&self, item: &Value) -> Option<String> {
        string(item, "@content.downloadUrlNoAuth").filter(|u| !u.is_empty()).or_else(|| {
            let drive = item.get("parentReference")?.get("driveId")?.as_str()?;
            Some(format!("{}/drives/{drive}/items/{}/content", self.net.cfg.sites.onedrive_api, item.get("id")?.as_str()?))
        })
    }

    pub(super) fn list_onedrive(&self, link: &str, index: &mut OnlineIndex, progress: Progress, ct: &Cancel) -> Result<(), NetError> {
        let api = &self.net.cfg.sites.onedrive_api;
        self.net.onedrive.register(link);
        progress(0, "");
        let root = self.onedrive_json(&format!("{api}/shares/{}/driveitem", onedrive::share_id(link)), ct, true)?;
        let web = |item: &Value| string(item, "webUrl");
        if root.get("file").is_some() {
            let name = string(&root, "name").unwrap_or_default();
            if let Some(url) = self.onedrive_download(&root).filter(|_| one_of(&name, &WANTED)) {
                index.files.push(OnlineEntry { path: clean(&name), url, web: web(&root).or_else(|| Some(link.to_owned())) });
            }
            return Ok(());
        }
        let drive = root.get("parentReference").and_then(|p| string(p, "driveId"));
        let (Some(drive), Some(root_id)) = (drive, string(&root, "id")) else {
            return Err(NetError::msg("OneDrive no dice dónde está la carpeta: prueba a copiar el enlace otra vez desde «Compartir»"));
        };
        index.folders.insert(String::new(), web(&root).unwrap_or_else(|| link.to_owned()));
        // antes de recorrer: lo que cambie mientras se lista saldrá en la próxima comprobación
        index.delta = self.latest_delta(&drive, &root_id, ct)?;

        // si una falla, las demás se cortan: el listado ya no vale
        let ct = Cancel::linked(&[ct]);
        let work = Mutex::new(Work {
            pending: VecDeque::from([(root_id, String::new(), 0)]),
            busy: 0,
            files: Vec::new(),
            folders: BTreeMap::new(),
            songs: 0,
            error: None,
        });
        let cv = Condvar::new();
        std::thread::scope(|s| {
            let run = || self.onedrive_worker(&drive, link, &work, &cv, progress, &ct);
            for _ in 1..PARALLEL {
                // sin más hilos se sigue con los que haya
                let _ = std::thread::Builder::new().stack_size(256 * 1024).spawn_scoped(s, run);
            }
            run();
        });
        let work = work.into_inner().unwrap_or_else(|e| e.into_inner());
        if let Some(e) = work.error {
            return Err(e);
        }
        index.folders.extend(work.folders);
        // siempre en el mismo orden (se leen a la vez): así al comprobar cambios no parece que se movió todo
        index.files = work.files;
        index.files.sort_by(|a, b| text::cmp_ic(&a.path, &b.path));
        Ok(())
    }

    fn onedrive_worker(&self, drive: &str, link: &str, work: &Mutex<Work>, cv: &Condvar, progress: Progress, ct: &Cancel) {
        let mut w = lock(work);
        loop {
            if w.error.is_some() || (w.pending.is_empty() && w.busy == 0) {
                return;
            }
            let Some((id, rel, depth)) = w.pending.pop_front() else {
                w = wait_until(cv, w, None).0;
                continue;
            };
            w.busy += 1;
            drop(w);
            let result = self.onedrive_folder(drive, link, &id, &rel, depth, work, cv, ct);
            w = lock(work);
            w.busy -= 1;
            match result {
                Ok(()) => {
                    let songs = w.songs;
                    drop(w);
                    progress(songs, &rel);
                    w = lock(work);
                }
                Err(e) if w.error.is_none() => {
                    w.error = Some(e);
                    drop(w);
                    ct.cancel();
                    w = lock(work);
                }
                Err(_) => {}
            }
            cv.notify_all();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn onedrive_folder(&self, drive: &str, link: &str, id: &str, rel: &str, depth: u32, work: &Mutex<Work>, cv: &Condvar, ct: &Cancel) -> Result<(), NetError> {
        let mut next = Some(format!("{}/drives/{drive}/items/{id}/children?$top=999", self.net.cfg.sites.onedrive_api));
        while let Some(url) = next {
            let page = self.onedrive_json(&url, ct, false)?;
            let items = page.get("value").and_then(Value::as_array).ok_or_else(|| NetError::msg("OneDrive contestó algo que no se entiende"))?;
            let mut w = lock(work);
            for item in items {
                let title = item.get("name").and_then(Value::as_str).unwrap_or("");
                let Some(item_id) = string(item, "id").filter(|_| !title.is_empty()) else { continue };
                let path = join(rel, title);
                if item.get("folder").is_some() {
                    w.folders.insert(path.clone(), string(item, "webUrl").unwrap_or_else(|| link.to_owned()));
                    if depth < 12 {
                        w.pending.push_back((item_id, path, depth + 1));
                        cv.notify_one();
                    }
                } else if item.get("file").is_some() && one_of(title, &WANTED) {
                    let Some(url) = self.onedrive_download(item) else { continue };
                    w.songs += usize::from(one_of(title, &AUDIO_EXTENSIONS));
                    w.files.push(OnlineEntry { path, url, web: string(item, "webUrl") });
                }
            }
            next = string(&page, "@odata.nextLink");
        }
        Ok(())
    }

    /// El punto de partida para preguntar luego solo por los cambios (sin recorrer nada: OneDrive lo da al momento). Sin él,
    /// al abrir se vuelve a listar todo. Solo falla si se cancela.
    fn latest_delta(&self, drive: &str, root: &str, ct: &Cancel) -> Result<Option<String>, NetError> {
        match self.onedrive_json(&format!("{}/drives/{drive}/items/{root}/delta?token=latest", self.net.cfg.sites.onedrive_api), ct, false) {
            Ok(j) => Ok(string(&j, "@odata.deltaLink")),
            Err(NetError::Cancelled) => Err(NetError::Cancelled),
            Err(_) => Ok(None),
        }
    }

    fn set_delta(&self, s: &OnlineSource, delta: String) {
        let index = {
            let mut st = write(&self.st);
            let Some(l) = st.loaded.get_mut(&text::lower(&s.id)) else { return };
            l.index.delta = Some(delta);
            serde_json::to_vec(&l.index)
        };
        if let Ok(b) = index {
            let _ = write_atomic(&self.index_file(&s.id), &b);
        }
    }

    /// ¿Seguro que no ha cambiado nada desde el último listado? OneDrive lo dice en una sola petición (en vez de volver a
    /// recorrer cientos de carpetas al abrir Echoplex); de las demás no se sabe sin listarlas, así que da `false`.
    pub fn unchanged(&self, s: &OnlineSource, ct: &Cancel) -> Result<bool, NetError> {
        if !self.is_onedrive(&s.url) {
            return Ok(false);
        }
        let Some(delta) = read(&self.st).loaded.get(&text::lower(&s.id)).map(|l| l.index.delta.clone()) else { return Ok(false) };
        let result = match delta {
            Some(link) => self.check_delta(s, link, ct),
            None => self.adopt_delta(s, ct),
        };
        match result {
            Err(NetError::Cancelled) => Err(NetError::Cancelled),
            Err(e) => {
                self.net.trace(|| format!("OneDrive «{}»: no se pudo preguntar por los cambios ({e}), se vuelve a listar", s.name));
                Ok(false)
            }
            ok => ok,
        }
    }

    fn check_delta(&self, s: &OnlineSource, link: String, ct: &Cancel) -> Result<bool, NetError> {
        let clock = Instant::now();
        let (mut next, mut latest, mut changes) = (Some(link), None, 0);
        for _ in 0..50 {
            let Some(url) = next.take().filter(|_| changes == 0) else { break };
            let json = self.onedrive_json(&url, ct, false)?;
            changes += json.get("value").and_then(Value::as_array).ok_or_else(|| NetError::msg("OneDrive contestó algo que no se entiende"))?.len();
            latest = string(&json, "@odata.deltaLink").or(latest);
            next = string(&json, "@odata.nextLink");
        }
        self.net.trace(|| {
            if changes == 0 {
                format!("OneDrive «{}»: sin cambios (comprobado en {} ms)", s.name, clock.elapsed().as_millis())
            } else {
                format!("OneDrive «{}»: hay cambios, se vuelve a listar", s.name)
            }
        });
        let Some(latest) = latest.filter(|_| changes == 0) else { return Ok(false) };
        self.set_delta(s, latest);
        Ok(true)
    }

    /// Un índice guardado antes de que hubiera comprobación rápida (sale de un listado completo): se le pone el punto de
    /// partida de ahora en vez de volver a recorrerlo todo. Si el listado completo nunca llegaba a terminar (Echoplex se
    /// cerraba antes), sin esto cada arranque volvía a empezar de cero.
    fn adopt_delta(&self, s: &OnlineSource, ct: &Cancel) -> Result<bool, NetError> {
        let url = format!("{}/shares/{}/driveitem?$select=id,parentReference", self.net.cfg.sites.onedrive_api, onedrive::share_id(&s.url));
        let root = self.onedrive_json(&url, ct, true)?;
        let drive = root.get("parentReference").and_then(|p| string(p, "driveId"));
        let (Some(drive), Some(id)) = (drive, string(&root, "id")) else { return Ok(false) };
        let Some(latest) = self.latest_delta(&drive, &id, ct)? else { return Ok(false) };
        self.set_delta(s, latest);
        self.net.trace(|| format!("OneDrive «{}»: desde ahora los cambios se comprueban en una sola petición", s.name));
        Ok(true)
    }
}
