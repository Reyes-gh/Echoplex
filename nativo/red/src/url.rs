//! Direcciones web, escritas igual que las escribe `System.Uri` (de su texto dependen los índices y las cachés guardadas).

use crate::text::{eq_ic, hex_at, push_percent};
use std::fmt;
use windows::Win32::Globalization::IdnToAscii;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub https: bool,
    user: String,
    /// En minúsculas; una IPv6, con sus corchetes.
    pub host: String,
    pub port: u16,
    pub path: String,
    /// Con su «?», o vacía.
    pub query: String,
    fragment: String,
}

fn default_port(https: bool) -> u16 {
    if https { 443 } else { 80 }
}

/// Lo que en una dirección va tal cual; lo demás, con «%». Un «%» suelto también se escapa.
fn encode(s: &str, extra_ok: &[u8]) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'%' {
            match hex_at(b, i) {
                // lo que no hacía falta escapar se deja sin escapar
                Some(x) if x.is_ascii_alphanumeric() || b"-._~".contains(&x) => {
                    out.push(x as char);
                    i += 3;
                    continue;
                }
                Some(x) => {
                    // una letra de fuera de ASCII ya escapada: con las cifras en mayúsculas, como la escribe .NET (de la
                    // dirección salen nombres de caché)
                    let n = if x >= 0xC2 { iri_char(b, i) } else { 0 };
                    if n > 0 {
                        out.push_str(&s[i..i + n].to_ascii_uppercase());
                    } else {
                        out.push_str(&s[i..i + 3]);
                    }
                    i += n.max(3);
                    continue;
                }
                None => push_percent(&mut out, c),
            }
        } else if c.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/[]".contains(&c) || extra_ok.contains(&c) {
            out.push(c as char);
        } else {
            push_percent(&mut out, c);
        }
        i += 1;
    }
    out
}

/// Lo que ocupa (con sus «%») la letra que empieza ahí, si es de las que se admiten en una dirección; si no, 0.
fn iri_char(b: &[u8], at: usize) -> usize {
    let mut raw = [0; 4];
    for n in 1..=4 {
        let Some(x) = (b.get(at + (n - 1) * 3) == Some(&b'%')).then(|| hex_at(b, at + (n - 1) * 3)).flatten() else { return 0 };
        raw[n - 1] = x;
        if let Ok(s) = std::str::from_utf8(&raw[..n]) {
            let c = s.chars().next().map_or(0, u32::from);
            let ok = matches!(c, 0xA0..=0xD7FF | 0xF900..=0xFDCF | 0xFDF0..=0xFFEF) || (c >= 0x10000 && c & 0xFFFF < 0xFFFE);
            return if ok { n * 3 } else { 0 };
        }
    }
    0
}

/// Los blancos que .NET quita de los extremos de una dirección.
fn trim(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\r', '\n'])
}

/// Sin «.» ni «..».
fn resolve_dots(path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut segs = path.split('/').skip(1).peekable();
    while let Some(s) = segs.next() {
        let last = segs.peek().is_none();
        match s {
            "." | ".." => {
                if s == ".." {
                    out.pop();
                }
                if last {
                    out.push("");
                }
            }
            _ => out.push(s),
        }
    }
    format!("/{}", out.join("/"))
}

fn split_tail(s: &str) -> (&str, &str, &str) {
    let (s, frag) = s.find('#').map_or((s, ""), |i| (&s[..i], &s[i..]));
    let (path, query) = s.find('?').map_or((s, ""), |i| (&s[..i], &s[i..]));
    (path, query, frag)
}

impl Url {
    /// Una dirección completa, http o https.
    pub fn parse(s: &str) -> Option<Url> {
        let s = trim(s);
        let (scheme, rest) = s.split_once(':')?;
        let https = if scheme.eq_ignore_ascii_case("https") {
            true
        } else if scheme.eq_ignore_ascii_case("http") {
            false
        } else {
            return None;
        };
        let rest = rest.strip_prefix("//").or_else(|| rest.strip_prefix("\\\\"))?;
        Self::with_authority(https, rest)
    }

