//! El archivo XAML → nodos. Los nombres repetidos (`Margin`, `TextBlock`…) se guardan una sola vez.
use std::{fmt, rc::Rc};

/// Un nombre guardado una sola vez: compararlo es comparar un número.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Nombre(pub u16);

#[derive(Default)]
pub struct Nombres { por_texto: crate::rapido::Tabla<Rc<str>, Nombre>, textos: Vec<Rc<str>> }

impl Nombres {
    pub fn de(&mut self, s: &str) -> Nombre {
        if let Some(&n) = self.por_texto.get(s) { return n; }
        let (t, n): (Rc<str>, _) = (s.into(), Nombre(self.textos.len() as u16));
        self.textos.push(t.clone());
        self.por_texto.insert(t, n);
        n
    }
    pub fn busca(&self, s: &str) -> Option<Nombre> { self.por_texto.get(s).copied() }
    pub fn texto(&self, n: Nombre) -> &str { &self.textos[n.0 as usize] }
    pub fn len(&self) -> usize { self.textos.len() }
    pub fn is_empty(&self) -> bool { self.textos.is_empty() }
}

/// Valor de un atributo, sin interpretar todavía: lo que significa depende de la propiedad.
#[derive(Clone, Debug, PartialEq)]
pub enum Atr {
    Texto(Rc<str>),
    Ext(Rc<Extension>),
    /// Propiedad escrita como elemento: `<Border.Background>…</Border.Background>`
    Nodos(Rc<[Rc<Nodo>]>),
}

/// `{Binding Ruta, Mode=OneWay, Converter={StaticResource X}}` ya partido.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Extension { pub nombre: Rc<str>, pub sueltos: Vec<Atr>, pub claves: Vec<(Rc<str>, Atr)> }

