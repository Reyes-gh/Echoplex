//! Carpetas y archivos compartidos de Google Drive, con la página que Drive da para incrustarlas (sin clave ni cuenta).

use super::*;
use crate::text::html_decode;

fn id_chars(s: &str) -> &str {
    let end = s.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(s.len());
    &s[..end]
}

/// El identificador (10 letras o más) que va detrás de la primera de estas marcas que lo tenga.
fn after_mark<'a>(s: &'a str, marks: &[&str], min: usize) -> Option<&'a str> {
    let mut at = 0;
    while at < s.len() {
        let (pos, len) = marks.iter().filter_map(|m| s[at..].find(m).map(|p| (at + p, m.len()))).min()?;
        let id = id_chars(&s[pos + len..]);
        if id.len() >= min {
            return Some(id);
        }
        at = pos + 1;
    }
    None
}

pub(super) fn folder_id(url: &str) -> Option<&str> {
    after_mark(url, &["/folders/", "?id=", "&id="], 10)
}

pub(super) fn file_id(url: &str) -> Option<&str> {
    after_mark(url, &["/file/d/", "/open?id=", "/uc?id="], 10).or_else(|| {
        // /uc?export=download&id=…
        let rest = &url[url.find("/uc?")? + 4..];
        after_mark(&rest[..rest.find('#').unwrap_or(rest.len())], &["&id="], 10)
    })
}

pub(super) fn resource_key(url: &str) -> Option<&str> {
    after_mark(url, &["?resourcekey=", "&resourcekey="], 1)
}

/// Cada entrada de la página de una carpeta: el enlace y el título, sin descifrar.
pub(super) fn entries(html: &str) -> Vec<(&str, &str)> {
    const ENTRY: &str = "<div class=\"flip-entry\" id=\"entry-";
    const LINK: &str = "<a href=\"";
    const TITLE: &str = "<div class=\"flip-entry-title\">";
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(p) = html[at..].find(ENTRY) {
        let body = at + p + ENTRY.len();
        at = body;
        let found = (|| {
            let link = body + html[body..].find(LINK)? + LINK.len();
            let href = &html[link..link + html[link..].find('"')?];
            let title = link + html[link..].find(TITLE)? + TITLE.len();
            let end = html[title..].find('<')?;
            Some((href, &html[title..title + end], title + end))
        })();
        if let Some((href, title, end)) = found {
            out.push((href, title));
            at = end;
        }
    }
    out
}

const PRIVATE: &str = "Drive no deja ver la carpeta: compártela como «Cualquier persona con el enlace»";

impl OnlineLibrary {
    fn drive_download(&self, id: &str) -> String {
        format!("{}/download?id={id}&export=download&confirm=t", self.net.cfg.sites.drive_download)
    }

    fn drive_entry(&self, id: &str, path: String) -> OnlineEntry {
        OnlineEntry { path, url: self.drive_download(id), web: Some(format!("https://drive.google.com/file/d/{id}/view")) }
    }

    /// Un archivo suelto: su nombre es el que da el servidor al descargarlo.
    pub(super) fn drive_file(&self, id: &str, ct: &Cancel) -> Result<OnlineEntry, NetError> {
        let until = Instant::now() + Duration::from_secs(30);
        let req = Request { method: "HEAD", url: self.drive_download(id), headers: Vec::new(), body: None };
        let name = match self.net.send_online(req, ct, Some(until)) {
            Err(NetError::Cancelled) => return Err(NetError::Cancelled),
            other => other.ok().and_then(|r| r.file_name()),
        };
        Ok(self.drive_entry(id, clean(name.as_deref().unwrap_or(id))))
    }

    pub(super) fn list_drive(&self, id: &str, key: Option<&str>, index: &mut OnlineIndex, progress: Progress, ct: &Cancel) -> Result<(), NetError> {
        self.drive_folder(id, key, "", 0, index, progress, ct)
    }

    #[allow(clippy::too_many_arguments)]
    fn drive_folder(&self, id: &str, key: Option<&str>, rel: &str, depth: u32, index: &mut OnlineIndex, progress: Progress, ct: &Cancel) -> Result<(), NetError> {
        if depth > 12 {
            return Ok(());
        }
        progress(songs_in(&index.files), rel);
        let mut url = format!("{}/embeddedfolderview?id={id}", self.net.cfg.sites.drive);
        if let Some(k) = key {
            url.push_str(&format!("&resourcekey={k}"));
        }
        let until = Some(Instant::now() + Duration::from_secs(30));
        let resp = self.net.send_online(Request::get(url), ct, until)?;
        if matches!(resp.status, 401 | 403 | 404) {
            return Err(NetError::Message(PRIVATE.into(), Some(resp.status)));
        }
        let html = resp.check()?.text(until)?;
        if !html.contains("flip-entr") {
            return if depth == 0 { Err(NetError::msg(PRIVATE)) } else { Ok(()) };
        }
        if depth == 0 {
            index.folders.insert(String::new(), format!("https://drive.google.com/drive/folders/{id}"));
        }
        for (href, title) in entries(&html) {
            let (href, title) = (html_decode(href), html_decode(title));
            let title = title.trim();
            if title.is_empty() {
                continue;
            }
            if href.contains("/folders/") || href.contains("folderview") {
                let Some(sub) = folder_id(&href) else { continue };
                let sub_rel = join(rel, title);
                index.folders.insert(sub_rel.clone(), format!("https://drive.google.com/drive/folders/{sub}"));
                self.drive_folder(sub, resource_key(&href), &sub_rel, depth + 1, index, progress, ct)?;
            } else if let Some(file) = file_id(&href).filter(|_| one_of(title, &WANTED)) {
                index.files.push(self.drive_entry(file, join(rel, title)));
            }
        }
        progress(songs_in(&index.files), rel);
        Ok(())
    }
}
