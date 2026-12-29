//! Medir y colocar, como WPF: cada elemento dice cuánto quiere y su padre le da un sitio. Todo redondeado a píxel de pantalla.
use crate::{arbol::{Arbol, Id, V}, valor::{cuatro, largo, numero, Cuatro, Largo}};
use std::{collections::HashMap, rc::Rc};

pub const SIN_LIMITE: f32 = f32::INFINITY;
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Tam { pub w: f32, pub h: f32 }
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }

#[derive(Clone, Debug, PartialEq)]
pub struct Letra { pub fuente: std::rc::Rc<str>, pub tam: f32, pub peso: std::rc::Rc<str>, pub cursiva: bool, pub linea: Option<(f32, bool)> }
/// Quien sabe cuánto ocupa un texto o una imagen (DirectWrite en la app; de mentira en las pruebas).
pub trait Medidas {
    /// `ancho`: hasta dónde puede llegar si se parte en líneas; sin límite, una sola.
    fn texto(&self, t: &str, l: &Letra, ancho: f32) -> Tam;
    /// Lo que ocupa un dibujo (`Path`) con su línea.
    fn dibujo(&self, _t: &str, _hay: Tam, _modo: &str, _linea: f32) -> Tam { Tam::default() }
    /// Lo que ocupa un texto de una línea acabado en «…» para que quepa.
    fn cortado(&self, t: &str, l: &Letra, ancho: f32) -> Tam { let t = self.texto(t, l, SIN_LIMITE); Tam { w: t.w.min(ancho), h: t.h } }
    fn imagen(&self, _v: &V) -> Tam { Tam::default() }
    fn trozos(&self, t: &str, l: &Letra, _tr: &[(u32, u32, Letra, Id)], ancho: f32) -> Tam { self.texto(t, l, ancho) }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Caja {
    /// Lo que quiere, con su margen.
    pub quiere: Tam,
    /// Lo que quería antes de recortarlo a lo que había, sin margen.
    pub quiso: Tam,
    /// Si no cabe, hasta dónde se ve.
    pub corta: Option<Rect>,
    /// Dónde está, sin margen, respecto a la ventana.
    pub sitio: Rect,
    /// Lo que mide lo de dentro de un desplazable.
    pub dentro: Tam,
    /// Lo que se ve de él.
    pub hueco: Tam,
    /// Dónde se pintó en la ventana, con giros y sombra.
    pub(crate) visto: Rect,
    con: Option<Tam>,
    en: Option<Rect>,
}
impl Tam { fn max(self, o: Tam) -> Tam { Tam { w: self.w.max(o.w), h: self.h.max(o.h) } } }

impl Arbol {
    fn con(&self, p: &str, id: Id) -> V { self.nombres.busca(p).map_or(V::Nada, |n| self.valor(id, n)) }
    pub fn letra(&self, id: Id) -> Letra { let n = self.n; Letra { fuente: match self.valor(id, n.font_family) { V::Txt(t) => t, _ => "Segoe UI Variable Text, Segoe UI".into() }, tam: self.valor(id, n.font_size).num().unwrap_or(12.0) as f32, peso: match self.valor(id, n.font_weight) { V::Txt(t) => t, _ => "Normal".into() }, cursiva: &*self.con("FontStyle", id).texto() == "Italic", linea: self.con("LineHeight", id).num().map(|n| (n as f32, &*self.con("LineStackingStrategy", id).texto() == "BlockLineHeight")) } }
    /// Los trozos (`Run`) de un texto que no llevan la misma letra que él: dónde empiezan, cuánto ocupan (en UTF-16), su letra y quiénes son.
    pub fn trozos(&self, id: Id) -> Vec<(u32, u32, Letra, Id)> {
        let e = self.e(id); if !e.hijos.iter().any(|h| self.es(*h, "Run")) { return vec![]; } let mut t = 0; let mut v = vec![];
        for h in e.hijos.iter().filter(|h| self.es(**h, "Run")) { let n = self.del_trozo(*h).encode_utf16().count() as u32; v.push((t, n, self.letra(*h), *h)); t += n; } v
    }
    // uno vacío no ocupa, pero la línea sigue teniendo el alto de su letra
    fn del_trozo(&self, h: Id) -> Rc<str> { let t = self.valor(h, self.n.text).texto(); if t.is_empty() { "\u{200B}".into() } else { t } }
    /// El texto de un `TextBlock`, también si va en trozos (`Run`).
    pub fn texto(&self, id: Id) -> String {
        if self.es(id, "TextBoxView") { let c = self.e(id).dueno.unwrap_or(id); let t = self.valor(c, self.n.text).texto(); return if self.es(c, "PasswordBox") { "●".repeat(t.chars().count()) } else { t.to_string() }; }
        let e = self.e(id); let runs: Vec<_> = e.hijos.iter().filter(|h| self.es(**h, "Run")).collect();
        if !runs.is_empty() { return runs.iter().map(|h| self.del_trozo(**h).to_string()).collect::<Vec<_>>().concat(); }
        match self.valor(id, self.n.text) { V::Nada => e.nodo.texto.as_deref().unwrap_or("").to_owned(), v => v.texto().to_string() }
    }
}

/// Lo que puede quitarle a un texto el redondeo a píxeles enteros, en puntos.
pub(crate) fn medio_pixel(escala: f32) -> f32 { 0.5 / escala.max(0.1) + 0.01 }
pub struct Colocador<'a> { pub a: &'a mut Arbol, pub m: &'a dyn Medidas, pub escala: f32, pub cajas: crate::rapido::Cajas, pub bajado: HashMap<Id, (f32, f64)>,
    /// Lo que hay que volver a pintar.
    pub zona: Option<Rect>, recorte: Rect, /** lo que se ve, sin contar giros */ pub(crate) marco: Rect, pub(crate) padre: (f32, f32), /** giros y efectos de los de fuera */ fuera: Vec<Fuera> }
enum Fuera { Giro(windows_numerics::Matrix3x2), Efecto(crate::efectos::Efecto) }
impl Rect {
    pub fn une(self, o: Rect) -> Rect { let (x, y) = (self.x.min(o.x), self.y.min(o.y)); Rect { x, y, w: (self.x + self.w).max(o.x + o.w) - x, h: (self.y + self.h).max(o.y + o.h) - y } }
    pub fn corta(self, o: Rect) -> Rect { let (x, y) = (self.x.max(o.x), self.y.max(o.y)); Rect { x, y, w: ((self.x + self.w).min(o.x + o.w) - x).max(0.0), h: ((self.y + self.h).min(o.y + o.h) - y).max(0.0) } }
    pub fn vacio(&self) -> bool { self.w <= 0.0 || self.h <= 0.0 }
    pub fn tiene(&self, x: f32, y: f32) -> bool { x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h }
}

