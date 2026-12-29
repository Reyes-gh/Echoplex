//! Los elementos y el valor de cada propiedad, con la prioridad de WPF. Un valor se calcula cuando se pide: no hay que llevar la cuenta
//! de quién depende de quién, y un cambio en los datos solo obliga a volver a mirar lo que está en pantalla.
use crate::anima::{Canal, Guion, Vigia};
use crate::rapido::Tabla;
use crate::xaml::{Atr, Extension, Nodo, Nombre, Nombres};
use std::{cell::{Cell, RefCell}, collections::HashMap, fmt, rc::Rc};

/// Los datos que enseña el diseño. Lo implementa la app; en las pruebas, un mapa.
pub trait Modelo {
    fn dame(&self, prop: &str) -> V;
    fn pon(&self, _prop: &str, _v: V) {}
    /// Para elegir la plantilla (`DataType`).
    fn tipo(&self) -> &str { "" }
}
/// Una lista que da sus elementos cuando se piden: 100.000 canciones no crean 100.000 objetos.
pub trait Lista { fn cuantos(&self) -> usize; fn elemento(&self, i: usize) -> V;
    /// Las filas de la misma clase tienen la misma plantilla y miden lo mismo de alto (cabecera, canción…).
    fn clase(&self, _i: usize) -> u32 { 0 } }

