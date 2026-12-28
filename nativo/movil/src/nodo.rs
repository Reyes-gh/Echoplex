//! Un elemento de una respuesta Subsonic, que se escribe igual en XML (atributos e hijos) o en JSON (propiedades; los hijos
//! de una lista, siempre como array). El XML y el JSON salen byte a byte como los de .NET.

use std::fmt::Write;

pub enum Valor {
    T(String),
    B(bool),
    N(i64),
    D(f64),
}

impl From<&str> for Valor {
    fn from(v: &str) -> Self {
        Valor::T(v.into())
    }
}
impl From<String> for Valor {
    fn from(v: String) -> Self {
        Valor::T(v)
    }
}
impl From<bool> for Valor {
    fn from(v: bool) -> Self {
        Valor::B(v)
    }
}
impl From<i64> for Valor {
    fn from(v: i64) -> Self {
        Valor::N(v)
    }
}
impl From<i32> for Valor {
    fn from(v: i32) -> Self {
        Valor::N(v.into())
    }
}
impl From<u32> for Valor {
    fn from(v: u32) -> Self {
        Valor::N(v.into())
    }
}
impl From<usize> for Valor {
    fn from(v: usize) -> Self {
        Valor::N(v as i64)
    }
}

pub struct Nodo {
    nombre: &'static str,
    atributos: Vec<(&'static str, Valor)>,
    hijos: Vec<(Nodo, bool)>,
    vacias: Vec<&'static str>,
    pub texto: Option<String>,
}

/// Con dos decimales, como `Math.Round(d, 2)`.
fn redondo(d: f64) -> f64 {
    (d * 100.0).round_ties_even() / 100.0
}

impl Nodo {
    pub fn new(nombre: &'static str) -> Self {
        Nodo { nombre, atributos: Vec::new(), hijos: Vec::new(), vacias: Vec::new(), texto: None }
    }

    /// Un atributo; las cadenas vacías no se escriben.
    pub fn pon(&mut self, clave: &'static str, valor: impl Into<Valor>) -> &mut Self {
        let valor = valor.into();
        if matches!(&valor, Valor::T(t) if t.is_empty()) {
            return self;
        }
        match self.atributos.iter_mut().find(|a| a.0 == clave) {
            Some(a) => a.1 = valor,
            None => self.atributos.push((clave, valor)),
        }
        self
    }

    pub fn pon_si(&mut self, clave: &'static str, valor: Option<impl Into<Valor>>) -> &mut Self {
        if let Some(v) = valor {
            self.pon(clave, v);
        }
        self
    }

    fn meter(&mut self, nodo: Nodo, lista: bool) -> &mut Nodo {
        self.hijos.push((nodo, lista));
        let i = self.hijos.len() - 1;
        &mut self.hijos[i].0
    }

    /// Un hijo único (un objeto en JSON).
    pub fn hijo(&mut self, nombre: &'static str) -> &mut Nodo {
        self.meter(Nodo::new(nombre), false)
    }

    pub fn unico(&mut self, nodo: Nodo) -> &mut Nodo {
        self.meter(nodo, false)
    }

    /// Un elemento de una lista.
    pub fn item(&mut self, nombre: &'static str) -> &mut Nodo {
        self.meter(Nodo::new(nombre), true)
    }

    pub fn add(&mut self, nodo: Nodo) -> &mut Nodo {
        self.meter(nodo, true)
    }

    /// Que la lista salga en JSON aunque esté vacía.
    pub fn lista(&mut self, nombre: &'static str) -> &mut Self {
        self.vacias.push(nombre);
        self
    }

    fn xml(&self, s: &mut String, ns: Option<&str>) -> Result<(), u32> {
        s.push('<');
        s.push_str(self.nombre);
        for (k, v) in &self.atributos {
            let _ = write!(s, " {k}=\"");
            match v {
                Valor::T(t) => escapar_xml(s, t, true)?,
                Valor::B(b) => s.push_str(if *b { "true" } else { "false" }),
                Valor::N(n) => _ = write!(s, "{n}"),
                Valor::D(d) => _ = write!(s, "{}", redondo(*d)),
            }
            s.push('"');
        }
        if let Some(ns) = ns {
            let _ = write!(s, " xmlns=\"{ns}\"");
        }
        if self.hijos.is_empty() && self.texto.is_none() {
            s.push_str(" />");
            return Ok(());
        }
        s.push('>');
        for (h, _) in &self.hijos {
            h.xml(s, None)?;
        }
        if let Some(t) = &self.texto {
            escapar_xml(s, t, false)?;
        }
        let _ = write!(s, "</{}>", self.nombre);
        Ok(())
    }