impl<'a> Colocador<'a> {
    pub fn nuevo(a: &'a mut Arbol, m: &'a dyn Medidas, escala: f32) -> Self { Colocador { a, m, escala, cajas: Default::default(), bajado: HashMap::new(), zona: None, recorte: Rect::default(), marco: Rect::default(), padre: (0.0, 0.0), fuera: vec![] } }
    /// Lo de dentro de una ventanita: con el tamaño que pida, sin pasar de `max`.
    pub fn suelto(&mut self, raiz: Id, max: Tam) -> Tam { self.recorte = Rect { x: 0.0, y: 0.0, w: max.w, h: max.h }; self.marco = self.recorte; let q = self.mide(raiz, max); self.coloca(raiz, Rect { x: 0.0, y: 0.0, w: q.w, h: q.h }); q }
    pub fn todo(&mut self, raiz: Id, w: f32, h: f32) { self.recorte = Rect { x: 0.0, y: 0.0, w, h }; self.marco = self.recorte; for i in std::mem::take(&mut self.a.quitados) { if let Some(c) = self.cajas.get_mut(&i) { let v = std::mem::take(&mut c.visto); if !self.a.vale(i) { self.cajas.remove(&i); } self.ensucia(v); } } self.mide(raiz, Tam { w, h }); self.coloca(raiz, Rect { x: 0.0, y: 0.0, w, h }); }

    fn red(&self, v: f32) -> f32 { if v.is_finite() { (v * self.escala).round_ties_even() / self.escala } else { v } }
    fn v(&self, id: Id, p: &str) -> V { self.a.nombres.busca(p).map_or(V::Nada, |n| self.a.valor(id, n)) }
    fn num(&self, id: Id, p: &str) -> Option<f32> { match self.v(id, p) { V::Num(n) => Some(n as f32).filter(|n| n.is_finite()), V::Txt(t) => numero(&t), _ => None } }
    fn bordes(&self, id: Id, p: &str) -> Cuatro { cuatro(&self.v(id, p).texto()).unwrap_or_default() }
    fn tipo(&self, id: Id) -> String { self.a.nombres.texto(self.a.e(id).nodo.tipo).to_owned() }
    fn horizontal(&self, id: Id) -> bool { &*self.v(id, "Orientation").texto() == "Horizontal" }
    fn oculto(&self, id: Id) -> bool { &*self.a.valor(id, self.a.n.visibility).texto() == "Collapsed" }
    fn relleno(&self, id: Id, tipo: &str) -> Cuatro {
        if tipo != "Border" && tipo != "TextBlock" { return Cuatro::default(); }
        let (p, b) = (self.bordes(id, "Padding"), if tipo == "Border" { self.bordes(id, "BorderThickness") } else { Cuatro::default() });
        Cuatro(self.red(p.0) + self.red(b.0), self.red(p.1) + self.red(b.1), self.red(p.2) + self.red(b.2), self.red(p.3) + self.red(b.3))
    }
    /// Entre qué anchos (o altos) puede estar: lo fijado manda, y el mínimo sobre el máximo.
    fn limites(&self, id: Id, que: &str) -> (f32, f32) {
        let (a, b) = if que == "Width" { ("MinWidth", "MaxWidth") } else { ("MinHeight", "MaxHeight") }; let (min, max, fijo) = (self.num(id, a).unwrap_or(0.0), self.num(id, b).unwrap_or(SIN_LIMITE), self.num(id, que));
        let hasta = fijo.unwrap_or(SIN_LIMITE).min(max).max(min); let desde = fijo.unwrap_or(0.0).min(max).max(min); (self.red(desde), self.red(hasta))
    }

    pub fn mide(&mut self, id: Id, hay: Tam) -> Tam {
        let ver = self.a.version(); if self.a.e(id).medido.get() == ver { if let Some(c) = self.cajas.get(&id) { if c.con == Some(hay) { return c.quiere; } } }
        self.a.e(id).medido.set(ver); self.a.e(id).colocado.set(0);
        if self.oculto(id) { let c = self.cajas.pon(id); c.quiere = Tam::default(); c.quiso = Tam::default(); c.con = Some(hay); return Tam::default(); }
        let m = self.bordes(id, "Margin"); let (mw, mh) = (self.red(m.0 + m.2), self.red(m.1 + m.3));
        let ((w0, w1), (h0, h1)) = (self.limites(id, "Width"), self.limites(id, "Height"));
        let k = self.encoge(id); let d = Tam { w: ((hay.w - mw).max(0.0) / k).min(w1).max(w0), h: ((hay.h - mh).max(0.0) / k).min(h1).max(h0) };
        let mut t = self.mide_dentro(id, d);
        let quiso = Tam { w: self.red(t.w).max(w0), h: self.red(t.h).max(h0) };
        // lo que no cabe se recorta: no se pide más de lo que hay
        t = Tam { w: (self.red(t.w).max(w0).min(w1) * k + mw).min(hay.w).max(0.0), h: (self.red(t.h).max(h0).min(h1) * k + mh).min(hay.h).max(0.0) };
        let c = self.cajas.pon(id); c.quiere = t; c.quiso = quiso; c.con = Some(hay); self.a.e(id).medido.set(ver); t
    }

    // `LayoutTransform`: ocupa lo que mide ya encogido (o agrandado)
    fn encoge(&self, id: Id) -> f32 { let e = self.a.e(id); let n = self.a.n.encoge; if e.nodo.atr(n).is_none() && !e.puesto.iter().any(|p| p.0 == n) { return 1.0; } match self.a.valor(id, n) { V::Num(k) if k > 0.0 => k as f32, V::Nodo(n) => { let k = self.a.matriz(id, &n).M11; if k > 0.0 { k } else { 1.0 } } _ => 1.0 } }
    fn cuanto(&self, id: Id, q: Tam, d: Tam) -> f32 { if q.w <= 0.0 || q.h <= 0.0 { return 1.0; } let k = (d.w / q.w).min(d.h / q.h); let k = if k.is_finite() { k } else { 1.0 }; match &*self.v(id, "StretchDirection").texto() { "DownOnly" => k.min(1.0), "UpOnly" => k.max(1.0), _ => k } }
    // filas y columnas iguales
    fn cuadricula(&self, id: Id, hijos: &[Id]) -> (usize, usize) { let n = |p| self.num(id, p).unwrap_or(0.0).max(0.0) as usize; let hay = hijos.iter().filter(|h| !self.oculto(**h)).count().max(1); match (n("Rows"), n("Columns")) { (0, 0) => { let k = (hay as f64).sqrt().ceil() as usize; (k, k) } (0, c) => (hay.div_ceil(c), c), (f, 0) => (f, hay.div_ceil(f)), x => x } }