#[derive(Clone, Default)]
pub enum V { #[default] Nada, Si(bool), Num(f64), Txt(Rc<str>), Nodo(Rc<Nodo>), Modelo(Rc<dyn Modelo>), Lista(Rc<dyn Lista>) }

impl fmt::Debug for V { fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { match self { V::Nodo(n) => write!(f, "<nodo {:?}>", n.tipo), V::Modelo(m) => write!(f, "<{}>", m.tipo()), V::Lista(l) => write!(f, "<lista de {}>", l.cuantos()), v => write!(f, "«{}»", v.texto()) } } }
impl PartialEq for V {
    fn eq(&self, o: &V) -> bool {
        match (self, o) { (V::Nada, V::Nada) => true, (V::Modelo(a), V::Modelo(b)) => Rc::ptr_eq(a, b), (V::Lista(a), V::Lista(b)) => Rc::ptr_eq(a, b), (V::Nodo(a), V::Nodo(b)) => Rc::ptr_eq(a, b),
            (V::Nada | V::Modelo(_) | V::Lista(_) | V::Nodo(_), _) | (_, V::Nada | V::Modelo(_) | V::Lista(_) | V::Nodo(_)) => false,
            // en el XAML todo es texto: `Value="True"` tiene que valer para un sí/no, y `Value="0"` para un número
            (V::Num(a), V::Num(b)) => a == b, (V::Num(n), V::Txt(t)) | (V::Txt(t), V::Num(n)) => t.trim().parse() == Ok(*n), _ => self.texto().eq_ignore_ascii_case(&o.texto()) }
    }
}
impl From<&str> for V { fn from(s: &str) -> V { V::Txt(s.into()) } }
impl From<bool> for V { fn from(s: bool) -> V { V::Si(s) } }
impl From<f64> for V { fn from(s: f64) -> V { V::Num(s) } }
impl V {
    pub fn texto(&self) -> Rc<str> { match self { V::Txt(t) => t.clone(), V::Si(b) => if *b { "True" } else { "False" }.into(), V::Num(n) => n.to_string().into(), _ => "".into() } }
    pub fn si(&self) -> bool { match self { V::Si(b) => *b, V::Txt(t) => t.eq_ignore_ascii_case("true"), _ => false } }
    pub fn num(&self) -> Option<f64> { match self { V::Num(n) => Some(*n), V::Txt(t) => t.trim().parse().ok().filter(|n: &f64| n.is_finite()), _ => None } }
    /// Como `NullToVisibilityConverter`: nada, texto vacío o lista vacía.
    pub fn vacio(&self) -> bool { match self { V::Nada => true, V::Txt(t) => t.is_empty(), V::Lista(l) => l.cuantos() == 0, _ => false } }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Id(pub u32);

/// Lo que cambia el usuario: lo miran los disparadores (`IsMouseOver`, `IsPressed`…).
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Estado { pub encima: bool, pub pulsado: bool, pub marcado: bool, pub foco: bool, pub arrastrando: bool, pub elegido: bool, pub abierto: bool }

pub struct Elem {
    pub nodo: Rc<Nodo>,
    pub padre: Option<Id>,
    pub hijos: Vec<Id>,
    /// El control de cuya plantilla sale este elemento (`TemplatedParent`).
    pub dueno: Option<Id>,
    pub datos: Option<V>,
    pub estado: Estado,
    /// Puesto desde el programa (una animación, el texto que se escribe…): manda sobre lo demás.
    pub puesto: Vec<(Nombre, V)>,
    /// Plantilla con la que se crearon los hijos: si cambia, se crean otra vez.
    plantilla: Option<Rc<Nodo>>,
    /// La plantilla de la que sale: el control (o la raíz, si es de datos) y ella. Los nombres solo valen dentro de la misma.
    pub(crate) ambito: Option<(Id, Rc<Nodo>)>,
    locales: Option<Rc<Dicc>>,
    /// Lo que enseñaba (la lista o el contenido) cuando se crearon los hijos.
    visto: V,
    /// Valores ya calculados; valen mientras no cambie nada (`version`).
    pub(crate) cache: RefCell<(u32, Vec<(Nombre, Option<V>)>)>,
    /// En qué `version` se midió, se colocó y se pintó; 0 = hay que volver a hacerlo.
    pub(crate) mirado: Cell<u32>, pub(crate) vigias: Vec<Vigia>,
    /// Lo que mueven las animaciones: manda sobre todo lo demás.
    pub animado: Vec<(Canal, f64)>,
    /// Dónde quedó pintado la última vez, si algo lo mueve.
    pub(crate) pintada: Cell<Option<crate::medir::Rect>>,
    /// Lo que ocupa pintado con todo lo de dentro, y de qué `traza` es (`efectos.rs`).
    pub(crate) abarca: Cell<(u32, crate::medir::Rect)>,
    /// Cuántas veces ha movido algo de dentro una animación.
    pub(crate) dentro: Cell<u32>,
    pub(crate) virt: Option<Box<crate::listas::Virtual>>,
    reglas: std::cell::OnceCell<Option<(Rc<Nodo>, Rc<Reglas>)>>,
    /// Lo encoge un `Viewbox` o su `LayoutTransform`: cuánto y desde qué punto.
    pub(crate) escala: Cell<(f32, f32, f32)>,
    pub medido: Cell<u32>, pub colocado: Cell<u32>, pub pintado: Cell<u32>,
}
impl Elem { pub(crate) fn plantilla(&self) -> Option<&Rc<Nodo>> { self.plantilla.as_ref() } }
/// Un estilo o los disparadores de una plantilla, ya preparados: qué pone y cuándo. La máscara descarta de un vistazo lo que no pone nadie.
pub(crate) struct Reglas { pone: Vec<Pone>, si: Vec<(Rc<Nodo>, Vec<Pone>)>, base: Option<Rc<Reglas>>, mascara: u128, /** `EventSetter` */ eventos: Vec<(Rc<str>, Rc<str>)> }
type Pone = (Nombre, Option<Rc<str>>, Atr);
fn bit(p: Nombre) -> u128 { 1 << (p.0 % 128) }
#[derive(Default)]
struct Dicc { claves: Tabla<Rc<str>, Rc<Nodo>>, por_tipo: Tabla<Nombre, Rc<Nodo>>, por_dato: Tabla<Rc<str>, Rc<Nodo>> }
#[derive(Clone)]
enum De { Suelto, Control(Id, Rc<Nodo>), Dato(Id, Rc<Nodo>), Raiz(Rc<Nodo>) }

macro_rules! nombres { ($($c:ident $t:literal),* $(,)?) => { #[derive(Clone, Copy)] #[allow(non_snake_case)] pub struct N { $(pub $c: Nombre),* } impl N { fn nuevo(n: &mut Nombres) -> N { N { $($c: n.de($t)),* } } } } }
nombres! { key "x:Key", name "x:Name", style "Style", template "Template", triggers "Triggers", st_triggers "Style.Triggers", ct_triggers "ControlTemplate.Triggers", dt_triggers "DataTemplate.Triggers", based "BasedOn", target_type "TargetType", property "Property", value "Value",
    target "TargetName", source "SourceName", binding "Binding", conditions "Conditions", resources "Resources", data_type "DataType", datacontext "DataContext", content "Content", content_template "ContentTemplate", items_source "ItemsSource", item_template "ItemTemplate", items_panel "ItemsPanel",
    setter "Setter", multi_trigger "MultiTrigger", multi_data_trigger "MultiDataTrigger", t_style "Style", text_block "TextBlock", stack "StackPanel", text "Text", text_view "TextBoxView",
    foreground "Foreground", font_size "FontSize", font_family "FontFamily", font_weight "FontWeight", te_foreground "TextElement.Foreground", te_size "TextElement.FontSize", te_family "TextElement.FontFamily", te_weight "TextElement.FontWeight", is_enabled "IsEnabled", visibility "Visibility", decrease "DecreaseRepeatButton", increase "IncreaseRepeatButton", thumb "Thumb", giro "RenderTransform", loaded "Loaded", sees "IsVisibleChanged", sizes "SizeChanged", col_key "SongColumns.Key", encoge "LayoutTransform", width "Width", opacity "Opacity", suave "SmoothOpacity", effect "Effect", enter "EnterActions", exit "ExitActions", max_y "ScrollableHeight", max_x "ScrollableWidth", ver_y "ViewportHeight", ver_x "ViewportWidth", en_y "VerticalOffset", en_x "HorizontalOffset", barra_y "ComputedVerticalScrollBarVisibility", barra_x "ComputedHorizontalScrollBarVisibility" }

pub struct Arbol { pub nombres: Nombres, pub n: N, elems: Vec<Option<Elem>>, libres: Vec<Id>, todos: Dicc, base: Dicc, locales: usize, /** lo que tapa toda la ventana cuando se ve: lo que se mueve sin fin detrás se para y sigue desde ahí */ pub delante: Option<Id>, version: Cell<u32>, /** cambia cuando cambia el sitio de algo */ traza: Cell<u32>, /** hay que borrar donde estaban */ pub(crate) quitados: Vec<Id>, pub(crate) guiones: Vec<Guion>, pub(crate) con_vigia: Vec<Id>, /** los que llevan `Anim.SmoothOpacity`, y la opacidad a la que van (NaN: aún ninguna) */ pub(crate) suaves: Vec<(Id, f64)>, /** lo suave llega sin fundido: la ventana vuelve de no verse */ pub(crate) de_golpe: bool, /** avisos de animaciones acabadas */ pub terminados: Vec<u32>, /** elementos que repintar aunque no se muevan */ pub repinta: Vec<Id>, /** recién creados que quieren saberlo */ pub(crate) nacidos: Vec<Id>, /** los que avisan al cambiar de tamaño */ pub(crate) medidos: Vec<(Id, (f32, f32))>, /** `Anim.Enabled` */ pub animaciones: bool, pub columnas: crate::listas::Columnas, pub(crate) contenedores: HashMap<(&'static str, usize, usize), Rc<Nodo>>, /** los `Popup` del diseño */ pub(crate) popups: Vec<Id>, controles: Tabla<Nombre, Rc<Nodo>>, compiladas: RefCell<Tabla<*const Nodo, (Rc<Nodo>, Rc<Reglas>)>>, /** cambia al cargar otro tema */ pub tema: u32 }

impl Default for Arbol { fn default() -> Self { Arbol::nuevo() } }

impl Arbol {
    pub fn nuevo() -> Arbol {
        let mut nombres = Nombres::default(); let n = N::nuevo(&mut nombres); let mut a = Arbol { nombres, n, elems: vec![], libres: vec![], todos: Dicc::default(), base: Dicc::default(), locales: 0, delante: None, version: Cell::new(1), traza: Cell::new(1), quitados: vec![], guiones: vec![], con_vigia: vec![], suaves: vec![], de_golpe: false, terminados: vec![], repinta: vec![], nacidos: vec![], medidos: vec![], animaciones: true, columnas: Default::default(), contenedores: HashMap::new(), popups: vec![], controles: Default::default(), compiladas: Default::default(), tema: 0 };
        let b = crate::xaml::leer(include_str!("base.xaml"), &mut a.nombres).expect("plantillas base"); let mut d = Dicc::default(); a.anota(&b.hijos, &mut d); a.base = d; a
    }
    pub fn e(&self, id: Id) -> &Elem { self.elems[id.0 as usize].as_ref().expect("elemento ya quitado") }
    /// Ha cambiado un dato: lo calculado ya no vale.
    pub fn cambia(&self) { self.mueve(); self.version.set(self.version.get().wrapping_add(1)); }
    /// Algo puede haber cambiado de sitio: lo que ocupaba cada uno ya no vale.
    pub(crate) fn mueve(&self) { self.traza.set(self.traza.get().wrapping_add(1).max(1)); }
    pub(crate) fn traza(&self) -> u32 { self.traza.get() }
    /// Solo se mueve ese: él y los de fuera.
    pub(crate) fn mueve_a(&self, id: Id) { let mut a = Some(id); while let Some(i) = a { let e = self.e(i); e.abarca.set(Default::default()); if i != id { e.dentro.set(e.dentro.get().wrapping_add(1)); } a = e.padre; } }
    pub fn version(&self) -> u32 { self.version.get() }
    pub fn vale(&self, id: Id) -> bool { self.elems.get(id.0 as usize).is_some_and(|e| e.is_some()) }
    pub(crate) fn uno(&mut self, id: Id) -> &mut Elem { self.elems[id.0 as usize].as_mut().expect("elemento ya quitado") }
    /// Solo ha cambiado esto: se recalcula lo suyo y lo de dentro, y se vuelve a medir de aquí hacia arriba.
    pub fn toca(&self, id: Id) {
        self.mueve();
        let mut p = vec![id]; while let Some(i) = p.pop() { let e = self.e(i); e.cache.borrow_mut().0 = 0; e.mirado.set(0); e.medido.set(0); e.colocado.set(0); e.pintado.set(0); p.extend(&e.hijos); }
        let mut a = self.e(id).padre; while let Some(i) = a { let e = self.e(i); e.medido.set(0); e.colocado.set(0); a = e.padre; }
    }
    /// Se mueve lo de dentro sin cambiar de tamaño (al desplazar).
    pub fn recoloca(&self, id: Id) { self.mueve(); let mut a = Some(id); while let Some(i) = a { let e = self.e(i); e.colocado.set(0); a = e.padre; } }
    /// Cambia cómo está un elemento; dice si a alguien le importa (algún disparador lo mira).
    pub fn cambia_estado(&mut self, id: Id, que: &str, f: impl FnOnce(&mut Estado)) -> bool {
        let e = self.uno(id); let antes = e.estado; f(&mut e.estado); if antes == e.estado { return false; }
        match self.a_quien_importa(id, que) { Some(q) => { self.toca(q); true } None => false }
    }
    fn a_quien_importa(&self, id: Id, que: &str) -> Option<Id> {
        let e = self.e(id); let yo = if let Some(Atr::Texto(t)) = e.nodo.atr(self.n.name) { Some(t) } else { None };
        // un disparador de la plantilla (o de la tarjeta) de la que sale, que lo mira por su nombre
        if let Some((c, t)) = &e.ambito { if self.mira(t, que, yo) || (*c == id && self.mira(t, que, None)) { return Some(*c); } }
        // lo de dentro de un botón o una fila puede mirarlo con `AncestorType`
        if matches!(self.nombres.texto(e.nodo.tipo), "Button" | "ToggleButton" | "RepeatButton" | "RadioButton" | "CheckBox" | "Thumb" | "ListViewItem" | "TreeViewItem" | "MenuItem" | "TextBox" | "PasswordBox") || e.plantilla.as_ref().is_some_and(|t| self.mira(t, que, None)) { return Some(id); }
        let mut s = self.estilo(id); while let Some(x) = s { if self.mira(&x, que, None) { return Some(id); } s = self.base_estilo(id, &x); } None
    }
    fn mira(&self, t: &Nodo, que: &str, de: Option<&Rc<str>>) -> bool {
        let uno = |x: &Nodo| matches!(x.atr(self.n.property), Some(Atr::Texto(p)) if p.rsplit('.').next() == Some(que)) && match (x.atr(self.n.source), de) { (None, None) => true, (Some(Atr::Texto(a)), Some(b)) => a == b, _ => false }
            // o con un enlace a su nombre: `{Binding IsMouseOver, ElementName=Bd}`
            || de.is_some_and(|b| matches!(x.atr(self.n.binding), Some(Atr::Ext(e)) if matches!(e.principal("Path"), Some(Atr::Texto(p)) if &**p == que) && matches!(e.clave("ElementName"), Some(Atr::Texto(a)) if a == b)));
        [self.n.triggers, self.n.st_triggers, self.n.ct_triggers, self.n.dt_triggers].iter().any(|k| matches!(t.atr(*k), Some(Atr::Nodos(v)) if v.iter().any(|x| uno(x) || matches!(x.atr(self.n.conditions), Some(Atr::Nodos(c)) if c.iter().any(|c| uno(c))))))
    }
    /// Lo que un control calcula y solo mira su plantilla (dónde va un desplazable, qué barras enseña).
    pub fn pon_de_plantilla(&mut self, id: Id, p: Nombre, v: V) {
        if self.e(id).puesto.iter().any(|x| x.0 == p && x.1 == v) { return; }
        let e = self.uno(id); match e.puesto.iter_mut().find(|x| x.0 == p) { Some(x) => x.1 = v, None => e.puesto.push((p, v)) } e.cache.borrow_mut().0 = 0;
        let mut pend = e.hijos.clone();
        while let Some(i) = pend.pop() { let e = self.e(i); if e.dueno != Some(id) { continue; } e.cache.borrow_mut().0 = 0; e.medido.set(0); e.colocado.set(0); if self.es(i, "ScrollBar") { let mut b = vec![i]; while let Some(i) = b.pop() { let e = self.e(i); e.cache.borrow_mut().0 = 0; e.medido.set(0); e.colocado.set(0); e.pintado.set(0); b.extend(&e.hijos); } } else { pend.extend(&e.hijos); } }
    }
    pub fn m(&mut self, id: Id) -> &mut Elem { self.cambia(); self.elems[id.0 as usize].as_mut().expect("elemento ya quitado") }
    pub fn vivos(&self) -> usize { self.elems.len() - self.libres.len() }
    pub fn es(&self, id: Id, tipo: &str) -> bool { self.nombres.texto(self.e(id).nodo.tipo) == tipo }

    /// Un diccionario de recursos (tema, estilos): lo último que se carga gana, como en WPF.
    pub fn carga_recursos(&mut self, d: &Nodo) { self.tema += 1; self.cambia(); let mut t = std::mem::take(&mut self.todos); self.anota(&d.hijos, &mut t); self.todos = t; }
    fn anota(&mut self, v: &[Rc<Nodo>], en: &mut Dicc) {
        for r in v {
            if self.nombres.texto(r.tipo) == "ResourceDictionary" { self.anota(&r.hijos, en); }
            else if let Some(Atr::Texto(k)) = r.atr(self.n.key) { en.claves.insert(k.clone(), r.clone()); }
            else if let (true, Some(t)) = (r.tipo == self.n.t_style, r.atr(self.n.target_type)) { let t = self.tipo_de(t); en.por_tipo.insert(t, r.clone()); }
            else if let Some(t) = r.atr(self.n.data_type) { let t = self.tipo_de(t); en.por_dato.insert(self.nombres.texto(t).into(), r.clone()); }
        }
    }
    // el diccionario más cercano subiendo por el árbol, y si no, el de todos
    fn en_recursos<T>(&self, id: Id, f: impl Fn(&Dicc) -> Option<T>) -> Option<T> {
        if self.locales > 0 { let mut a = Some(id); while let Some(i) = a { let e = self.e(i); if let Some(x) = e.locales.as_ref().and_then(|d| f(d)) { return Some(x); } a = e.padre; } }
        f(&self.todos)
    }
    pub(crate) fn de_base(&self, k: &str) -> Option<Rc<Nodo>> { self.base.claves.get(k).cloned() }
    /// Un control con su propio XAML (`VolumePanel`): donde se use, se pone lo que lleva dentro.
    pub fn carga_control(&mut self, tipo: &str, n: Rc<Nodo>) { let t = self.nombres.de(tipo); self.controles.insert(t, n); }
    // `{x:Type vm:CardVm}` o `Button` → el nombre sin prefijo
    fn tipo_de(&mut self, a: &Atr) -> Nombre {
        let t: Rc<str> = match a { Atr::Texto(t) => t.clone(), Atr::Ext(e) => match e.principal("TypeName") { Some(Atr::Texto(t)) => t.clone(), _ => "".into() }, _ => "".into() };
        self.nombres.de(t.rsplit(':').next().unwrap_or(""))
    }

    // ---------- crear y quitar ----------

    pub fn crea(&mut self, nodo: &Rc<Nodo>, padre: Option<Id>, datos: Option<V>) -> Id { self.nace(nodo, padre, De::Suelto, datos) }
    /// Crea un elemento dentro de otro ya puesto, como si estuviera escrito en él.
    pub fn anade(&mut self, padre: Id, nodo: &Rc<Nodo>) -> Id { let h = self.mete(padre, nodo, De::Suelto, None); self.toca(padre); h }
    /// Lo mismo, con sus propios datos.
    pub fn anade_con(&mut self, padre: Id, nodo: &Rc<Nodo>, datos: V) -> Id { let h = self.mete(padre, nodo, De::Suelto, Some(datos)); self.toca(padre); h }

    fn nace(&mut self, nodo: &Rc<Nodo>, padre: Option<Id>, de: De, datos: Option<V>) -> Id {
        let junto = if self.controles.is_empty() { None } else { self.controles.get(&nodo.tipo).map(|c| { let mut n = (**nodo).clone(); n.atrs.extend(c.atrs.iter().filter(|a| nodo.atr(a.0).is_none()).cloned()); n.hijos = c.hijos.clone(); Rc::new(n) }) }; let nodo = junto.as_ref().unwrap_or(nodo);
        let id = match self.libres.pop() { Some(i) => i, None => { self.elems.push(None); Id(self.elems.len() as u32 - 1) } };
        let (dueno, ambito) = match de { De::Suelto => (None, None), De::Control(c, t) => (Some(c), Some((c, t))), De::Dato(c, t) => (None, Some((c, t))), De::Raiz(t) => (None, Some((id, t))) };
        let locales = if let Some(Atr::Nodos(r)) = nodo.atr(self.n.resources) { let r = r.clone(); if padre.is_none() { let mut t = std::mem::take(&mut self.todos); self.anota(&r, &mut t); self.todos = t; None } else { let mut d = Dicc::default(); self.anota(&r, &mut d); self.locales += 1; Some(Rc::new(d)) } } else { None };
        self.elems[id.0 as usize] = Some(Elem { nodo: nodo.clone(), abarca: Default::default(), dentro: Cell::new(0), padre, hijos: vec![], dueno, datos, estado: Estado::default(), puesto: vec![], plantilla: None, ambito, locales, visto: V::Nada, cache: Default::default(), mirado: Cell::new(0), vigias: vec![], animado: vec![], pintada: Cell::new(None), virt: None, reglas: Default::default(), escala: Cell::new((1.0, 0.0, 0.0)), medido: Cell::new(0), colocado: Cell::new(0), pintado: Cell::new(0) });
        if self.es(id, "Popup") { self.popups.push(id); } if nodo.atr(self.n.loaded).is_some() || nodo.atr(self.n.sees).is_some() { self.nacidos.push(id); } if nodo.atr(self.n.sizes).is_some() { self.medidos.push((id, (0.0, 0.0))); }
        self.monta(id); self.apunta_vigias(id); self.apunta_suave(id);
        id
    }
    // de dónde son los que van escritos dentro de este elemento: de donde él
    fn como(&self, id: Id) -> De { let e = self.e(id); match (&e.ambito, e.dueno) { (Some((c, t)), Some(_)) => De::Control(*c, t.clone()), (Some((c, t)), None) => De::Dato(*c, t.clone()), _ => De::Suelto } }
    fn mete(&mut self, id: Id, nodo: &Rc<Nodo>, de: De, datos: Option<V>) -> Id { let h = self.nace(nodo, Some(id), de, datos); self.uno(id).hijos.push(h); h }

    pub(crate) fn quita_suelto(&mut self, id: Id) { for h in std::mem::take(&mut self.uno(id).hijos) { self.quita_suelto(h); } if let Some(v) = self.uno(id).virt.take() { for h in v.sueltas() { self.quita_suelto(h); } } if self.e(id).locales.is_some() { self.locales -= 1; } self.elems[id.0 as usize] = None; self.libres.push(id); self.quitados.push(id); }
    pub fn quita(&mut self, id: Id) { if let Some(p) = self.e(id).padre { self.uno(p).hijos.retain(|h| *h != id); self.toca(p); } self.quita_suelto(id); }

    /// Crea lo de dentro de un `Popup`, la primera vez que se abre.
    pub(crate) fn llena_popup(&mut self, id: Id) { if !self.e(id).hijos.is_empty() { return; } let (nodo, de) = (self.e(id).nodo.clone(), self.como(id)); if let Some(x) = nodo.hijos.first() { self.mete(id, x, de, None); } }
    pub fn vacia(&mut self, id: Id) { for h in std::mem::take(&mut self.uno(id).hijos) { self.quita_suelto(h); } }
    pub(crate) fn repasa_ya(&mut self, id: Id) { self.toca(id); self.repasa(id); }
    pub fn quita_puesto(&mut self, id: Id, p: Nombre) { self.uno(id).puesto.retain(|x| x.0 != p); }
    /// El `{Binding …}` de una propiedad: el suyo o el de su estilo.
    pub(crate) fn enlace_de(&self, id: Id, p: &str) -> Option<Rc<crate::xaml::Extension>> {
        let k = self.nombres.busca(p)?; let ext = |a: &Atr| match a { Atr::Ext(x) if &*x.nombre == "Binding" => Some(x.clone()), _ => None }; if let Some(a) = self.e(id).nodo.atr(k) { return ext(a); }
        let mut q = self.con_estilo(id).map(|x| &x.1); while let Some(r) = q { if let Some(x) = r.pone.iter().rev().find(|x| x.0 == k && x.1.is_none()) { return ext(&x.2); } q = r.base.as_ref(); } None
    }
    pub(crate) fn evento_del_estilo(&self, id: Id, que: &str) -> Option<Rc<str>> { let mut q = self.con_estilo(id).map(|x| &x.1); while let Some(r) = q { if let Some(x) = r.eventos.iter().find(|x| &*x.0 == que) { return Some(x.1.clone()); } q = r.base.as_ref(); } None }

    /// Crea lo que va dentro: su plantilla, su contenido o sus hijos del XAML.
    fn monta(&mut self, id: Id) {
        for h in std::mem::take(&mut self.uno(id).hijos) { self.quita(h); }
        let nodo = self.e(id).nodo.clone();
        self.uno(id).plantilla = None;
        if let V::Nodo(p) = self.valor(id, self.n.template) {
            self.uno(id).plantilla = Some(p.clone());
            if let Some(raiz) = p.hijos.first() { self.mete(id, raiz, De::Control(id, p.clone()), None); }
            return;
        }
        match self.nombres.texto(nodo.tipo) {
            "ContentPresenter" | "ScrollContentPresenter" => if let Some(d) = self.ensena_de(id) {
                // el hueco donde se escribe en una caja de texto
                let caja = self.e(d).dueno.filter(|c| (self.es(*c, "TextBox") || self.es(*c, "PasswordBox")) && matches!(self.e(d).nodo.atr(self.n.name), Some(Atr::Texto(t)) if &**t == "PART_ContentHost"));
                if let Some(c) = caja { let t = self.e(c).plantilla.clone().unwrap(); let x = Nodo { tipo: self.n.text_view, atrs: vec![], hijos: vec![], texto: None, linea: 0 }; self.mete(id, &x.into(), De::Control(c, t), None); } else { self.contenido(id, d); }
            },
            "ContentControl" => self.contenido(id, id),
            "ItemsPresenter" => self.lista(id),
            // las ventanitas se crean al abrirlas
            "Popup" | "ContextMenu" | "ToolTip" => {}
            "Track" => { let de = self.como(id); /* el tirador, encima de la barra */ for k in [self.n.decrease, self.n.increase, self.n.thumb] { if let Some(Atr::Nodos(v)) = nodo.atr(k) { if let Some(x) = v.first() { self.mete(id, x, de.clone(), None); } } } }
            _ => { let de = self.como(id); for x in &nodo.hijos { self.mete(id, x, de.clone(), None); }
                // el panel de un menú, escrito en su plantilla
                if let (Some(d), true) = (self.e(id).dueno, self.nombres.busca("IsItemsHost").is_some_and(|n| nodo.atr(n).is_some())) { let l = self.valor(d, self.n.items_source); self.llena(d, id, l); } }
        }
    }

    // de quién saca lo que enseña un `ContentPresenter`: de sí mismo si lleva su `Content`, y si no de su control
    fn ensena_de(&self, id: Id) -> Option<Id> { let e = self.e(id); if e.nodo.atr(self.n.content).is_some() { Some(id) } else { e.dueno } }
    // qué enseña un control: sus elementos del XAML (nada que devolver) o un valor
    fn que_ensena(&self, id: Id, de: Id) -> V {
        if let Some(h) = self.cabecera(id) { return self.valor(de, h); } let n = &self.e(de).nodo; if !n.hijos.is_empty() { return V::Nada; } match self.valor(de, self.n.content) { V::Nada => n.texto.clone().map_or(V::Nada, V::Txt), v => v } }

    // `ContentSource="Header"`: la cabecera de una carpeta o de un menú
    fn cabecera(&self, id: Id) -> Option<Nombre> { match self.e(id).nodo.atr(self.nombres.busca("ContentSource")?) { Some(Atr::Texto(t)) => self.nombres.busca(t), _ => None } }

    // lo que enseña un ContentPresenter: elementos del XAML, un dato con su plantilla, o texto
    fn contenido(&mut self, id: Id, de: Id) {
        let nodo = self.e(de).nodo.clone(); let v = self.que_ensena(id, de); let cab = self.cabecera(id); self.uno(id).visto = v.clone();
        if cab.is_none() && !nodo.hijos.is_empty() { let d = self.como(de); for x in &nodo.hijos { self.mete(id, x, d.clone(), None); } return; }
        let plantilla = self.plantilla_para(id, de, &v);
        match (plantilla, v) {
            (_, V::Nada) => {}
            (Some(p), v) => { if let Some(r) = p.hijos.first().cloned() { self.mete(id, &r, De::Raiz(p), Some(v)); } }
            (None, V::Nodo(x)) => { let d = self.como(de); self.mete(id, &x, d, None); }
            (None, v) => { let x = Nodo { tipo: self.n.text_block, atrs: vec![(self.n.text, Atr::Texto(v.texto()))], hijos: vec![], texto: None, linea: 0 }; self.mete(id, &x.into(), De::Suelto, None); }
        }
    }
    fn plantilla_para(&self, id: Id, de: Id, v: &V) -> Option<Rc<Nodo>> { match if self.cabecera(id).is_some() { self.nombres.busca("HeaderTemplate").map_or(V::Nada, |n| self.valor(de, n)) } else { self.valor(de, self.n.content_template) } { V::Nodo(p) => Some(p), _ => self.de_dato(id, v) } }
    pub(crate) fn de_dato(&self, id: Id, v: &V) -> Option<Rc<Nodo>> { let V::Modelo(m) = v else { return None }; self.en_recursos(id, |d| d.por_dato.get(m.tipo()).cloned()) }

    fn llena(&mut self, c: Id, panel: Id, l: V) { if let V::Lista(l) = l { for i in 0..l.cuantos() { let v = l.elemento(i); self.pon_fila(c, panel, v); } } }
    // el panel de una lista. Los paneles que solo crean lo que se ve los llena el que coloca
    fn lista(&mut self, id: Id) {
        let Some(c) = self.e(id).dueno else { return }; let l = self.que_lista(c); self.uno(id).visto = l.clone(); if matches!(l, V::Nada) && self.es(c, "TreeViewItem") { return; }
        let (nodo, de) = match self.valor(c, self.n.items_panel) { V::Nodo(p) if !p.hijos.is_empty() => (p.hijos[0].clone(), De::Control(c, p)), _ => (Rc::new(Nodo { tipo: if self.es(c, "ListView") { self.nombres.de("VirtualizingStackPanel") } else { self.n.stack }, atrs: vec![], hijos: vec![], texto: None, linea: 0 }), De::Suelto) };
        let panel = self.mete(id, &nodo, de, None);
        if matches!(self.nombres.texto(nodo.tipo), "RowsPanel" | "VirtualizingStackPanel") { self.prepara_virtual(panel, l); return; }
        self.llena(c, panel, l);
    }

    pub(crate) fn mete_suelto(&mut self, panel: Id, n: &Rc<Nodo>, v: V) -> Id { self.mete(panel, n, De::Suelto, Some(v)) }
    pub(crate) fn mete_dato(&mut self, panel: Id, p: Rc<Nodo>, v: V) -> Option<Id> { let r = p.hijos.first()?.clone(); Some(self.mete(panel, &r, De::Raiz(p), Some(v))) }

    /// Los datos han cambiado: rehace lo que se creó con otra plantilla. Los valores no hace falta tocarlos.
    pub fn repasa(&mut self, id: Id) {
        let ahora = if let V::Nodo(p) = self.valor(id, self.n.template) { Some(p) } else { None };
        let igual = match (&ahora, &self.e(id).plantilla) { (Some(a), Some(b)) => Rc::ptr_eq(a, b), (None, None) => true, _ => false };
        let e = self.e(id); let igual = igual && match (self.nombres.texto(e.nodo.tipo), self.ensena_de(id)) { ("ItemsPresenter", Some(d)) => e.visto == self.que_lista(d), ("ContentPresenter" | "ScrollContentPresenter", Some(d)) => e.visto == self.que_ensena(id, d), ("ContentControl", _) if ahora.is_none() => e.visto == self.que_ensena(id, id), _ => true };
        if !igual {
            // una lista virtual se queda con sus filas y solo cambia de datos
            if let (true, Some(d), Some(p)) = (self.es(id, "ItemsPresenter"), self.e(id).dueno, self.e(id).hijos.first().copied()) { if self.e(p).virt.is_some() { let l = self.que_lista(d); self.uno(id).visto = l.clone(); self.prepara_virtual(p, l); return; } }
            // el mismo dibujo con otro dato (una fila reciclada): se queda y solo cambia lo que enseña
            if let (true, Some(d), [h]) = (matches!(self.nombres.texto(self.e(id).nodo.tipo), "ContentPresenter" | "ScrollContentPresenter"), self.ensena_de(id), &self.e(id).hijos[..]) { let h = *h; let v = self.que_ensena(id, d);
                if let (V::Modelo(_) | V::Lista(_), Some(p)) = (&v, self.plantilla_para(id, d, &v)) { if matches!((&self.e(h).ambito, self.e(h).dueno), (Some((_, t)), None) if Rc::ptr_eq(t, &p)) { self.uno(id).visto = v.clone(); self.uno(h).datos = Some(v); self.toca(h); self.repasa(h); return; } } }
            self.toca(id); self.monta(id); return;
        }
        for h in self.e(id).hijos.clone() { self.repasa(h); }
    }

    // ---------- valores ----------

    pub fn estilo(&self, id: Id) -> Option<Rc<Nodo>> { self.con_estilo(id).map(|x| x.0.clone()) }
    // solo cambia si el programa pone otro (`pon`)
    fn con_estilo(&self, id: Id) -> Option<&(Rc<Nodo>, Rc<Reglas>)> {
        self.e(id).reglas.get_or_init(|| { let nodo = &self.e(id).nodo;
            let puesto = self.e(id).puesto.iter().find(|x| x.0 == self.n.style).map(|x| x.1.clone()); let s = if let Some(V::Nodo(s)) = puesto { Some(s) } else { match nodo.atr(self.n.style) { Some(a) => if let V::Nodo(s) = self.interpreta(id, a) { Some(s) } else { None }, None => self.en_recursos(id, |d| d.por_tipo.get(&nodo.tipo).cloned()) } }?; let r = self.reglas_de(id, &s); Some((s, r)) }).as_ref()
    }
    fn reglas_de(&self, id: Id, s: &Rc<Nodo>) -> Rc<Reglas> {
        if let Some(r) = self.compiladas.borrow().get(&Rc::as_ptr(s)) { return r.1.clone(); }
        let lee = |n: &Nodo, m: &mut u128| { let mut v: Vec<Pone> = vec![]; for x in n.hijos.iter().filter(|x| x.tipo == self.n.setter) {
            let para = if let Some(Atr::Texto(t)) = x.atr(self.n.target) { Some(t.clone()) } else { None }; let (Some(Atr::Texto(q)), Some(a)) = (x.atr(self.n.property), x.atr(self.n.value)) else { continue };
            // `ToggleButton.IsChecked` y `IsChecked` son la misma; `TextElement.Foreground`, no
            for k in [Some(&**q), q.rsplit_once('.').filter(|p| !p.0.starts_with("TextElement")).map(|p| p.1)].into_iter().flatten() { if let Some(k) = self.nombres.busca(k) { *m |= bit(k); v.push((k, para.clone(), a.clone())); } }
        } v };
        let mut m = 0; let pone = lee(s, &mut m); let mut si = vec![]; for k in [self.n.triggers, self.n.st_triggers, self.n.ct_triggers, self.n.dt_triggers] { if let Some(Atr::Nodos(ts)) = s.atr(k) { for t in ts.iter() { let v = lee(t, &mut m); if !v.is_empty() { si.push((t.clone(), v)); } } } }
        let base = self.base_estilo(id, s).map(|b| self.reglas_de(id, &b)); if let Some(b) = &base { m |= b.mascara; }
        let texto = |x: &Nodo, k: &str| match self.nombres.busca(k).and_then(|k| x.atr(k)) { Some(Atr::Texto(t)) => Some(t.clone()), _ => None }; let eventos = s.hijos.iter().filter(|x| self.nombres.texto(x.tipo) == "EventSetter").filter_map(|x| Some((texto(x, "Event")?, texto(x, "Handler")?))).collect();
        let r = Rc::new(Reglas { pone, si, base, mascara: m, eventos }); self.compiladas.borrow_mut().insert(Rc::as_ptr(s), (s.clone(), r.clone())); r
    }

    /// El valor de una propiedad, en el orden de WPF.
    pub fn valor(&self, id: Id, p: Nombre) -> V { self.busca(id, p).unwrap_or(V::Nada) }

    pub fn busca(&self, id: Id, p: Nombre) -> Option<V> {
        let ahora = self.version.get();
        { let mut c = self.e(id).cache.borrow_mut(); if c.0 != ahora { c.0 = ahora; c.1.clear(); } else if let Some(x) = c.1.iter().find(|x| x.0 == p) { return x.1.clone(); } }
        let v = self.calcula(id, p); self.e(id).cache.borrow_mut().1.push((p, v.clone())); v
    }
    fn calcula(&self, id: Id, p: Nombre) -> Option<V> {
        let e = self.e(id);
        if let Some((_, v)) = e.animado.iter().find(|x| matches!(x.0, Canal::Prop(q) if q == p)) { return Some(V::Num(*v)); }
        if let Some((_, v)) = e.puesto.iter().find(|x| x.0 == p) { return Some(v.clone()); }
        if p == self.n.visibility || p == self.n.width { if let Some(Atr::Texto(k)) = e.nodo.atr(self.n.col_key) {
            let c = &self.columnas; if &**k == "extra" { if p == self.n.width && !self.es(id, "Thumb") { if let Some(i) = c.cual(k) { return Some(V::Num(c.cols[i - 1].ancho)); } } } else if p == self.n.visibility && !(if &**k == "number" { c.numero } else { c.cual(k).is_none_or(|i| c.cols[i - 1].ve) }) { return Some("Collapsed".into()); }
        } }
        let b = bit(p);
        // de la plantilla del control: su disparador manda sobre lo escrito en ella
        if let Some((c, t)) = &e.ambito { let r = self.reglas_de(*c, t); if r.mascara & b != 0 { if let Some(Atr::Texto(yo)) = e.nodo.atr(self.n.name) { if let Some(v) = self.disparadores(*c, &r, p, Some(yo)) { return Some(v); } } } }
        if let Some(a) = e.nodo.atr(p) { let v = self.interpreta(id, a); // un enlace a algo vacío no deja paso al estilo: pone el valor de fábrica
            if !matches!(v, V::Nada) || matches!(a, Atr::Ext(x) if matches!(&*x.nombre, "x:Null" | "Binding")) { return Some(v); } }
        if p != self.n.style {
            let s = self.con_estilo(id).map(|x| &x.1).filter(|r| r.mascara & b != 0);
            let mut q = s; while let Some(r) = q { if let Some(v) = self.disparadores(id, r, p, None) { return Some(v); } q = r.base.as_ref(); }
            if let Some(t) = &e.plantilla { let r = self.reglas_de(id, t); if r.mascara & b != 0 { if let Some(v) = self.disparadores(id, &r, p, None) { return Some(v); } } }
            let mut q = s; while let Some(r) = q { if let Some(v) = self.puestos(id, &r.pone, p, None) { return Some(v); } q = r.base.as_ref(); }
        }
        if let Some(n) = self.base.por_tipo.get(&e.nodo.tipo) { let r = self.reglas_de(id, n); if r.mascara & b != 0 { if let Some(v) = self.puestos(id, &r.pone, p, None) { return Some(v); } } }
        // `TextElement.Foreground` en un panel es el `Foreground` que heredan los de dentro
        for (corta, larga) in [(self.n.foreground, self.n.te_foreground), (self.n.font_size, self.n.te_size), (self.n.font_family, self.n.te_family), (self.n.font_weight, self.n.te_weight)] { if p == corta { return self.busca(id, larga).or_else(|| self.busca(e.padre?, p)); } }
        None
    }
    pub(crate) fn base_de(&self, id: Id, s: &Nodo) -> Option<Rc<Nodo>> { self.base_estilo(id, s) }
    fn base_estilo(&self, id: Id, s: &Nodo) -> Option<Rc<Nodo>> { if let V::Nodo(b) = self.interpreta(id, s.atr(self.n.based)?) { Some(b) } else { None } }

    // los `Setter` de un estilo o disparador; gana el último
    fn puestos(&self, id: Id, s: &[Pone], p: Nombre, para: Option<&Rc<str>>) -> Option<V> { s.iter().rev().find(|x| x.0 == p && x.1.as_ref() == para).map(|x| self.interpreta(id, &x.2)) }
    fn disparadores(&self, id: Id, r: &Reglas, p: Nombre, para: Option<&Rc<str>>) -> Option<V> {
        // primero si pone esta propiedad (barato), y solo entonces si se cumple
        r.si.iter().rev().find_map(|(t, v)| { let x = v.iter().rev().find(|x| x.0 == p && x.1.as_ref() == para)?; self.cumple(id, t).then(|| self.interpreta(id, &x.2)) })
    }

    pub fn cumple(&self, id: Id, t: &Nodo) -> bool {
        if t.tipo == self.n.multi_trigger || t.tipo == self.n.multi_data_trigger { let Some(Atr::Nodos(c)) = t.atr(self.n.conditions) else { return false }; return c.iter().all(|c| self.cumple(id, c)); }
        let Some(quiero) = t.atr(self.n.value).map(|a| self.interpreta(id, a)) else { return false };
        if let Some(b) = t.atr(self.n.binding) { return self.interpreta(id, b) == quiero; }
        let Some(Atr::Texto(p)) = t.atr(self.n.property) else { return false };
        let de = match t.atr(self.n.source) { Some(Atr::Texto(s)) => self.con_nombre(id, s), _ => Some(id) };
        de.is_some_and(|d| self.estado(d, p) == quiero)
    }

    /// Propiedades que no están en el XAML sino en cómo está el elemento.
    pub fn estado(&self, id: Id, p: &str) -> V {
        let (e, p) = (self.e(id).estado, p.rsplit('.').next().unwrap_or(p));
        let b = match p { "IsMouseOver" => e.encima, "IsPressed" => e.pulsado, "IsKeyboardFocused" | "IsFocused" | "IsKeyboardFocusWithin" => e.foco, "IsDragging" | "IsMouseCaptured" => e.arrastrando, "IsSelected" => return self.nombres.busca(p).and_then(|n| self.busca(id, n)).filter(|v| !matches!(v, V::Nada)).unwrap_or(V::Si(e.elegido)), "IsExpanded" => return self.nombres.busca(p).and_then(|n| self.busca(id, n)).filter(|v| !matches!(v, V::Nada)).unwrap_or(V::Si(e.abierto)),
            "HasItems" => !self.e(id).nodo.hijos.is_empty() || matches!(self.valor(id, self.n.items_source), V::Lista(l) if l.cuantos() > 0), "IsHighlighted" => e.encima || e.foco || e.abierto, "IsSubmenuOpen" => e.abierto,
            "IsChecked" => match self.nombres.busca(p).and_then(|n| self.busca(id, n)) { Some(v) => v.si(), None => e.marcado }, "IsEnabled" => self.activo(id), "IsVisible" => self.visible(id), "Enabled" => self.animaciones, _ => return self.nombres.busca(p).map_or(V::Nada, |n| self.valor(id, n)) };
        V::Si(b)
    }
    pub fn activo(&self, id: Id) -> bool { let mut a = Some(id); while let Some(i) = a { if let Some(v) = self.busca(i, self.n.is_enabled) { if !matches!(v, V::Nada) && !v.si() { return false; } } a = self.e(i).padre; } true }
    pub fn visible(&self, id: Id) -> bool { let mut a = Some(id); while let Some(i) = a { if !matches!(&*self.valor(i, self.n.visibility).texto(), "" | "Visible") { return false; } a = self.e(i).padre; } true }

    /// Lo que hay delante de todo, si ahora se ve.
    pub(crate) fn tapando(&self) -> Option<Id> { self.delante.filter(|d| self.vale(*d) && self.visible(*d)) }
    pub(crate) fn dentro(&self, id: Id, de: Id) -> bool { let mut a = Some(id); while let Some(i) = a { if i == de { return true; } a = self.e(i).padre; } false }

    /// Busca por `x:Name`: dentro de su plantilla si la tiene, y si no, en la suya y hacia fuera.
    pub fn con_nombre(&self, id: Id, nombre: &str) -> Option<Id> {
        if self.e(id).plantilla.is_some() { if let Some(x) = self.en_ambito(id, Some(id), nombre) { return Some(x); } }
        let mut i = id;
        loop {
            let e = self.e(i); let c = e.ambito.as_ref().map(|a| a.0);
            let raiz = c.unwrap_or_else(|| { let mut r = i; while let Some(p) = self.e(r).padre { r = p; } r });
            if let Some(x) = self.en_ambito(raiz, c, nombre) { return Some(x); }
            i = if e.dueno.is_some() { c? } else { self.e(c?).padre? };
        }
    }
    fn en_ambito(&self, raiz: Id, c: Option<Id>, nombre: &str) -> Option<Id> {
        let mut pend = vec![raiz];
        while let Some(i) = pend.pop() { let e = self.e(i); if e.ambito.as_ref().map(|a| a.0) == c && matches!(e.nodo.atr(self.n.name), Some(Atr::Texto(t)) if &**t == nombre) { return Some(i); } pend.extend(e.hijos.iter().rev()); }
        None
    }
    /// Lo pone el programa (no el diseño): una animación, dónde va un desplazable…
    pub fn pon(&mut self, id: Id, p: Nombre, v: V) { if self.e(id).puesto.iter().any(|x| x.0 == p && x.1 == v) { return; } let e = self.uno(id); match e.puesto.iter_mut().find(|x| x.0 == p) { Some(x) => x.1 = v, None => e.puesto.push((p, v)) } if p == self.n.style { self.uno(id).reglas = Default::default(); } self.toca(id); }

    pub fn datos(&self, id: Id) -> V {
        let mut a = Some(id);
        while let Some(i) = a { let e = self.e(i); if let Some(v) = &e.datos { return v.clone(); }
            if let Some(Atr::Ext(x)) = e.nodo.atr(self.n.datacontext) { return match e.padre { Some(p) => self.enlace(p, x), None => V::Nada }; } a = e.padre; }
        V::Nada
    }

    pub fn interpreta(&self, id: Id, a: &Atr) -> V {
        match a {
            Atr::Texto(t) => V::Txt(t.clone()),
            Atr::Nodos(v) => match v.first() { Some(n) if &*self.nombres.texto(n.tipo) == "Binding" => V::Nada, Some(n) => V::Nodo(n.clone()), None => V::Nada },
            Atr::Ext(x) => match &*x.nombre {
                "StaticResource" | "DynamicResource" => match x.principal("ResourceKey") { Some(Atr::Texto(k)) => self.recurso(id, k), Some(Atr::Ext(t)) => match t.principal("TypeName") { Some(Atr::Texto(t)) => self.nombres.busca(t).and_then(|n| self.en_recursos(id, |d| d.por_tipo.get(&n).cloned())).map_or(V::Nada, V::Nodo), _ => V::Nada }, _ => V::Nada },
                "TemplateBinding" => match (self.e(id).dueno, x.principal("Property")) { (Some(d), Some(Atr::Texto(p))) => self.estado(d, p), _ => V::Nada },
                "Binding" => self.enlace(id, x),
                _ => V::Nada,
            },
        }
    }

    pub fn recurso(&self, id: Id, k: &str) -> V {
        let Some(n) = self.en_recursos(id, |d| d.claves.get(k).cloned()) else { return V::Nada };
        // `<sys:Boolean x:Key="True">True</…>`, `<FontFamily …>Segoe UI</…>`: valen por su texto
        match &n.texto { Some(t) if n.hijos.is_empty() => V::Txt(t.clone()), _ => V::Nodo(n.clone()) }
    }

    fn enlace(&self, id: Id, x: &Extension) -> V {
        let ruta = match x.principal("Path") { Some(Atr::Texto(t)) => &**t, _ => "" };
        let mut v = match (x.clave("ElementName"), x.clave("RelativeSource")) {
            (Some(Atr::Texto(n)), _) => self.con_nombre(id, n).map_or(V::Nada, |e| self.de_elemento(e, ruta)),
            (_, Some(Atr::Ext(r))) => {
                let modo = match r.principal("Mode") { Some(Atr::Texto(t)) => &**t, _ => "FindAncestor" };
                let de = match modo { "Self" => Some(id), "TemplatedParent" => self.e(id).dueno, _ => { let t = r.clave("AncestorType").map(|a| match a { Atr::Texto(t) => t.clone(), Atr::Ext(e) => match e.principal("TypeName") { Some(Atr::Texto(t)) => t.clone(), _ => "".into() }, _ => "".into() }).unwrap_or_default(); let t = t.rsplit(':').next().unwrap_or("").to_owned(); let mut a = self.e(id).padre; while let Some(i) = a { let sube = self.e(i).padre; if self.es(i, &t) || (sube.is_none() && t == "Window") { break; } a = sube; } a } };
                de.map_or(V::Nada, |e| self.de_elemento(e, ruta))
            }
            _ => sigue(self.datos(id), ruta),
        };
        if matches!(v, V::Nada) { if let Some(Atr::Texto(t)) = x.clave("FallbackValue").or(x.clave("TargetNullValue")) { return V::Txt(t.clone()); } }
        if let Some(Atr::Ext(c)) = x.clave("Converter") { if let Some(Atr::Texto(c)) = c.principal("ResourceKey") {
            if &**c == "TreeIndent" { let mut n = 0; let mut a = self.e(id).dueno.and_then(|d| self.e(d).padre); while let Some(i) = a { if self.es(i, "TreeViewItem") { n += 1; } else if self.es(i, "TreeView") { break; } a = self.e(i).padre; } return V::Txt(format!("{},0,0,0", n * 14).into()); } v = convierte(c, v, match x.clave("ConverterParameter") { Some(Atr::Texto(t)) => t, _ => "" }); } }
        if let Some(Atr::Texto(f)) = x.clave("StringFormat") { v = V::Txt(formatea(f, &v).into()); }
        v
    }
    fn de_elemento(&self, e: Id, ruta: &str) -> V { match ruta.split_once('.') { _ if ruta.is_empty() => V::Nada, Some(("DataContext", r)) => sigue(self.datos(e), r), _ if ruta == "DataContext" => self.datos(e), _ => self.estado(e, ruta) } }
}

/// `{0}` tal cual; `{0:0}` y `{0:0.0}`, con esos decimales.
fn formatea(f: &str, v: &V) -> String {
    let Some((antes, resto)) = f.split_once("{0:") else { return f.replace("{0}", &v.texto()) };
    let (Some((forma, despues)), Some(n)) = (resto.split_once('}'), v.num()) else { return f.into() };
    format!("{antes}{n:.*}{despues}", forma.split_once('.').map_or(0, |d| d.1.len()))
}

/// `Player.Current.Title`, `NavShown[inicio]`
pub fn sigue(mut v: V, ruta: &str) -> V {
    for p in ruta.split(['.', '[', ']']).filter(|p| !p.is_empty()) {
        v = match &v { V::Modelo(m) => m.dame(p), V::Lista(l) if p == "Count" => V::Num(l.cuantos() as f64), V::Txt(t) if p == "Length" => V::Num(t.encode_utf16().count() as f64), _ => return V::Nada };
    }
    v
}

fn convierte(c: &str, v: V, par: &str) -> V {
    let ver = |b: bool| V::from(if b { "Visible" } else { "Collapsed" });
    match c { "Grayscale" => if v.vacio() { V::Nada } else { V::Txt(format!("gris:{}", v.texto()).into()) }, "BoolVis" => ver(v.si()), "InvBoolVis" => ver(!v.si()), "NullVis" => ver(v.vacio() == par.eq_ignore_ascii_case("invert")), "Eq" => V::Si(v.texto().eq_ignore_ascii_case(par)), "EqVis" => ver(v.texto().eq_ignore_ascii_case(par)), "HeartGlyph" => V::from(if v.si() { "\u{EB52}" } else { "\u{EB51}" }), _ => v }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xaml::leer;
    struct M(HashMap<&'static str, V>, &'static str);
    impl Modelo for M { fn dame(&self, p: &str) -> V { self.0.get(p).cloned().unwrap_or_default() } fn tipo(&self) -> &str { self.1 } }
    struct L(Vec<V>); impl Lista for L { fn cuantos(&self) -> usize { self.0.len() } fn elemento(&self, i: usize) -> V { self.0[i].clone() } }
    fn m(t: &'static str, v: &[(&'static str, V)]) -> V { V::Modelo(Rc::new(M(v.iter().cloned().collect(), t))) }
    const TEMA: &str = r##"<ResourceDictionary xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml">
      <Boolean x:Key="True">True</Boolean><SolidColorBrush x:Key="Encima" Color="#111111"/>
      <Style x:Key="Base" TargetType="Button"><Setter Property="FontSize" Value="14"/><Setter Property="Height" Value="30"/></Style>
      <Style x:Key="Boton" TargetType="Button" BasedOn="{StaticResource Base}"><Setter Property="Height" Value="40"/><Setter Property="Template"><Setter.Value><ControlTemplate TargetType="Button">
        <Border x:Name="Bd" Background="Transparent" Height="{TemplateBinding Height}"><ContentPresenter/></Border>
        <ControlTemplate.Triggers><Trigger Property="IsMouseOver" Value="True"><Setter TargetName="Bd" Property="Background" Value="{DynamicResource Encima}"/></Trigger>
        <Trigger Property="Tag" Value="{StaticResource True}"><Setter Property="FontWeight" Value="SemiBold"/></Trigger></ControlTemplate.Triggers></ControlTemplate></Setter.Value></Setter></Style>
      <DataTemplate DataType="{x:Type vm:Disco}"><TextBlock x:Name="T" Text="{Binding Nombre}"/></DataTemplate></ResourceDictionary>"##;
    fn monta(x: &str, d: V) -> (Arbol, Id) { let mut a = Arbol::nuevo(); let t = leer(TEMA, &mut a.nombres).unwrap(); a.carga_recursos(&t); let n = Rc::new(leer(&x.replacen('>', " xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'>", 1), &mut a.nombres).unwrap()); let i = a.crea(&n, None, Some(d)); (a, i) }
    fn v(a: &mut Arbol, i: Id, p: &str) -> String { let n = a.nombres.de(p); a.valor(i, n).texto().to_string() }

    #[test]
    fn estilo_plantilla_y_disparadores() {
        let (mut a, r) = monta("<StackPanel FontSize='11'><Button x:Name='B' Style='{StaticResource Boton}' Tag='{Binding Aqui}'><TextBlock Text='{Binding Uno.Dos, FallbackValue=nada}'/></Button></StackPanel>", m("", &[("Aqui", V::Si(true)), ("Uno", m("", &[("Dos", "hola".into())]))]));
        let b = a.con_nombre(r, "B").unwrap(); let bd = a.con_nombre(b, "Bd").unwrap(); let t = a.e(a.e(bd).hijos[0]).hijos[0];
        assert_eq!((&*v(&mut a, b, "Height"), &*v(&mut a, b, "FontSize"), &*v(&mut a, bd, "Height")), ("40", "14", "40"));
        assert_eq!((&*v(&mut a, t, "Text"), &*v(&mut a, t, "FontSize"), &*v(&mut a, t, "FontWeight")), ("hola", "14", "SemiBold"));
        assert_eq!(v(&mut a, bd, "Background"), "Transparent");
        a.m(b).estado.encima = true; let f = a.nombres.de("Background"); assert!(matches!(a.valor(bd, f), V::Nodo(_)));
    }
    #[test]
    fn listas_convertidores_y_limpieza() {
        let discos = V::Lista(Rc::new(L((0..3).map(|i| m("Disco", &[("Nombre", V::Num(i as f64))])).collect())));
        let (mut a, r) = monta("<Grid><ItemsControl x:Name='Li' ItemsSource='{Binding Discos}'/><Border x:Name='X' Visibility='{Binding Discos, Converter={StaticResource NullVis}, ConverterParameter=invert}'/><TextBlock x:Name='C' Text='{Binding Discos.Count, StringFormat={}{0} discos}'/></Grid>", m("", &[("Discos", discos)]));
        let l = a.con_nombre(r, "Li").unwrap(); let p = a.e(a.e(a.e(l).hijos[0]).hijos[0]).hijos[0]; assert_eq!(a.e(p).hijos.len(), 3); let antes = a.vivos();
        let f = a.fila(l, p, 2).unwrap(); assert_eq!(v(&mut a, f, "Text"), "2"); assert!(a.fila(l, p, 3).is_none());
        a.m(p).hijos.pop(); a.quita(f); assert_eq!(a.vivos(), antes);
        let (x, c) = (a.con_nombre(r, "X").unwrap(), a.con_nombre(r, "C").unwrap()); assert!(!a.visible(x)); assert_eq!(v(&mut a, c, "Text"), "3 discos");
    }
}