    fn json(&self, s: &mut String) {
        s.push('{');
        let mut primero = true;
        let mut clave = |s: &mut String, k: &str| {
            if !std::mem::replace(&mut primero, false) {
                s.push(',');
            }
            escapar_json(s, k);
            s.push(':');
        };
        for (k, v) in &self.atributos {
            clave(s, k);
            match v {
                Valor::T(t) => escapar_json(s, t),
                Valor::B(b) => s.push_str(if *b { "true" } else { "false" }),
                Valor::N(n) => _ = write!(s, "{n}"),
                Valor::D(d) => _ = write!(s, "{}", redondo(*d)),
            }
        }
        if let Some(t) = &self.texto {
            clave(s, "value");
            escapar_json(s, t);
        }
        let mut hechos: Vec<&str> = Vec::new();
        for (hijo, lista) in &self.hijos {
            if hechos.contains(&hijo.nombre) {
                continue;
            }
            hechos.push(hijo.nombre);
            clave(s, hijo.nombre);
            if !lista {
                hijo.json(s);
                continue;
            }
            s.push('[');
            for (i, (h, _)) in self.hijos.iter().filter(|(h, l)| *l && h.nombre == hijo.nombre).enumerate() {
                if i > 0 {
                    s.push(',');
                }
                h.json(s);
            }
            s.push(']');
        }
        for n in &self.vacias {
            if !hechos.contains(n) {
                hechos.push(n);
                clave(s, n);
                s.push_str("[]");
            }
        }
        s.push('}');
    }
}

/// `Err` con el carácter que XML no admite.
fn escapar_xml(s: &mut String, t: &str, atributo: bool) -> Result<(), u32> {
    let mut antes = ' ';
    for c in t.chars() {
        match c {
            '&' => s.push_str("&amp;"),
            '<' => s.push_str("&lt;"),
            '>' => s.push_str("&gt;"),
            '"' if atributo => s.push_str("&quot;"),
            '\t' if atributo => s.push_str("&#x9;"),
            '\n' if atributo => s.push_str("&#xA;"),
            '\r' => s.push_str("&#xD;"),
            // en el texto, .NET cambia los saltos por los de Windows
            '\n' if antes != '\r' => s.push_str("\r\n"),
            '\n' | '\t' => s.push(c),
            c if c < ' ' || c == '\u{FFFE}' || c == '\u{FFFF}' => return Err(c as u32),
            c => s.push(c),
        }
        antes = c;
    }
    Ok(())
}

/// El escapado de `System.Text.Json` de serie.
pub fn escapar_json(s: &mut String, t: &str) {
    s.push('"');
    for c in t.chars() {
        match c {
            '\\' => s.push_str("\\\\"),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            '\u{8}' => s.push_str("\\b"),
            '\u{c}' => s.push_str("\\f"),
            ' '..='~' if !matches!(c, '"' | '&' | '\'' | '+' | '<' | '>' | '`') => s.push(c),
            c => {
                for u in c.encode_utf16(&mut [0; 2]) {
                    let _ = write!(s, "\\u{u:04X}");
                }
            }
        }
    }
    s.push('"');
}

const API: &str = "1.16.1";

fn raiz(estado: &str, version: &str) -> Nodo {
    let mut n = Nodo::new("subsonic-response");
    n.pon("status", estado).pon("version", API).pon("type", "echoplex").pon("serverVersion", version).pon("openSubsonic", true);
    n
}

/// Una respuesta buena o un error, con la versión de Echoplex.
#[derive(Clone, Copy)]
pub struct Sobre<'a>(pub &'a str);

impl Sobre<'_> {
    pub fn ok(self) -> Nodo {
        raiz("ok", self.0)
    }

    pub fn error(self, codigo: i32, mensaje: &str) -> Nodo {
        let mut n = raiz("failed", self.0);
        n.hijo("error").pon("code", codigo).pon("message", mensaje);
        n
    }
}

/// JSON si se pide (f=json o jsonp) y si no XML. Da el cuerpo y su tipo.
pub fn escribir(n: &Nodo, formato: Option<&str>, callback: Option<&str>, version: &str) -> (Vec<u8>, &'static str) {
    let mut s = String::with_capacity(1024);
    if let Some(f @ ("json" | "jsonp")) = formato {
        let nombre = callback.filter(|c| f == "jsonp" && !c.is_empty());
        if let Some(c) = nombre {
            let _ = write!(s, "{c}(");
        }
        let _ = write!(s, "{{\"{}\":", n.nombre);
        n.json(&mut s);
        s.push('}');
        if nombre.is_some() {
            s.push_str(");");
            return (s.into_bytes(), "text/javascript; charset=utf-8");
        }
        return (s.into_bytes(), "application/json; charset=utf-8");
    }
    s.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>");
    if let Err(c) = n.xml(&mut s, Some("http://subsonic.org/restapi")) {
        // una etiqueta con un carácter de control: el mismo error que daría C#
        let error = Sobre(version).error(0, &format!("'{}', hexadecimal value 0x{c:02X}, is an invalid character.", char::from_u32(c).unwrap_or(' ')));
        return escribir(&error, formato, callback, version);
    }
    (s.into_bytes(), "text/xml; charset=utf-8")
}