    fn mide_dentro(&mut self, id: Id, d: Tam) -> Tam {
        let (tipo, hijos) = (self.tipo(id), self.a.e(id).hijos.clone()); let p = self.relleno(id, &tipo);
        let d = Tam { w: (d.w - p.0 - p.2).max(0.0), h: (d.h - p.1 - p.3).max(0.0) };
        let t = match &*tipo {
            "TextBlock" => { let parte = matches!(&*self.v(id, "TextWrapping").texto(), "Wrap" | "WrapWithOverflow"); let tr = self.a.trozos(id); if !tr.is_empty() { let t = self.m.trozos(&self.a.texto(id), &self.a.letra(id), &tr, if parte { d.w } else { SIN_LIMITE }); return Tam { w: t.w.min(if parte { d.w } else { t.w }) + p.0 + p.2, h: t.h + p.1 + p.3 }; } let mut t = self.m.texto(&self.a.texto(id), &self.a.letra(id), if parte { d.w } else { SIN_LIMITE }); if !parte && t.w > d.w + medio_pixel(self.escala) && matches!(&*self.v(id, "TextTrimming").texto(), "CharacterEllipsis" | "WordEllipsis") { let t = self.m.cortado(&self.a.texto(id), &self.a.letra(id), d.w); return Tam { w: t.w + p.0 + p.2, h: t.h + p.1 + p.3 }; } if parte { t.w = t.w.min(d.w); } t }
            "TextBoxView" => { let parte = &*self.de_dueno(id, "TextWrapping").texto() == "Wrap"; let t = self.m.texto(&self.a.texto(id), &self.a.letra(id), if parte { (d.w - 4.0).max(1.0) } else { SIN_LIMITE }); Tam { w: t.w + 4.0, h: t.h } }
            "Path" | "Line" => { let g = self.num(id, "StrokeThickness").unwrap_or(1.0); if tipo == "Line" { let n = |p| self.num(id, p).unwrap_or(0.0); Tam { w: n("X1").max(n("X2")) + g / 2.0, h: n("Y1").max(n("Y2")) + g / 2.0 } } else { self.m.dibujo(&self.v(id, "Data").texto(), d, &self.v(id, "Stretch").texto(), g) } }
            "Image" => { let i = self.m.imagen(&self.v(id, "Source")); ajusta(i, d, &self.v(id, "Stretch").texto()) }
            "StackPanel" => { let hz = self.horizontal(id); let mut t = Tam::default(); for h in hijos { let q = self.mide(h, if hz { Tam { w: SIN_LIMITE, h: d.h } } else { Tam { w: d.w, h: SIN_LIMITE } }); if hz { t.w += q.w; t.h = t.h.max(q.h) } else { t.h += q.h; t.w = t.w.max(q.w) } } t }
            "DockPanel" => { let (mut usado, mut t) = (Tam::default(), Tam::default()); for h in hijos { let q = self.mide(h, Tam { w: (d.w - usado.w).max(0.0), h: (d.h - usado.h).max(0.0) }); if matches!(&*self.lado(h), "Top" | "Bottom") { t.w = t.w.max(usado.w + q.w); usado.h += q.h } else { t.h = t.h.max(usado.h + q.h); usado.w += q.w } } Tam { w: t.w.max(usado.w), h: t.h.max(usado.h) } }
            "WrapPanel" => { let (mut fila, mut t) = (Tam::default(), Tam::default()); let vert = &*self.v(id, "Orientation").texto() == "Vertical"; let gira = |t: Tam| if vert { Tam { w: t.h, h: t.w } } else { t }; for h in hijos { let q = gira(self.mide(h, d)); if fila.w + q.w > gira(d).w + 0.01 && fila.w > 0.0 { t.w = t.w.max(fila.w); t.h += fila.h; fila = Tam::default(); } fila.w += q.w; fila.h = fila.h.max(q.h); } gira(Tam { w: t.w.max(fila.w), h: t.h + fila.h }) }
            "Viewbox" => { let q = hijos.first().map_or(Tam::default(), |h| self.mide(*h, Tam { w: SIN_LIMITE, h: SIN_LIMITE })); let k = self.cuanto(id, q, d); Tam { w: q.w * k, h: q.h * k } }
            "SquareBox" => { let l = if d.w.is_finite() { d.w } else { 0.0 }; for h in hijos { self.mide(h, Tam { w: l, h: l }); } Tam { w: l, h: l } }
            "UniformGrid" => { let (f, c) = self.cuadricula(id, &hijos); let mut t = Tam::default(); for h in hijos { t = t.max(self.mide(h, Tam { w: d.w / c as f32, h: d.h / f as f32 })); } Tam { w: t.w * c as f32, h: t.h * f as f32 } }
            "Vinyl" | "EqualizerBars" | "BlurredCover" | "WaveformBar" => crate::propios::mide(&tipo, d),
            "Canvas" => { for h in hijos { self.mide(h, Tam { w: SIN_LIMITE, h: SIN_LIMITE }); } Tam::default() }
            "Grid" => self.mide_reja(id, &hijos, d),
            "ScrollViewer" if !hijos.is_empty() => {
                // las barras automáticas salen solo si, sin ellas, no cabe
                let modo = |s: &Self, p: &str, si_no: &'static str| match s.v(id, p) { V::Nada => si_no.to_owned(), v => v.texto().to_string() };
                let caja = self.a.e(id).dueno.is_some_and(|c| self.a.es(c, "TextBox") || self.a.es(c, "PasswordBox")); let (mx, my) = (modo(self, "HorizontalScrollBarVisibility", if caja { "Hidden" } else { "Disabled" }), modo(self, "VerticalScrollBarVisibility", if caja { "Hidden" } else { "Visible" })); let n = self.a.n; let antes = |s: &Self, m: &str, p| m == "Visible" || (m == "Auto" && &*s.a.valor(id, p).texto() == "Visible"); let (mut x, mut y) = (antes(self, &mx, n.barra_x), antes(self, &my, n.barra_y));
                loop {
                    let ver = |b| V::from(if b { "Visible" } else { "Collapsed" }); self.a.pon_de_plantilla(id, n.barra_x, ver(x)); self.a.pon_de_plantilla(id, n.barra_y, ver(y));
                    let q = self.mide(hijos[0], d); let Some(c) = self.hueco(id) else { break q }; let (hay, pide) = (self.cajas[&c].hueco, self.cajas[&c].dentro);
                    let (fx, fy) = (mx == "Auto" && !x && pide.w > hay.w + 0.01, my == "Auto" && !y && pide.h > hay.h + 0.01); // y se quitan si con ellas ya cabía
                    let (qx, qy) = (mx == "Auto" && x && pide.w <= hay.w + 0.01, my == "Auto" && y && pide.h <= hay.h + 0.01); if !fx && !fy && !qx && !qy { break q } x = (x || fx) && !qx; y = (y || fy) && !qy;
                }
            }
            "ScrollContentPresenter" => { let libre = |s: &Self, p: &str, si_no: bool| s.a.e(id).dueno.map_or(si_no, |c| match s.v(c, p) { V::Nada => si_no, v => &*v.texto() != "Disabled" }); let hay = Tam { w: if libre(self, "HorizontalScrollBarVisibility", false) { SIN_LIMITE } else { d.w }, h: if libre(self, "VerticalScrollBarVisibility", true) { SIN_LIMITE } else { d.h } }; let q = hijos.first().map_or(Tam::default(), |h| self.mide(*h, hay)); let c = self.cajas.pon(id); c.dentro = q; c.hueco = d; Tam { w: q.w.min(d.w), h: q.h.min(d.h) } }
            "Track" => { let hz = self.de_dueno(id, "Orientation").texto().as_ref() != "Vertical" && !self.en_barra(id); let mut t = Tam::default(); for h in hijos { let q = self.mide(h, d); if self.a.es(h, "Thumb") { t = q } } if self.en_barra(id) { Tam::default() } else if hz { Tam { w: 0.0, h: t.h }.max(t) } else { t } }
            "VirtualizingStackPanel" | "RowsPanel" => self.mide_virtual(id, d),
            "Popup" => Tam::default(),
            _ => { let mut t = Tam::default(); for h in hijos { let q = self.mide(h, d); t = Tam { w: t.w.max(q.w), h: t.h.max(q.h) } } t }
        };
        Tam { w: t.w + p.0 + p.2, h: t.h + p.1 + p.3 }
    }
    fn de_dueno(&self, id: Id, p: &str) -> V { self.a.e(id).dueno.map_or(V::Nada, |c| self.v(c, p)) }
    fn en_barra(&self, id: Id) -> bool { self.a.e(id).dueno.is_some_and(|c| self.a.es(c, "ScrollBar")) }
    // la parte de un desplazable que enseña lo de dentro
    fn hueco(&self, id: Id) -> Option<Id> { let mut p = vec![id]; while let Some(i) = p.pop() { let e = self.a.e(i); if e.dueno == Some(id) && self.a.es(i, "ScrollContentPresenter") { return Some(i); } if i == id || e.dueno == Some(id) { p.extend(&e.hijos); } } None }
    fn lado(&self, h: Id) -> std::rc::Rc<str> { self.v(h, "DockPanel.Dock").texto() }