impl Extension {
    pub fn clave(&self, k: &str) -> Option<&Atr> { self.claves.iter().find(|(n, _)| &**n == k).map(|(_, v)| v) }
    /// El argumento principal, vaya suelto (`{Binding Ruta}`) o con nombre (`{Binding Path=Ruta}`).
    pub fn principal(&self, k: &str) -> Option<&Atr> { self.sueltos.first().or_else(|| self.clave(k)) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Nodo { pub tipo: Nombre, pub atrs: Vec<(Nombre, Atr)>, pub hijos: Vec<Rc<Nodo>>, pub texto: Option<Rc<str>>, pub linea: u32 }

impl fmt::Debug for Nombre { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { write!(f, "#{}", self.0) } }

impl Nodo {
    pub fn atr(&self, n: Nombre) -> Option<&Atr> { self.atrs.iter().find(|(k, _)| *k == n).map(|(_, v)| v) }
}

#[derive(Debug)]
pub struct Fallo { pub linea: u32, pub que: String }
impl fmt::Display for Fallo { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { write!(f, "línea {}: {}", self.linea, self.que) } }

pub fn leer(texto: &str, nombres: &mut Nombres) -> Result<Nodo, Fallo> {
    let doc = roxmltree::Document::parse(texto.trim_start_matches('\u{feff}')).map_err(|e| Fallo { linea: e.pos().row, que: e.to_string() })?;
    let mut l = Lector { doc: &doc, n: nombres, linea: 1, pos: 0 };
    l.nodo(doc.root_element())
}

struct Lector<'a, 'd> { doc: &'a roxmltree::Document<'d>, n: &'a mut Nombres, linea: u32, pos: usize }

impl Lector<'_, '_> {
    // se avanza con el archivo: pedir la línea de cada nodo desde el principio costaría el cuadrado
    fn linea_de(&mut self, pos: usize) -> u32 {
        if pos >= self.pos {
            self.linea += self.doc.input_text().as_bytes()[self.pos..pos].iter().filter(|&&b| b == b'\n').count() as u32;
            self.pos = pos;
        }
        self.linea
    }

    fn nodo(&mut self, x: roxmltree::Node) -> Result<Nodo, Fallo> {
        let linea = self.linea_de(x.range().start);
        let local = x.tag_name().name();
        let mut nodo = Nodo { tipo: self.n.de(local), atrs: Vec::with_capacity(x.attributes().len()), hijos: vec![], texto: None, linea };
        for a in x.attributes() {
            // `x:Key`, `x:Name` y `x:Class` son de XAML; el resto de prefijos no hace falta distinguirlos
            let clave = match a.namespace() { Some(ns) if ns.ends_with("/xaml") => self.n.de(&format!("x:{}", a.name())), _ => self.n.de(a.name()) };
            // para que `ToggleButton.IsChecked` se encuentre también como `IsChecked`
            if a.name() == "Property" { if let Some((_, u)) = a.value().rsplit_once('.') { self.n.de(u); } else { self.n.de(a.value()); } }
            nodo.atrs.push((clave, atributo(a.value()).map_err(|que| Fallo { linea, que })?));
        }
        let mut texto = String::new(); let (mut blanco, mut junto) = (false, true);
        for h in x.children() {
            if h.is_element() {
                let nom = h.tag_name().name();
                match nom.split_once('.') {
                    Some((dueno, prop)) => {
                        let v = self.hijos(h)?;
                        // propia (`Border.Background` en un Border), sin el dueño; adjunta (`Grid.Row`), con él
                        let k = if dueno == local || dueno == "FrameworkElement" { self.n.de(prop) } else { self.n.de(nom) };
                        nodo.atrs.push((k, v));
                    }
                    None => { let hijo = self.nodo(h)?; if blanco && nom == "Run" { let (t, k) = (self.n.de("Run"), self.n.de("Text")); nodo.hijos.push(Rc::new(Nodo { tipo: t, atrs: vec![(k, Atr::Texto(" ".into()))], hijos: vec![], texto: None, linea })); } blanco = false; if nom != "Run" { junto = false; } nodo.hijos.push(hijo.into()); }
                }
            } else if h.is_text() { let t = h.text().unwrap_or(""); if junto && !nodo.hijos.is_empty() && !t.is_empty() && t.trim().is_empty() { blanco = true; } texto.push_str(t); }
        }
        let limpio = texto.split_whitespace().collect::<Vec<_>>().join(" ");
        if !limpio.is_empty() { nodo.texto = Some(limpio.into()); }
        Ok(nodo)
    }

    fn hijos(&mut self, x: roxmltree::Node) -> Result<Atr, Fallo> {
        let mut v = vec![];
        for h in x.children().filter(|h| h.is_element()) { v.push(Rc::new(self.nodo(h)?)); }
        if v.is_empty() { return Ok(Atr::Texto(x.text().unwrap_or("").trim().into())); }
        Ok(Atr::Nodos(v.into()))
    }
}

/// Un atributo: texto, o una extensión si empieza por `{` (`{}` al principio es texto con llaves).
pub fn atributo(s: &str) -> Result<Atr, String> {
    if let Some(r) = s.strip_prefix("{}") { return Ok(Atr::Texto(r.into())); }
    if !s.starts_with('{') { return Ok(Atr::Texto(s.into())); }
    let (e, resto) = extension(s)?;
    if resto.trim().is_empty() { Ok(Atr::Ext(e.into())) } else { Err(format!("sobra «{resto}» tras la extensión")) }
}

fn extension(s: &str) -> Result<(Extension, &str), String> {
    let mal = || format!("extensión sin cerrar: {s}");
    let mut r = s[1..].trim_start();
    let fin = r.find(|c: char| c.is_whitespace() || c == '}').ok_or_else(mal)?;
    let mut e = Extension { nombre: r[..fin].into(), ..Default::default() };
    r = r[fin..].trim_start();
    loop {
        if let Some(q) = r.strip_prefix('}') { return Ok((e, q)); }
        if r.is_empty() { return Err(mal()); }
        // ¿`clave=`? Solo si el igual llega antes que una coma o una llave
        let (clave, mut v) = match r.find(['=', ',', '{', '}']) { Some(i) if r.as_bytes()[i] == b'=' => (Some(r[..i].trim()), r[i + 1..].trim_start()), _ => (None, r) };
        let valor;
        if v.starts_with('{') && !v.starts_with("{}") { let (x, q) = extension(v)?; valor = Atr::Ext(x.into()); v = q; }
        else if let Some(q) = v.strip_prefix('\'') { let i = q.find('\'').ok_or_else(mal)?; valor = Atr::Texto(q[..i].into()); v = &q[i + 1..]; }
        else {
            // un formato puede llevar llaves dentro ({}{0:0.0} BPM): se cuentan
            let (mut hondo, mut i) = (0i32, v.len());
            for (k, c) in v.char_indices() { match c { '{' => hondo += 1, '}' if hondo == 0 => { i = k; break } '}' => hondo -= 1, ',' if hondo == 0 => { i = k; break } _ => {} } }
            let t = v[..i].trim(); valor = Atr::Texto(t.strip_prefix("{}").unwrap_or(t).into()); v = &v[i..];
        }
        match clave { Some(k) => e.claves.push((k.into(), valor)), None => e.sueltos.push(valor) }
        r = v.trim_start();
        r = r.strip_prefix(',').unwrap_or(r).trim_start();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn t(s: &str) -> Atr { Atr::Texto(s.into()) }
    #[test]
    fn extensiones() {
        let Atr::Ext(e) = atributo("{Binding A.B, Mode=OneWay, Converter={StaticResource BoolVis}, ConverterParameter='a, b', StringFormat={}{0:0.0} BPM}").unwrap() else { panic!() };
        assert_eq!((&*e.nombre, e.principal("Path")), ("Binding", Some(&t("A.B"))));
        assert_eq!(e.clave("ConverterParameter"), Some(&t("a, b")));
        assert_eq!(e.clave("StringFormat"), Some(&t("{0:0.0} BPM")));
        let Some(Atr::Ext(c)) = e.clave("Converter") else { panic!() };
        assert_eq!(c.principal("ResourceKey"), Some(&t("BoolVis")));
        assert_eq!(atributo("{}{hola}").unwrap(), t("{hola}"));
        assert!(atributo("{Binding A").is_err());
        let Atr::Ext(e) = atributo("{Binding}").unwrap() else { panic!() }; assert!(e.sueltos.is_empty());
    }
    #[test]
    fn propiedades_como_elementos() {
        let mut n = Nombres::default();
        let r = leer("<Border xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml' x:Name='A'>\n<Border.Background><SolidColorBrush Color='Red'/></Border.Background>\n<Grid.Row>2</Grid.Row><TextBlock>hola  tú</TextBlock></Border>", &mut n).unwrap();
        assert_eq!(r.hijos.len(), 1);
        assert_eq!((r.hijos[0].texto.as_deref(), r.hijos[0].linea), (Some("hola tú"), 3));
        assert!(matches!(r.atr(n.busca("Background").unwrap()), Some(Atr::Nodos(v)) if v.len() == 1));
        assert_eq!(r.atr(n.busca("Grid.Row").unwrap()), Some(&t("2")));
        assert_eq!(r.atr(n.busca("x:Name").unwrap()), Some(&t("A")));
    }
}