    fn with_authority(https: bool, rest: &str) -> Option<Url> {
        let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
        let (auth, tail) = rest.split_at(end);
        let (user, host) = auth.rsplit_once('@').map_or(("", auth), |(u, h)| (u, h));
        let (host, port) = match host.rfind(':') {
            Some(i) if !host[i..].contains(']') => {
                (&host[..i], if host[i + 1..].is_empty() { default_port(https) } else { host[i + 1..].parse().ok()? })
            }
            _ => (host, default_port(https)),
        };
        if host.is_empty() || host.contains(|c: char| c.is_whitespace() || c.is_control() || "<>\"|^`{}%\\".contains(c)) {
            return None;
        }
        let mut u = Url {
            https,
            user: user.to_owned(),
            host: crate::text::lower(host),
            port,
            path: String::new(),
            query: String::new(),
            fragment: String::new(),
        };
        let (path, query, frag) = split_tail(tail);
        u.set_path(path);
        u.query = encode(query, b"?");
        u.fragment = encode(frag, b"#?");
        Some(u)
    }

    fn set_path(&mut self, path: &str) {
        let p = encode(&path.replace('\\', "/"), b"");
        self.path = if p.is_empty() { "/".into() } else { resolve_dots(&p) };
    }

    /// Un enlace de esta página. `None` si no es una dirección web.
    pub fn join(&self, href: &str) -> Option<Url> {
        let href = trim(href);
        let (mut path, query, frag) = split_tail(href);
        let mut bare = path.is_empty();
        if let Some(colon) = path.find(':') {
            let scheme = &path[..colon];
            if scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && scheme.bytes().all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(&c))
            {
                // «http:algo» en una página http: como si no llevara el «http:»
                let same = scheme.eq_ignore_ascii_case(if self.https { "https" } else { "http" });
                if !same || path[colon + 1..].starts_with(['/', '\\']) && path[colon + 2..].starts_with(['/', '\\']) {
                    return Url::parse(href);
                }
                path = &path[colon + 1..];
                bare = false;
            }
        }
        if href.starts_with("//") || href.starts_with("\\\\") {
            return Self::with_authority(self.https, &href[2..]);
        }
        let mut u = self.clone();
        u.fragment = encode(frag, b"#?");
        if bare {
            if !query.is_empty() {
                u.query = encode(query, b"?");
            }
            return Some(u);
        }
        u.query = encode(query, b"?");
        if path.starts_with(['/', '\\']) {
            u.set_path(path);
        } else {
            let dir = &self.path[..self.path.rfind('/').map_or(0, |i| i + 1)];
            u.set_path(&format!("{dir}{path}"));
        }
        Some(u)
    }

    /// `true` si el servidor es ese (con «:puerto» o sin él).
    pub(crate) fn is_host(&self, host: &str) -> bool {
        match host.rsplit_once(':') {
            Some((h, p)) => eq_ic(&self.host, h) && p.parse() == Ok(self.port),
            None => eq_ic(&self.host, host),
        }
    }

    pub(crate) fn target(&self) -> String {
        format!("{}{}", self.path, self.query)
    }

    /// El servidor como lo quiere la red (los nombres con tildes o en otros alfabetos, en «punycode»).
    pub(crate) fn ascii_host(&self) -> String {
        if self.host.is_ascii() {
            return self.host.clone();
        }
        let src: Vec<u16> = self.host.encode_utf16().collect();
        let mut dst = [0u16; 256];
        let n = unsafe { IdnToAscii(0, &src, Some(&mut dst)) };
        if n > 0 { String::from_utf16_lossy(&dst[..n as usize]) } else { self.host.clone() }
    }
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.https { "https://" } else { "http://" })?;
        if !self.user.is_empty() {
            write!(f, "{}@", self.user)?;
        }
        f.write_str(&self.host)?;
        if self.port != default_port(self.https) {
            write!(f, ":{}", self.port)?;
        }
        write!(f, "{}{}{}", self.path, self.query, self.fragment)
    }
}