    // ---------- Grid ----------

    fn pistas(&self, id: Id, filas: bool) -> Vec<(Largo, f32, f32)> {
        if !filas && self.v(id, "SongColumns.Host").si() { return self.a.columnas.pistas(); }
        let (p, q, min, max) = if filas { ("RowDefinitions", "Height", "MinHeight", "MaxHeight") } else { ("ColumnDefinitions", "Width", "MinWidth", "MaxWidth") };
        let lee = |x: &crate::xaml::Nodo, k: &str| self.a.atr_de(id, x, k).map(|v| v.texto());
        let v: Vec<_> = match self.a.nombres.busca(p).and_then(|n| self.a.e(id).nodo.atr(n)) { Some(crate::xaml::Atr::Nodos(v)) => v.iter().map(|x| (lee(x, q).and_then(|t| largo(&t)).unwrap_or(Largo::Parte(1.0)), lee(x, min).and_then(|t| numero(&t)).unwrap_or(0.0), lee(x, max).and_then(|t| numero(&t)).unwrap_or(SIN_LIMITE))).collect(), _ => vec![] };
        if v.is_empty() { vec![(Largo::Parte(1.0), 0.0, SIN_LIMITE)] } else { v }
    }
    fn celda(&self, h: Id, n: usize, filas: bool) -> (usize, usize) { let (a, b) = if filas { ("Grid.Row", "Grid.RowSpan") } else { ("Grid.Column", "Grid.ColumnSpan") }; let k = if filas { V::Nada } else { self.v(h, "SongColumns.Key") }; let i = (if let V::Txt(k) = &k { self.a.columnas.cual(k).unwrap_or(0) as f32 } else { self.num(h, a).unwrap_or(0.0) } as usize).min(n - 1); (i, (self.num(h, b).unwrap_or(1.0) as usize).clamp(1, n - i)) }

    fn mide_reja(&mut self, id: Id, hijos: &[Id], d: Tam) -> Tam {
        let (cs, fs) = (self.pistas(id, false), self.pistas(id, true));
        // sin límite, una parte (`*`) se comporta como `Auto`
        let libre = |p: &(Largo, f32, f32), hay: f32| matches!(p.0, Largo::Auto) || (matches!(p.0, Largo::Parte(_)) && !hay.is_finite());
        let fija = |p: &(Largo, f32, f32)| match p.0 { Largo::Fijo(n) => n.clamp(p.1, p.2.max(p.1)), _ => p.1 };
        let (mut w, mut h): (Vec<f32>, Vec<f32>) = (cs.iter().map(fija).collect(), fs.iter().map(fija).collect());
        let sitios: Vec<_> = hijos.iter().map(|&x| (x, self.celda(x, cs.len(), false), self.celda(x, fs.len(), true))).collect();
        // primero lo que se ajusta a su contenido y luego lo que se reparte lo que queda
        let reparte = |p: &[(Largo, f32, f32)], v: &mut [f32], hay: f32| {
            if !hay.is_finite() { return; }
            let mut pend: Vec<usize> = (0..p.len()).filter(|&i| matches!(p[i].0, Largo::Parte(_))).collect();
            loop {
                let resto = (hay - (0..p.len()).filter(|i| !pend.contains(i)).map(|i| v[i]).sum::<f32>()).max(0.0); let peso: f32 = pend.iter().map(|&i| if let Largo::Parte(n) = p[i].0 { n } else { 0.0 }).sum();
                for &i in &pend { if let Largo::Parte(n) = p[i].0 { v[i] = if peso > 0.0 { resto * n / peso } else { 0.0 }; } }
                match pend.iter().position(|&i| v[i] < p[i].1 || v[i] > p[i].2) { Some(k) => { let i = pend.remove(k); v[i] = v[i].clamp(p[i].1, p[i].2.max(p[i].1)); } None => return }
            }
        };
        // lo que ocupa varias y una de ellas es una parte `*` se queda con lo que haya: no ensancha las demás
        let reparto = |p: &[(Largo, f32, f32)], (i, n): (usize, usize), hay: f32| hay.is_finite() && (i..i + n).any(|k| matches!(p[k].0, Largo::Parte(_)));
        let crece = |v: &mut [f32], p: &[(Largo, f32, f32)], (i, n): (usize, usize), q: f32, hay: f32| { let falta = q - v[i..i + n].iter().sum::<f32>(); let l: Vec<usize> = (i..i + n).filter(|&k| libre(&p[k], hay)).collect(); if falta > 0.0 && !l.is_empty() { for &k in &l { v[k] = (v[k] + falta / l.len() as f32).min(p[k].2); } } };
        // como en WPF: si ninguna fila `Auto` depende de una columna `*`, el alto de las filas `*` ya se sabe al medir las columnas `Auto`
        let parte = |p: &[(Largo, f32, f32)], (i, n): (usize, usize), hay: f32| hay.is_finite() && (i..i + n).any(|k| matches!(p[k].0, Largo::Parte(_)));
        let ya = sitios.iter().any(|&(_, c, f)| parte(&fs, f, d.h) && !parte(&cs, c, d.w) && (c.0..c.0 + c.1).any(|k| libre(&cs[k], d.w))) && !sitios.iter().any(|&(_, c, f)| parte(&cs, c, d.w) && !parte(&fs, f, d.h) && (f.0..f.0 + f.1).any(|k| libre(&fs[k], d.h)));
        if ya { for una in [true, false] { for &(x, _, f) in &sitios { if (f.1 == 1) != una || parte(&fs, f, d.h) || !(f.0..f.0 + f.1).any(|k| libre(&fs[k], d.h)) { continue; } let q = self.mide(x, Tam { w: SIN_LIMITE, h: SIN_LIMITE }); crece(&mut h, &fs, f, q.h, d.h); } } reparte(&fs, &mut h, d.h); }
        for una in [true, false] { for &(x, c, f) in &sitios { if (c.1 == 1) != una || reparto(&cs, c, d.w) || !(c.0..c.0 + c.1).any(|k| libre(&cs[k], d.w)) { continue; } let q = self.mide(x, Tam { w: SIN_LIMITE.min(if d.w.is_finite() { d.w } else { SIN_LIMITE }), h: if ya && parte(&fs, f, d.h) { h[f.0..f.0 + f.1].iter().sum() } else { SIN_LIMITE } }); crece(&mut w, &cs, c, q.w, d.w); } }
        reparte(&cs, &mut w, d.w);
        for una in [true, false] { for &(x, c, f) in &sitios { if (f.1 == 1) != una || reparto(&fs, f, d.h) || !(f.0..f.0 + f.1).any(|k| libre(&fs[k], d.h)) { continue; } let q = self.mide(x, Tam { w: w[c.0..c.0 + c.1].iter().sum(), h: SIN_LIMITE }); crece(&mut h, &fs, f, q.h, d.h); } }
        reparte(&fs, &mut h, d.h);
        // con el sitio ya sabido, la medida buena; lo que pide una parte `*` cuenta para lo que pide la rejilla
        let (mut qw, mut qh): (Vec<f32>, Vec<f32>) = (cs.iter().zip(&w).map(|(p, v)| if matches!(p.0, Largo::Parte(_)) { p.1 } else { *v }).collect(), fs.iter().zip(&h).map(|(p, v)| if matches!(p.0, Largo::Parte(_)) { p.1 } else { *v }).collect());
        for (x, c, f) in sitios { let q = self.mide(x, Tam { w: w[c.0..c.0 + c.1].iter().sum(), h: h[f.0..f.0 + f.1].iter().sum() }); if c.1 == 1 { qw[c.0] = qw[c.0].max(q.w); } if f.1 == 1 { qh[f.0] = qh[f.0].max(q.h); } }
        Tam { w: qw.iter().sum(), h: qh.iter().sum() }
    }

