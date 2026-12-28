//! Listado de carpetas de un servidor web (Apache, nginx…): enlaces a archivos y a subcarpetas de debajo.

use super::*;
use crate::text::{html_decode, unescape};

/// El `href` de cada `<a>` de la página, sin descifrar.
pub(super) fn links(html: &str) -> Vec<&str> {
    let b = html.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(p) = html[at..].find("<") {
        let tag = at + p;
        at = tag + 1;
        if !b.get(tag + 1).is_some_and(|c| c.eq_ignore_ascii_case(&b'a')) || !html[tag + 2..].starts_with(char::is_whitespace) {
            continue;
        }
        let end = html[tag..].find('>').map_or(html.len(), |e| tag + e);
        // el último de la etiqueta que valga
        let found = (tag + 3..=end).rev().filter(|&i| b.len() >= i + 4 && b[i..i + 4].eq_ignore_ascii_case(b"href")).find_map(|i| {
            let r = html[i + 4..].trim_start().strip_prefix('=')?.trim_start();
            let r = r.strip_prefix(['"', '\''])?;
            let stop = r.find(['"', '\'', '#'])?;
            (stop > 0 && !r[stop..].starts_with('#')).then(|| {
                let start = r.as_ptr() as usize - html.as_ptr() as usize;
                (start, start + stop)
            })
        });
        if let Some((s, e)) = found {
            out.push(&html[s..e]);
            at = e + 1;
        }
    }
    out
}

struct Walk<'a> {
    index: &'a mut OnlineIndex,
    progress: Progress<'a>,
    /// Lo pedido: no se sale de ahí.
    base: String,
    seen: HashSet<String>,
    ct: &'a Cancel,
}

fn last_segment(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or("")
}

impl OnlineLibrary {
    pub(super) fn list_web(&self, uri: &Url, index: &mut OnlineIndex, progress: Progress, ct: &Cancel) -> Result<(), NetError> {
        let base = uri.path[..uri.path.rfind('/').map_or(0, |i| i + 1)].to_owned();
        self.web_folder(uri, "", 0, &mut Walk { index, progress, base, seen: HashSet::new(), ct })
    }

    fn web_folder(&self, uri: &Url, rel: &str, depth: u32, w: &mut Walk) -> Result<(), NetError> {
        let address = uri.to_string();
        if depth > 12 || !w.seen.insert(address.clone()) || w.seen.len() > 2000 {
            return Ok(());
        }
        let direct = |name: &str| OnlineEntry { path: clean(name), url: address.clone(), web: Some(address.clone()) };
        // un enlace directo a un archivo de audio
        let own_name = unescape(last_segment(&uri.path));
        if depth == 0 && one_of(&unescape(&uri.path), &WANTED) {
            w.index.files.push(direct(&own_name));
            return Ok(());
        }
        (w.progress)(songs_in(&w.index.files), rel);
        let until = Some(Instant::now() + Duration::from_secs(30));
        let mut resp = self.net.send_online(Request::get(&address), w.ct, until)?.check()?;
        let kind = resp.media_type().unwrap_or_default();
        if kind.starts_with("audio/") && depth == 0 {
            w.index.files.push(direct(&resp.file_name().unwrap_or(own_name)));
            return Ok(());
        }
        if !kind.contains("html") {
            return Ok(());
        }
        if depth == 0 {
            w.index.folders.insert(String::new(), address);
        }
        let html = resp.text(until)?;
        drop(resp);
        let inside = if uri.path.ends_with('/') { uri.path.clone() } else { format!("{}/", uri.path) };
        for href in links(&html) {
            let href = html_decode(href);
            if href.starts_with('?') || starts_ic(&href, "mailto:") {
                continue;
            }
            let Some(target) = uri.join(&href).filter(|t| t.host == uri.host) else { continue };
            // solo lo que cuelga de la carpeta pedida (nada de «subir un nivel» ni otras partes del sitio)
            if !target.path.starts_with(&w.base) || target.path.len() <= uri.path.len() || !target.path.starts_with(&inside) {
                continue;
            }
            let name = unescape(last_segment(target.path.trim_end_matches('/')));
            if name.is_empty() || !target.query.is_empty() {
                continue;
            }
            if target.path.ends_with('/') {
                let sub = join(rel, &name);
                w.index.folders.insert(sub.clone(), target.to_string());
                self.web_folder(&target, &sub, depth + 1, w)?;
            } else if one_of(&name, &WANTED) {
                let t = target.to_string();
                w.index.files.push(OnlineEntry { path: join(rel, &name), url: t.clone(), web: Some(t) });
            }
        }
        Ok(())
    }
}