    fn coloca_reja(&mut self, id: Id, hijos: &[Id], r: Rect) {
        // las partes, otra vez con el tamaño de verdad
        let (cs, fs) = (self.pistas(id, false), self.pistas(id, true));
        let bordes = |s: &Self, p: &[(Largo, f32, f32)], filas: bool, hay: f32| -> Vec<f32> {
            let mut v: Vec<f32> = p.iter().map(|p| match p.0 { Largo::Fijo(n) => n.clamp(p.1, p.2.max(p.1)), _ => p.1 }).collect();
            for una in [true, false] { for &x in hijos { let (i, n) = s.celda(x, p.len(), filas); if (n == 1) != una { continue; } let q = s.cajas.get(&x).map_or(0.0, |c| if filas { c.quiere.h } else { c.quiere.w }); let l: Vec<usize> = (i..i + n).filter(|&k| matches!(p[k].0, Largo::Auto)).collect(); if l.is_empty() || (i..i + n).any(|k| matches!(p[k].0, Largo::Parte(_))) { continue; } let falta = q - v[i..i + n].iter().sum::<f32>(); if falta > 0.0 { for &k in &l { v[k] = (v[k] + falta / l.len() as f32).min(p[k].2); } } } }
            let mut pend: Vec<usize> = (0..p.len()).filter(|&i| matches!(p[i].0, Largo::Parte(_))).collect();
            loop {
                let resto = (hay - (0..p.len()).filter(|i| !pend.contains(i)).map(|i| v[i]).sum::<f32>()).max(0.0); let peso: f32 = pend.iter().map(|&i| if let Largo::Parte(n) = p[i].0 { n } else { 0.0 }).sum();
                for &i in &pend { if let Largo::Parte(n) = p[i].0 { v[i] = if peso > 0.0 { resto * n / peso } else { 0.0 }; } }
                match pend.iter().position(|&i| v[i] < p[i].1 || v[i] > p[i].2) { Some(k) => { let i = pend.remove(k); v[i] = v[i].clamp(p[i].1, p[i].2.max(p[i].1)); } None => break }
            }
            // cada una a píxel entero; lo que sobre o falte, a las que más se han apartado al redondear
            let red: Vec<f32> = v.iter().map(|x| s.red(*x)).collect(); let mut fin = red.clone(); let px = 1.0 / s.escala;
            if p.iter().any(|p| matches!(p.0, Largo::Parte(_))) {
                let falta = ((s.red(hay) - red.iter().sum::<f32>()) / px).round() as i32; let mut o: Vec<usize> = (0..v.len()).collect(); let e = |i: usize| red[i] - v[i];
                if falta < 0 { o.sort_by(|a, b| if (e(*a) - e(*b)).abs() < 1e-3 { a.cmp(b) } else { e(*b).total_cmp(&e(*a)) }); } else { o.sort_by(|a, b| e(*a).total_cmp(&e(*b))); }
                if falta.unsigned_abs() as usize <= v.len() { for i in o.into_iter().take(falta.unsigned_abs() as usize) { fin[i] = (fin[i] + px * falta.signum() as f32).max(0.0); } }
            }
            let mut b = vec![0.0]; let mut t = 0.0; for x in fin { t += x; b.push(s.red(t)); } b
        };
        let (bx, by) = (bordes(self, &cs, false, r.w), bordes(self, &fs, true, r.h));
        for &x in hijos { let (c, f) = (self.celda(x, cs.len(), false), self.celda(x, fs.len(), true)); self.coloca(x, Rect { x: r.x + bx[c.0], y: r.y + by[f.0], w: bx[c.0 + c.1] - bx[c.0], h: by[f.0 + f.1] - by[f.0] }); }
    }

    // ---------- colocar ----------

    pub fn coloca(&mut self, id: Id, r: Rect) {
        let ver = self.a.version(); let e = self.a.e(id); if e.colocado.get() == ver && self.cajas.get(&id).is_some_and(|c| c.en == Some(r)) { return; }
        // solo se ha movido: no hay nada que volver a calcular
        if e.colocado.get() == ver { if let Some(q) = self.cajas.get(&id).and_then(|c| c.en) { let (dx, dy) = (r.x - q.x, r.y - q.y); let ent = |v: f32| (v * self.escala - (v * self.escala).round()).abs() < 1e-3; if q.w == r.w && q.h == r.h && ent(dx) && ent(dy) { self.corre(id, dx, dy); return; } } }
        e.colocado.set(ver);
        if self.oculto(id) { let c = self.cajas.pon(id); let viejo = std::mem::take(&mut c.visto); c.sitio = Rect::default(); c.corta = None; c.en = Some(r); self.ensucia(viejo); return; }
        let m = self.bordes(id, "Margin"); let q = self.cajas.get(&id).copied().unwrap_or_default().quiso;
        let (w1, h1) = (self.limites(id, "Width").1, self.limites(id, "Height").1);
        let k = self.encoge(id); let (hay_w, hay_h) = ((r.w - m.0 - m.2).max(0.0) / k, (r.h - m.1 - m.3).max(0.0) / k);
        let (ha, va) = (self.v(id, "HorizontalAlignment").texto(), self.v(id, "VerticalAlignment").texto());
        let estira = |a: &str| matches!(a, "" | "Stretch");
        // si no cabe, se coloca con lo que quería y se recorta al sitio que hay
        let w = if estira(&ha) { hay_w.max(q.w).min(w1.max(q.w)) } else { q.w }; let h = if estira(&va) { hay_h.max(q.h).min(h1.max(q.h)) } else { q.h }; let (vw, vh) = (w.min(w1), h.min(h1));
        // estirado pero con tope: centrado, salvo que no quepa, que se ve desde el principio
        let x = match &*ha { "Left" => 0.0, "Right" => hay_w - vw, "Center" => (hay_w - vw) / 2.0, _ => ((hay_w - vw) / 2.0).max(0.0) }; let y = match &*va { "Top" => 0.0, "Bottom" => hay_h - vh, "Center" => (hay_h - vh) / 2.0, _ => ((hay_h - vh) / 2.0).max(0.0) };
        // se redondea lo que se aparta del padre, no el sitio en la ventana: con 10,5 importa
        let o = self.padre; let s = Rect { x: o.0 + self.red(r.x - o.0 + m.0 + x * k), y: o.1 + self.red(r.y - o.1 + m.1 + y * k), w: self.red(w), h: self.red(h) };
        // pasarse por medio píxel es solo el redondeo del margen (4 a 1,125 son 4,5): eso no se recorta
        let pasa = 0.51 / self.escala; let corta = (vw < w - 0.01 || vh < h - 0.01 || w > hay_w + pasa || h > hay_h + pasa).then(|| Rect { x: r.x + m.0, y: r.y + m.1, w: hay_w, h: hay_h });
        if k != 1.0 { self.a.e(id).escala.set((k, s.x, s.y)); } else if self.a.e(id).escala.get().0 != 1.0 && self.a.e(id).padre.is_none_or(|p| !self.a.es(p, "Viewbox")) { /* también si se la puso el programa y no el diseño; la de un `Viewbox` la lleva él */ self.a.e(id).escala.set((1.0, 0.0, 0.0)); }
        let c = self.cajas.pon(id); let viejo = c.sitio; c.sitio = s; c.corta = corta; c.en = Some(r);
        let (n, efecto) = (self.fuera.len(), self.a.efecto(id)); let cambia = viejo != s || self.a.e(id).pintado.get() != ver;
        if cambia { self.a.e(id).pintado.set(ver); let v = self.cajas[&id].visto; self.ensucia(v); }
        if let Some(m) = self.a.gira(id, s) { self.fuera.push(Fuera::Giro(m)); } if let Some(e) = efecto { self.fuera.push(Fuera::Efecto(e)); } if cambia { let v = self.mancha(s); self.cajas.get_mut(&id).unwrap().visto = v; }
        // lo que se pinta fuera de un desplazable no se ve
        let (marco, visto) = (self.recorte, self.marco); if matches!(&*self.tipo(id), "ScrollContentPresenter") { self.recorte = marco.corta(self.sale(s)); self.marco = visto.corta(s); }
        self.padre = (s.x, s.y); self.coloca_dentro(id, s); self.padre = o; self.recorte = marco; self.marco = visto; self.fuera.truncate(n);
    }

    // dónde se ve de verdad, con los giros y efectos de los de fuera
    fn sale(&self, r: Rect) -> Rect { self.fuera.iter().rev().fold(r, |r, f| match f { Fuera::Giro(m) => crate::efectos::envuelve(m, r), Fuera::Efecto(e) => e.crece(r) }) }
    fn corre(&mut self, id: Id, dx: f32, dy: f32) {
        let mueve = |r: &mut Rect| { r.x += dx; r.y += dy; }; let Some(c) = self.cajas.get_mut(&id) else { return }; let Some(en) = &mut c.en else { return }; mueve(en); if c.sitio == Rect::default() { return; }
        let mut e = self.a.e(id).escala.get(); e.1 += dx; e.2 += dy; self.a.e(id).escala.set(e); mueve(&mut c.sitio); if let Some(q) = &mut c.corta { mueve(q); } let (s, viejo) = (c.sitio, c.visto); self.ensucia(viejo); let n = self.fuera.len(); let (marco, visto) = (self.recorte, self.marco);
        if let Some(m) = self.a.gira(id, s) { self.fuera.push(Fuera::Giro(m)); } if let Some(e) = self.a.efecto(id) { self.fuera.push(Fuera::Efecto(e)); } let v = self.mancha(s); self.cajas.get_mut(&id).unwrap().visto = v;
        if self.a.es(id, "ScrollContentPresenter") { self.recorte = marco.corta(self.sale(s)); self.marco = visto.corta(s); }
        if self.a.e(id).virt.is_some() { let o = std::mem::replace(&mut self.padre, (s.x, s.y)); self.coloca_dentro(id, s); self.padre = o; } else { for i in 0..self.a.e(id).hijos.len() { let h = self.a.e(id).hijos[i]; self.corre(h, dx, dy); } }
        self.recorte = marco; self.marco = visto; self.fuera.truncate(n);
    }
    // un píxel de más por los bordes suavizados
    fn mancha(&mut self, r: Rect) -> Rect { if r.vacio() { return r; } let r = self.sale(r); let r = Rect { x: r.x - 1.0, y: r.y - 1.0, w: r.w + 2.0, h: r.h + 2.0 }.corta(self.recorte); self.ensucia(r); r }
    pub(crate) fn ensucia(&mut self, r: Rect) { self.a.mueve(); if !r.vacio() { self.zona = Some(self.zona.map_or(r, |z| z.une(r))); } }

    fn coloca_dentro(&mut self, id: Id, s: Rect) {
        let (tipo, hijos) = (self.tipo(id), self.a.e(id).hijos.clone()); let p = self.relleno(id, &tipo);
        let r = Rect { x: s.x + p.0, y: s.y + p.1, w: (s.w - p.0 - p.2).max(0.0), h: (s.h - p.1 - p.3).max(0.0) };
        let quiere = |s: &Self, h: Id| s.cajas.get(&h).map_or(Tam::default(), |c| c.quiere);
        match &*tipo {
            "TextBlock" | "TextBoxView" => {}
            "StackPanel" => { let hz = self.horizontal(id); let mut o = 0.0; for h in hijos { let q = quiere(self, h); if hz { self.coloca(h, Rect { x: r.x + o, w: q.w, ..r }); o += q.w } else { self.coloca(h, Rect { y: r.y + o, h: q.h, ..r }); o += q.h } } }
            "DockPanel" => { let mut l = r; let ultimo = hijos.len().saturating_sub(1); let llena = &*self.v(id, "LastChildFill").texto() != "False"; for (i, h) in hijos.into_iter().enumerate() { if i == ultimo && llena { self.coloca(h, l); break; } let q = quiere(self, h); match &*self.lado(h) { "Top" => { self.coloca(h, Rect { h: q.h.min(l.h), ..l }); l.y += q.h; l.h = (l.h - q.h).max(0.0) } "Bottom" => { let a = q.h.min(l.h); self.coloca(h, Rect { y: l.y + l.h - a, h: a, ..l }); l.h -= a } "Right" => { let a = q.w.min(l.w); self.coloca(h, Rect { x: l.x + l.w - a, w: a, ..l }); l.w -= a } _ => { self.coloca(h, Rect { w: q.w.min(l.w), ..l }); l.x += q.w; l.w = (l.w - q.w).max(0.0) } } } }
            "WrapPanel" => { let (mut x, mut y, mut alto) = (0.0, 0.0, 0.0f32); let vert = &*self.v(id, "Orientation").texto() == "Vertical"; let tope = if vert { r.h } else { r.w }; let mut fila = vec![]; let mut filas = vec![]; for h in hijos { let q = quiere(self, h); let (a, b) = if vert { (q.h, q.w) } else { (q.w, q.h) }; if x + a > tope + 0.01 && x > 0.0 { filas.push((std::mem::take(&mut fila), y, alto)); y += alto; x = 0.0; alto = 0.0; } fila.push((h, x, a)); x += a; alto = alto.max(b); } filas.push((fila, y, alto)); for (f, y, alto) in filas { for (h, x, a) in f { self.coloca(h, if vert { Rect { x: r.x + y, y: r.y + x, w: alto, h: a } } else { Rect { x: r.x + x, y: r.y + y, w: a, h: alto } }); } } }
            "Viewbox" => if let Some(h) = hijos.first() { let q = quiere(self, *h); let k = self.cuanto(id, q, Tam { w: r.w, h: r.h }); let (x, y) = (r.x + (r.w - q.w * k) / 2.0, r.y + (r.h - q.h * k) / 2.0); if self.a.e(*h).escala.get() != (k, x, y) { self.a.e(*h).escala.set((k, x, y)); self.a.e(*h).colocado.set(0); } let o = std::mem::replace(&mut self.padre, (x, y)); self.coloca(*h, Rect { x, y, w: q.w, h: q.h }); self.padre = o; }
            "SquareBox" => for h in hijos { self.coloca(h, Rect { h: r.w, ..r }) },
            "UniformGrid" => { let (f, c) = self.cuadricula(id, &hijos); let (w, h) = (r.w / c as f32, r.h / f as f32); let mut i = 0; for x in hijos { self.coloca(x, Rect { x: r.x + (i % c) as f32 * w, y: r.y + (i / c) as f32 * h, w, h }); if !self.oculto(x) { i += 1; } } }
            "Canvas" => for h in hijos { let q = quiere(self, h); let (x, y) = (self.num(h, "Canvas.Left").unwrap_or(0.0), self.num(h, "Canvas.Top").unwrap_or(0.0)); self.coloca(h, Rect { x: r.x + x, y: r.y + y, w: q.w, h: q.h }) },
            "Grid" => self.coloca_reja(id, &hijos, r),
            "ScrollContentPresenter" => {
                let q = self.cajas[&id].dentro; let (mx, my) = ((q.w - r.w).max(0.0), (q.h - r.h).max(0.0)); let c = self.a.e(id).dueno.unwrap_or(id); let (x, y) = self.bajado.get(&c).copied().unwrap_or_default(); let (x, y) = (x.clamp(0.0, mx), y.clamp(0.0, my as f64) as f32); let n = self.a.n;
                for (p, v) in [(n.max_x, mx), (n.max_y, my), (n.ver_x, r.w), (n.ver_y, r.h), (n.en_x, x), (n.en_y, y)] { self.a.pon_de_plantilla(c, p, V::Num(v as f64)); }
                self.cajas.get_mut(&id).unwrap().hueco = Tam { w: r.w, h: r.h };
                if let Some(h) = hijos.first() { self.coloca(*h, Rect { x: r.x - self.red(x), y: r.y - self.red(y), w: q.w.max(r.w), h: q.h.max(r.h) }) }
            }
            "Track" => {
                let n = |s: &Self, p: &str, si_no: f32| s.a.e(id).dueno.and_then(|c| s.num(c, p)).unwrap_or(si_no); let barra = self.en_barra(id);
                let vert = match &*self.de_dueno(id, "Orientation").texto() { "Vertical" => true, "Horizontal" => false, _ => barra };
                let (min, max, val) = (n(self, "Minimum", 0.0), n(self, "Maximum", if barra { 1.0 } else { 10.0 }), n(self, "Value", 0.0)); let rango = (max - min).max(0.0); let largo = if vert { r.h } else { r.w };
                let Some(&t) = hijos.iter().find(|h| self.a.es(**h, "Thumb")) else { return };
                let tirador = if barra { let v = n(self, "ViewportSize", 0.0); if rango <= 0.0 { for h in hijos { self.coloca(h, Rect { x: r.x, y: r.y, w: 0.0, h: 0.0 }) } return } let v = if largo <= 72.0 { v } else { v.max(36.0 * rango / (largo - 36.0)) }; largo * v / (rango + v) } else { let q = quiere(self, t); if vert { q.h } else { q.w } }.min(largo);
                let (queda, parte) = (largo - tirador, if rango > 0.0 { ((val - min) / rango).clamp(0.0, 1.0) } else { 0.0 }); let antes = queda * parte;
                // en vertical, el principio está abajo salvo que se diga al revés
                let del_reves = vert && !self.v(id, "IsDirectionReversed").si(); let a = if del_reves { queda - antes } else { antes }; let pon = |o: f32, l: f32| if vert { Rect { y: r.y + o, h: l, ..r } } else { Rect { x: r.x + o, w: l, ..r } };
                self.coloca(t, pon(a, tirador)); let otros: Vec<Id> = hijos.iter().copied().filter(|h| *h != t).collect();
                for (i, h) in otros.into_iter().enumerate() { let primero = (i == 0) != del_reves; self.coloca(h, if primero { pon(0.0, a) } else { pon(a + tirador, queda - a) }); }
            }
            "VirtualizingStackPanel" | "RowsPanel" => self.coloca_virtual(id, r),
            "Popup" => {}
            _ => for h in hijos { self.coloca(h, r) },
        }
    }
}

/// El tamaño de una imagen dentro de un hueco (`Stretch`, `Uniform` si no se dice).
pub fn ajusta(i: Tam, d: Tam, modo: &str) -> Tam {
    if i.w <= 0.0 || i.h <= 0.0 { return Tam::default(); }
    let (a, b) = (d.w / i.w, d.h / i.h); let (a, b) = match (a.is_finite(), b.is_finite()) { (false, false) => (1.0, 1.0), (true, false) => (a, a), (false, true) => (b, b), _ => (a, b) };
    let (a, b) = match modo { "None" => (1.0, 1.0), "Fill" => (a, b), "UniformToFill" => (a.max(b), a.max(b)), _ => (a.min(b), a.min(b)) }; Tam { w: i.w * a, h: i.h * b }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    struct F; impl Medidas for F { fn texto(&self, t: &str, l: &Letra, ancho: f32) -> Tam { let w = t.chars().count() as f32 * 10.0; let n = if ancho.is_finite() { (w / ancho.max(10.0)).ceil().max(1.0) } else { 1.0 }; Tam { w: w.min(ancho), h: n * l.tam } } }
    fn prueba(x: &str, w: f32, h: f32, que: &[(&str, [f32; 4])]) {
        let mut a = Arbol::nuevo(); let n = Rc::new(crate::xaml::leer(&x.replacen('>', " xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'>", 1), &mut a.nombres).unwrap()); let r = a.crea(&n, None, None);
        let mut c = Colocador::nuevo(&mut a, &F, 1.0); c.todo(r, w, h);
        for (n, e) in que { let i = c.a.con_nombre(r, n).unwrap(); let s = c.cajas[&i].sitio; assert_eq!([s.x, s.y, s.w, s.h], *e, "{n}"); }
    }
    #[test]
    fn rejilla() {
        prueba("<Grid><Grid.ColumnDefinitions><ColumnDefinition Width='100'/><ColumnDefinition Width='Auto'/><ColumnDefinition Width='*'/><ColumnDefinition Width='2*' MinWidth='150'/></Grid.ColumnDefinitions><Grid.RowDefinitions><RowDefinition Height='Auto'/><RowDefinition/></Grid.RowDefinitions><Border x:Name='A' Grid.Column='1' Width='50' Height='30' Margin='5'/><Border x:Name='B' Grid.Column='2' Grid.Row='1'/><Border x:Name='C' Grid.Column='3' Grid.Row='1'/><Border x:Name='D' Grid.Row='1' Grid.ColumnSpan='2'/></Grid>",
            340.0, 200.0, &[("A", [105.0, 5.0, 50.0, 30.0]), ("B", [160.0, 40.0, 30.0, 160.0]), ("C", [190.0, 40.0, 150.0, 160.0]), ("D", [0.0, 40.0, 160.0, 160.0])]);
    }
    #[test]
    fn acoplar_y_apilar() {
        prueba("<DockPanel><Border x:Name='Ab' DockPanel.Dock='Bottom' Height='20'/><Border x:Name='De' DockPanel.Dock='Right' Width='40'/><StackPanel x:Name='Iz' Margin='10,0'><TextBlock x:Name='T' FontSize='14' Text='hola' HorizontalAlignment='Right'/><Border x:Name='No' Visibility='Collapsed' Height='99'/><Border x:Name='U' Height='8' Width='30'/></StackPanel></DockPanel>",
            200.0, 100.0, &[("Ab", [0.0, 80.0, 200.0, 20.0]), ("De", [160.0, 0.0, 40.0, 80.0]), ("Iz", [10.0, 0.0, 140.0, 80.0]), ("T", [110.0, 0.0, 40.0, 14.0]), ("U", [65.0, 14.0, 30.0, 8.0])]);
    }
    #[test]
    fn bordes_texto_y_vueltas() {
        prueba("<StackPanel><Border x:Name='B' BorderThickness='1' Padding='4,2' HorizontalAlignment='Left'><TextBlock x:Name='T' FontSize='10' TextWrapping='Wrap' MaxWidth='50' Text='doce letras!'/></Border><WrapPanel><Border x:Name='U' Width='60' Height='10'/><Border x:Name='D' Width='60' Height='20'/><Border x:Name='R' Width='30' Height='10' VerticalAlignment='Top'/></WrapPanel></StackPanel>",
            100.0, 300.0, &[("B", [0.0, 0.0, 60.0, 36.0]), ("T", [5.0, 3.0, 50.0, 30.0]), ("U", [0.0, 36.0, 60.0, 10.0]), ("D", [0.0, 46.0, 60.0, 20.0]), ("R", [60.0, 46.0, 30.0, 10.0])]);
    }
    // el redondeo no recorta (la bola del volumen se sale de su barra); lo que de verdad no cabe, sí
    #[test]
    fn redondear_no_recorta() {
        for escala in [0.9, 1.0, 1.125, 1.25, 1.35, 1.5, 1.75, 2.25] {
            let mut a = Arbol::nuevo(); let x = "<StackPanel xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml' Orientation='Horizontal' VerticalAlignment='Center'><Slider x:Name='A' Width='96' Margin='4,0,0,0'/><Border x:Name='B' Width='30' Height='18' Margin='0,2,4,3'/><Grid Height='18'><Border x:Name='C' Height='40'/></Grid></StackPanel>";
            let n = Rc::new(crate::xaml::leer(x, &mut a.nombres).unwrap()); let r = a.crea(&n, None, None); let mut c = Colocador::nuevo(&mut a, &F, escala); c.todo(r, 100.0, 200.0);
            let corta = |n: &str| { let i = c.a.con_nombre(r, n).unwrap(); c.cajas[&i].corta.is_some() }; assert_eq!([corta("A"), corta("B"), corta("C")], [false, false, true], "{escala}");
        }
    }
    // lo que no cabe en un `Viewbox` se encoge, y al haber sitio otra vez vuelve a su tamaño
    #[test]
    fn encoge_lo_que_no_cabe() {
        let mut a = Arbol::nuevo(); let x = "<Grid xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'><Viewbox Stretch='Uniform' StretchDirection='DownOnly'><Border x:Name='A' Width='100' Height='200'/></Viewbox></Grid>";
        let n = Rc::new(crate::xaml::leer(x, &mut a.nombres).unwrap()); let r = a.crea(&n, None, None); let i = a.con_nombre(r, "A").unwrap();
        for (alto, k) in [(100.0, 0.5), (300.0, 1.0), (50.0, 0.25)] { let mut c = Colocador::nuevo(&mut a, &F, 1.0); c.todo(r, 400.0, alto); drop(c); assert_eq!(a.e(i).escala.get().0, k, "{alto}"); }
    }
}
