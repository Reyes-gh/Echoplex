//! Ratón y teclado: quién está debajo, clics, arrastrar, listas, menús, ayudas y las cajas de texto. Los nombres de los avisos son los del diseño.
use crate::{arbol::{Arbol, Id, V}, globos::Clase, medir::Tam, ventana::Ventana, xaml::Atr};
use escribir::{Editor, Opciones};
use std::{collections::BTreeSet, rc::Rc};
use windows::Win32::{Foundation::*, UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*}};

/// Cómo está el ratón (o la tecla) cuando se avisa al programa.
#[derive(Clone, Copy, Default, Debug)]
pub struct Dedo { pub x: f32, pub y: f32, pub mayus: bool, pub ctrl: bool, pub alt: bool, pub clics: u32, /** `DragDelta` */ pub dx: f32, pub dy: f32, pub rueda: f32, pub tecla: u32, pub abajo: bool }
/// Lo que se hará a una hora.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cita { Submenu(usize, Option<Id>), Ayuda(Id), Repite(Id), Parpadeo, /** se acaba la foto de un elemento */ Quita(Id), /** un paso del desplazamiento suave */ Desliza, /** la que pidió el programa */ Programa(u32) }
#[derive(Clone, Copy, Debug)]
pub(crate) enum Arrastre { Tirador { id: Id, x: f32, y: f32 }, Barra { id: Id, vert: bool, en: f32, desde: f64 }, Desliza { id: Id }, Texto { id: Id }, Separa { id: Id, x: f32, ancho: f32 }, Repite, /** algo que se lleva de un sitio a otro */ Lleva { copia: bool, vale: bool } }
#[derive(Default)]
pub(crate) struct Clic { cuando: f64, x: f32, y: f32, n: u32 }
/// Cuánto baja una muesca de la rueda (`ScrollViewer`, tres líneas).
const MUESCA: f64 = 48.0;

impl Arbol {
    /// Quién atiende un aviso: lo escrito en el elemento o el `EventSetter` de su estilo.
    pub fn maneja(&self, id: Id, que: &str) -> Option<Rc<str>> {
        if let Some(Atr::Texto(t)) = self.nombres.busca(que).and_then(|n| self.e(id).nodo.atr(n)) { return Some(t.clone()); } self.evento_del_estilo(id, que)
    }
    fn propiedad(&self, id: Id, p: &str) -> V { self.nombres.busca(p).map_or(V::Nada, |n| self.valor(id, n)) }
    fn no(&self, id: Id, p: &str) -> bool { &*self.propiedad(id, p).texto() == "False" }
    fn baja_a_tipo(&self, id: Id, tipo: &str) -> Option<Id> { let mut p = vec![id]; while let Some(i) = p.pop() { if i != id && self.es(i, tipo) { return Some(i); } p.extend(self.e(i).hijos.iter().rev()); } None }
    pub fn sube_a(&self, id: Id, tipo: &str) -> Option<Id> { let mut a = Some(id); while let Some(i) = a { if self.es(i, tipo) { return Some(i); } a = self.e(i).padre; } None }
}

impl Ventana {
    fn tipo(&self, id: Id) -> &str { self.a.nombres.texto(self.a.e(id).nodo.tipo) }
    fn se_toca(&self, id: Id) -> bool {
        let hay = |p: &str| self.a.nombres.busca(p).is_some_and(|n| !matches!(self.a.valor(id, n), V::Nada));
        match self.tipo(id) { "TextBlock" | "Image" | "ScrollViewer" | "TextBoxView" | "Vinyl" | "EqualizerBars" => true, "Rectangle" | "Ellipse" | "Path" => hay("Fill") || hay("Stroke"), _ => hay("Background") }
    }
    /// Lo que hay debajo de ese punto, de fuera adentro.
    pub fn debajo(&self, x: f32, y: f32) -> Vec<Id> { self.debajo_de(self.raiz, x, y) }
    pub fn debajo_de(&self, raiz: Id, x: f32, y: f32) -> Vec<Id> {
        fn baja(v: &Ventana, id: Id, mut x: f32, mut y: f32, camino: &mut Vec<Id>) -> bool {
            let a = &v.a; if a.es(id, "Popup") || !matches!(&*a.valor(id, a.n.visibility).texto(), "" | "Visible") || a.no(id, "IsHitTestVisible") { return false; }
            let Some(c) = v.cajas.get(&id) else { return false }; if let Some(m) = a.gira(id, c.sitio) { let Some(q) = crate::efectos::al_reves(&m) else { return false }; (x, y) = (x * q.M11 + y * q.M21 + q.M31, x * q.M12 + y * q.M22 + q.M32); }
            let dentro = c.sitio.tiene(x, y); if c.corta.is_some_and(|r| !r.tiene(x, y)) || (!dentro && a.recorta(id)) { return false; }
            camino.push(id);
            // el último se pinta encima; los que tienen `ZIndex`, más
            let z = |h: &Id| a.nombres.busca("Panel.ZIndex").and_then(|n| a.e(*h).nodo.atr(n)).map_or(0, |x| a.interpreta(*h, x).num().unwrap_or(0.0) as i32); let hijos = &a.e(id).hijos;
            let hay = if hijos.iter().any(|h| z(h) != 0) { let mut o = hijos.clone(); o.sort_by_key(z); o.into_iter().rev().any(|h| baja(v, h, x, y, camino)) } else { hijos.iter().rev().any(|h| baja(v, *h, x, y, camino)) };
            if hay || (dentro && v.se_toca(id)) { return true; } camino.pop(); false
        }
        let mut c = vec![]; baja(self, raiz, x, y, &mut c); c
    }

    // ---------- avisos ----------

    /// Avisa al programa si el diseño dice quién atiende eso.
    pub fn avisa(&mut self, id: Id, que: &str) { let Some(m) = self.a.maneja(id, que) else { return }; if let Some(mut p) = self.programa.take() { p.evento(self, id, que, &m); self.programa = Some(p); } }
    /// De dentro afuera (o al revés, los `Preview…`) hasta que alguien diga `atendido`.
    fn burbuja(&mut self, que: &str) -> bool {
        self.atendido = false; let v = self.encima.clone(); if que.starts_with("Preview") { for id in v { if self.a.vale(id) { self.avisa(id, que); } if self.atendido { return true; } } } else { for id in v.into_iter().rev() { if self.a.vale(id) { self.avisa(id, que); } if self.atendido { return true; } } } false
    }

    // ---------- moverse ----------

    pub fn raton(&mut self, x: f32, y: f32) -> bool {
        self.dedo.x = x; self.dedo.y = y; if self.arrastra(x, y) { return true; }
        let ahora = if self.hay_menus() { vec![] } else { self.debajo(x, y) }; self.pasa_a(ahora)
    }
    /// Lo mismo, sobre una ventanita.
    pub fn raton_globo(&mut self, i: usize, x: f32, y: f32) -> bool {
        self.dedo.x = x; self.dedo.y = y; if self.arrastra(x, y) { return true; } let (raiz, clase) = (self.globos[i].raiz, self.globos[i].clase); let v = self.debajo_de(raiz, x, y); let algo = self.pasa_a(v);
        if clase == Clase::Menu { let de = self.encima.iter().rev().copied().find(|i| self.a.es(*i, "MenuItem")); if de != self.menu_en { self.menu_en = de; self.resalta(None); self.citas.retain(|c| !matches!(c.1, Cita::Submenu(..))); if de.is_some() { let t = self.ahora() + self.espera_menu; self.citas.push((t, Cita::Submenu(i, de))); } } } algo
    }
    fn pasa_a(&mut self, ahora: Vec<Id>) -> bool {
        if ahora == self.encima { let algo = self.burbuja("PreviewMouseMove") | self.burbuja("MouseMove"); return algo; } let antes = std::mem::replace(&mut self.encima, ahora.clone()); let mut algo = false;
        for id in antes.iter().filter(|i| !ahora.contains(i)) { if self.a.vale(*id) { algo |= self.a.cambia_estado(*id, "IsMouseOver", |e| e.encima = false); self.avisa(*id, "MouseLeave"); } }
        for id in ahora.iter().filter(|i| !antes.contains(i)) { if self.a.vale(*id) { algo |= self.a.cambia_estado(*id, "IsMouseOver", |e| e.encima = true); self.avisa(*id, "MouseEnter"); } }
        self.pide_ayuda(); algo | self.burbuja("PreviewMouseMove") | self.burbuja("MouseMove")
    }
    // la ayuda sale al rato de quedarse encima; si acaba de quitarse otra, enseguida
    fn pide_ayuda(&mut self) {
        let k = self.a.nombres.busca("ToolTip"); let de = k.and_then(|k| self.encima.iter().rev().copied().find(|i| self.a.vale(*i) && self.a.activo(*i) && !self.a.valor(*i, k).vacio())); if de == self.ayuda && de.is_some() { return; } self.citas.retain(|c| !matches!(c.1, Cita::Ayuda(_)));
        if self.ayuda.is_some() { self.cierra_ayuda(); } if let Some(d) = de { let t = self.ahora(); let espera = if t - self.ayuda_cerrada < 100.0 { 0.0 } else { self.a.propiedad(d, "ToolTipService.InitialShowDelay").num().unwrap_or(1000.0) }; self.citas.push((t + espera, Cita::Ayuda(d))); }
    }
    /// Lo que estaba apuntado para esta hora. Dice si hay que repintar.
    pub(crate) fn cumple_citas(&mut self) -> bool {
        let t = self.ahora() + 0.5; let mut algo = false; while let Some(i) = self.citas.iter().position(|c| c.0 <= t) { let (_, c) = self.citas.swap_remove(i); algo = true; match c {
            Cita::Desliza => self.sigue_deslizando(), Cita::Programa(n) => { self.con(|p, v| p.hora(v, n)); }
            Cita::Quita(d) => self.quita_foto(d),
            Cita::Ayuda(d) => if self.a.vale(d) { self.abre_ayuda(d); },
            Cita::Submenu(g, de) => self.submenu(g, de),
            Cita::Repite(id) => if self.a.vale(id) && matches!(self.arrastre, Some(Arrastre::Repite)) { if self.encima.contains(&id) { self.pagina(id); self.avisa(id, "Click"); } let t = self.ahora() + 33.0; self.citas.push((t, Cita::Repite(id))); },
            Cita::Parpadeo => if let Some(v) = self.foco.filter(|f| self.a.vale(*f)).and_then(|f| self.a.baja_a_tipo(f, "TextBoxView")) { self.a.repinta.push(v); self.cita_parpadeo(); },
        } } algo
    }
    fn cita_parpadeo(&mut self) { self.citas.retain(|c| c.1 != Cita::Parpadeo); let ahora = self.ahora(); if let Some(t) = self.foco.and_then(|f| self.editores.borrow_mut().get_mut(&f).and_then(|e| e.proximo_parpadeo(ahora as u64))) { self.citas.push((t as f64 + 1.0, Cita::Parpadeo)); } }

    // ---------- menús ----------

    // abre el de ese elemento y cierra los de sus hermanos
    fn submenu(&mut self, g: usize, de: Option<Id>) {
        let Some(raiz) = self.globos.get(g).map(|g| g.raiz) else { return }; let suyo = |v: &Ventana, x: Id| v.a.e(x).dueno.is_some_and(|d| Some(d) != de && v.a.cima(d) == raiz);
        while let Some(i) = self.globos.iter().position(|x| x.clase == Clase::Menu && self.a.vale(x.de) && self.a.es(x.de, "Popup") && suyo(self, x.de)) { self.cierra_globo(i); }
        if let Some(d) = de.filter(|d| self.a.vale(*d) && self.a.activo(*d) && self.a.estado(*d, "HasItems").si() && !self.a.e(*d).estado.abierto) { self.a.cambia_estado(d, "IsSubmenuOpen", |e| e.abierto = true); self.a.toca(d); }
    }
    fn resalta(&mut self, id: Option<Id>) { let antes = std::mem::replace(&mut self.resaltado, id); if antes == id { return; } if let Some(a) = antes.filter(|a| self.a.vale(*a)) { self.a.cambia_estado(a, "IsHighlighted", |e| e.foco = false); } if let Some(n) = id { self.a.cambia_estado(n, "IsHighlighted", |e| e.foco = true); } }
    fn elige_menu(&mut self, id: Id) {
        if !self.a.activo(id) { return; } if self.a.estado(id, "HasItems").si() { let r = self.a.cima(id); if let Some(g) = self.globos.iter().position(|g| g.raiz == r) { self.submenu(g, Some(id)); } return; }
        let d = self.a.datos(id); self.menu_en = None; self.resaltado = None; self.cierra_menus(); if let Some(mut p) = self.programa.take() { p.elegido(self, &d); self.programa = Some(p); }
    }
    fn tecla_menu(&mut self, vk: u32) -> bool {
        let Some(g) = self.globos.iter().rposition(|g| g.clase == Clase::Menu) else { return false }; let raiz = self.globos[g].raiz; let mut v = vec![]; let mut p = vec![raiz]; while let Some(i) = p.pop() { if self.a.es(i, "MenuItem") { if self.a.activo(i) && self.a.visible(i) { v.push(i); } } else { p.extend(self.a.e(i).hijos.iter().rev()); } }
        let en = self.resaltado.or(self.menu_en).and_then(|r| v.iter().position(|i| *i == r)); let n = v.len(); let de = self.globos[g].de;
        match VIRTUAL_KEY(vk as u16) {
            VK_DOWN if n > 0 => self.resalta(Some(v[en.map_or(0, |i| (i + 1) % n)])), VK_UP if n > 0 => self.resalta(Some(v[en.map_or(n - 1, |i| (i + n - 1) % n)])), VK_HOME if n > 0 => self.resalta(Some(v[0])), VK_END if n > 0 => self.resalta(Some(v[n - 1])),
            VK_RETURN | VK_SPACE => if let Some(i) = en { self.elige_menu(v[i]); }, VK_RIGHT => if let Some(i) = en { if self.a.estado(v[i], "HasItems").si() { self.submenu(g, Some(v[i])); } },
            VK_LEFT if self.a.es(de, "Popup") => { let d = self.a.e(de).dueno; self.cierra_globo(g); self.resalta(d); } VK_ESCAPE => { let d = self.a.e(de).dueno; self.cierra_globo(g); self.resalta(d); } _ => {}
        } true
    }

    // ---------- pulsar ----------

    // el control que recibe el clic: el de más adentro que sepa qué hacer con él
    fn pulsable(&self) -> Option<Id> { self.encima.iter().rev().copied().find(|i| matches!(self.tipo(*i), "Button" | "ToggleButton" | "RadioButton" | "CheckBox" | "RepeatButton" | "Thumb" | "MenuItem" | "ListViewItem" | "TreeViewItem" | "Slider" | "GridSplitter" | "TextBox" | "PasswordBox") && !(self.a.es(*i, "RepeatButton") || self.a.es(*i, "Thumb")) || (matches!(self.tipo(*i), "RepeatButton" | "Thumb") && !self.en_deslizador(*i))) }
    // las piezas de un `Slider` no cuentan: responde él entero
    fn en_deslizador(&self, id: Id) -> bool { self.a.e(id).dueno.is_some_and(|d| self.a.es(d, "Slider")) }
    fn cuenta_clics(&mut self) { let t = self.ahora(); let (dt, dx) = unsafe { (GetDoubleClickTime() as f64, GetSystemMetrics(SM_CXDOUBLECLK) as f32 / self.escala) }; let c = &mut self.clic; let (x, y) = (self.dedo.x, self.dedo.y); c.n = if t - c.cuando <= dt && (x - c.x).abs() <= dx && (y - c.y).abs() <= dx { c.n + 1 } else { 1 }; (c.cuando, c.x, c.y) = (t, x, y); self.dedo.clics = c.n; }

    pub fn boton(&mut self, abajo: bool) -> bool { if abajo { self.pulsa() } else { self.suelta_boton() } }
    fn pulsa(&mut self) -> bool {
        self.dedo.abajo = true; self.cuenta_clics(); if self.ayuda.is_some() { self.cierra_ayuda(); } self.citas.retain(|c| !matches!(c.1, Cita::Ayuda(_)));
        // fuera de lo abierto, el clic solo lo cierra
        if self.hay_menus() && self.encima.is_empty() { self.cierra_menus(); return true; }
        if self.burbuja("PreviewMouseDown") || self.burbuja("PreviewMouseLeftButtonDown") { return true; }
        let id = self.pulsable(); let caja = id.filter(|i| matches!(self.tipo(*i), "TextBox" | "PasswordBox"));
        if let Some(t) = caja { self.enfoca(Some(t)); let (x, y) = self.dentro_del_texto(t); let (n, m) = (self.dedo.clics, self.dedo.mayus); if let Some(e) = self.editores.borrow_mut().get_mut(&t) { e.raton_abajo(x, y, n, m); } self.arrastre = Some(Arrastre::Texto { id: t }); self.tras_escribir(t); return true; }
        if self.dedo.clics == 2 { for i in self.encima.clone().into_iter().rev() { if self.a.vale(i) { self.avisa(i, "MouseDoubleClick"); if self.atendido { return true; } } } }
        let Some(id) = id.filter(|i| self.a.activo(*i)) else { if self.foco.is_some_and(|f| self.a.vale(f) && !self.encima.contains(&f)) { self.enfoca(None); } return self.burbuja("MouseLeftButtonDown") | self.burbuja("MouseDown"); };
        if !self.a.no(id, "Focusable") && !matches!(self.tipo(id), "Thumb" | "RepeatButton" | "GridSplitter") { self.enfoca(Some(id)); } self.pulsado = Some(id); let (x, y) = (self.dedo.x, self.dedo.y);
        match self.tipo(id).to_owned().as_str() {
            "Slider" => { self.a.cambia_estado(id, "IsMouseCaptured", |e| e.arrastrando = true); self.arrastre = Some(Arrastre::Desliza { id }); self.desliza(id); return true; }
            "GridSplitter" => { let ancho = self.columna(id).map_or(0.0, |c| c.1); self.a.cambia_estado(id, "IsDragging", |e| e.arrastrando = true); self.arrastre = Some(Arrastre::Separa { id, x, ancho }); return true; }
            "Thumb" => {
                self.a.cambia_estado(id, "IsDragging", |e| e.arrastrando = true); let barra = self.a.e(id).dueno.filter(|d| self.a.es(*d, "ScrollBar"));
                self.arrastre = Some(match barra { Some(b) => { let vert = self.vertical(b); let c = self.a.e(b).dueno.unwrap_or(b); Arrastre::Barra { id: b, vert, en: if vert { y } else { x }, desde: self.bajado.get(&c).map_or(0.0, |v| if vert { v.1 } else { v.0 as f64 }) } } None => { let s = self.cajas.get(&id).map_or((0.0, 0.0), |c| (c.sitio.x, c.sitio.y)); Arrastre::Tirador { id, x: x - s.0, y: y - s.1 } } });
                if barra.is_none() { self.avisa(id, "DragStarted"); } return true;
            }
            "RepeatButton" => { self.a.cambia_estado(id, "IsPressed", |e| e.pulsado = true); self.pagina(id); self.avisa(id, "Click"); self.arrastre = Some(Arrastre::Repite); let t = self.ahora() + 500.0; self.citas.push((t, Cita::Repite(id))); return true; }
            "ListViewItem" => { let (c, m) = (self.dedo.ctrl, self.dedo.mayus); self.elige_fila(id, c, m, false); return self.burbuja("MouseLeftButtonDown") | true; }
            "TreeViewItem" => { self.escribe(id, "IsSelected", V::Si(true)); self.a.cambia_estado(id, "IsSelected", |e| e.elegido = true); return self.burbuja("MouseLeftButtonDown") | true; }
            _ => {}
        }
        self.a.cambia_estado(id, "IsPressed", |e| e.pulsado = true)
    }
    fn suelta_boton(&mut self) -> bool {
        self.dedo.abajo = false; let id = self.pulsado.take().filter(|i| self.a.vale(*i));
        if let Some(a) = self.arrastre.take() { match a {
            Arrastre::Desliza { id } | Arrastre::Separa { id, .. } => { if self.a.vale(id) { self.a.cambia_estado(id, "IsMouseCaptured", |e| e.arrastrando = false); if let Some(mut p) = self.programa.take() { p.suelto(self, id); self.programa = Some(p); } } }
            Arrastre::Tirador { id, .. } => if self.a.vale(id) { self.a.cambia_estado(id, "IsDragging", |e| e.arrastrando = false); self.avisa(id, "DragCompleted"); },
            Arrastre::Barra { .. } => if let Some(t) = id { self.a.cambia_estado(t, "IsDragging", |e| e.arrastrando = false); },
            Arrastre::Texto { id } => if let Some(e) = self.editores.borrow_mut().get_mut(&id) { e.raton_arriba(); }, Arrastre::Lleva { vale, .. } => self.suelta_lo_que_lleva(vale),
            Arrastre::Repite => { self.citas.retain(|c| !matches!(c.1, Cita::Repite(_))); if let Some(i) = id { self.a.cambia_estado(i, "IsPressed", |e| e.pulsado = false); } }
        } let (x, y) = (self.dedo.x, self.dedo.y); if self.globos.is_empty() { self.raton(x, y); } return true; }
        if self.burbuja("PreviewMouseLeftButtonUp") { if let Some(i) = id { self.a.cambia_estado(i, "IsPressed", |e| e.pulsado = false); } return true; }
        let Some(id) = id else { return self.burbuja("MouseLeftButtonUp") }; let algo = self.a.cambia_estado(id, "IsPressed", |e| e.pulsado = false); if self.pulsable() != Some(id) { return algo; } if self.ordena() { return true; }
        match self.tipo(id) { "MenuItem" => { self.elige_menu(id); return true; } "ListViewItem" | "TreeViewItem" => return self.burbuja("MouseLeftButtonUp") | algo, _ => {} } self.acciona(id); true
    }
    // `MouseBinding`: un texto que se pulsa por su cuenta (el artista o el álbum de una fila). Llega como `Orden` y su nombre
    fn ordena(&mut self) -> bool {
        let Some(k) = self.a.nombres.busca("InputBindings") else { return false }; let Some((id, x)) = self.encima.iter().rev().find_map(|i| match self.a.e(*i).nodo.atr(k) { Some(Atr::Nodos(v)) => v.first().cloned().map(|x| (*i, x)), _ => None }) else { return false };
        let Some(Atr::Ext(c)) = self.a.nombres.busca("Command").and_then(|n| x.atr(n)).cloned() else { return false }; let Some(Atr::Texto(t)) = c.principal("Member") else { return false }; let t = t.rsplit('.').next().unwrap_or("").to_owned(); self.con(|p, v| p.evento(v, id, "Orden", &t)); true
    }
    /// El clic de un botón: cambia lo que marque y avisa.
    pub fn acciona(&mut self, id: Id) {
        match self.tipo(id) {
            "ToggleButton" | "CheckBox" => { let ya = self.a.estado(id, "IsChecked").si(); self.marca(id, !ya); }
            "RadioButton" => if !self.a.estado(id, "IsChecked").si() { let g = self.a.propiedad(id, "GroupName").texto(); let padre = self.a.e(id).padre; let mut p = vec![self.a.cima(id)]; let mut otros = vec![]; while let Some(i) = p.pop() { let e = self.a.e(i); if i != id && self.a.es(i, "RadioButton") && self.a.propiedad(i, "GroupName").texto() == g && (!g.is_empty() || e.padre == padre) && self.a.estado(i, "IsChecked").si() { otros.push(i); } p.extend(&e.hijos); } for o in otros { self.marca(o, false); } self.marca(id, true); },
            _ => {}
        }
        if self.a.vale(id) { self.avisa(id, "Click"); }
    }
    fn marca(&mut self, id: Id, si: bool) { self.escribe(id, "IsChecked", V::Si(si)); if self.a.vale(id) { self.a.cambia_estado(id, "IsChecked", |e| e.marcado = si); /* lo que lo mira con `ElementName` está en otra rama */ if self.a.e(id).nodo.atr(self.a.n.name).is_some() { self.a.cambia(); } self.avisa(id, if si { "Checked" } else { "Unchecked" }); } }

    pub fn boton_derecho(&mut self, abajo: bool) -> bool {
        if abajo { if self.ayuda.is_some() { self.cierra_ayuda(); } if self.hay_menus() && self.encima.is_empty() { self.cierra_menus(); } if self.burbuja("PreviewMouseDown") || self.burbuja("MouseRightButtonDown") { return true; } if let Some(f) = self.encima.iter().rev().copied().find(|i| self.a.es(*i, "ListViewItem")) { self.elige_fila(f, false, false, true); } return true; }
        if self.burbuja("MouseRightButtonUp") { return true; }
        // su menú: lo llena el programa, que sabe de qué es
        let k = self.a.nombres.busca("ContextMenu"); let Some((id, V::Nodo(n))) = k.and_then(|k| self.encima.iter().rev().find_map(|i| Some((*i, self.a.valor(*i, k))).filter(|x| matches!(x.1, V::Nodo(_))))) else { return false };
        let t = match self.a.nombres.busca("Tag").and_then(|t| n.atr(t)) { Some(Atr::Texto(t)) => t.clone(), _ => "".into() }; if let Some(mut p) = self.programa.take() { p.evento(self, id, "ContextMenu", &t); self.programa = Some(p); } true
    }

    // ---------- arrastrar ----------

    fn vertical(&self, barra: Id) -> bool { &*self.a.propiedad(barra, "Orientation").texto() != "Horizontal" }
    /// Empieza a llevar algo con el ratón (qué es, lo sabe el programa). Lo de debajo recibe `DragOver` —con `atendido` dice que lo acepta—, `DragLeave` y `Drop`.
    pub fn lleva(&mut self, copia: bool) { if let Some(p) = self.pulsado.take().filter(|p| self.a.vale(*p)) { self.a.cambia_estado(p, "IsPressed", |e| e.pulsado = false); } self.arrastre = Some(Arrastre::Lleva { copia, vale: false }); }
    pub fn llevando(&self) -> bool { matches!(self.arrastre, Some(Arrastre::Lleva { .. })) }
    /// El elemento de ese tipo más de dentro bajo el ratón.
    pub fn bajo_el_raton(&self, tipo: &str) -> Option<Id> { self.encima.iter().rev().copied().find(|i| self.a.vale(*i) && self.a.es(*i, tipo)) }
    /// Deja elegida solo esa fila.
    pub fn elige_solo(&mut self, fila: Id) { self.elige_fila(fila, false, false, false); }
    fn lleva_a(&mut self, x: f32, y: f32, copia: bool) {
        let v = self.debajo(x, y); let antes = std::mem::replace(&mut self.sobre, vec![]); for i in antes { if !v.contains(&i) { if self.a.vale(i) { self.avisa(i, "DragLeave"); } } else { self.sobre.push(i); } }
        self.atendido = false; for i in v.into_iter().rev() { if self.a.vale(i) && self.a.maneja(i, "DragOver").is_some() { self.avisa(i, "DragOver"); if self.atendido { if !self.sobre.contains(&i) { self.sobre.push(i); } break; } } }
        self.arrastre = Some(Arrastre::Lleva { copia, vale: self.atendido });
    }
    /// Se suelta donde esté o, si no `vale`, no pasa nada.
    fn suelta_lo_que_lleva(&mut self, vale: bool) {
        self.arrastre = None; for i in std::mem::take(&mut self.sobre) { if self.a.vale(i) { self.avisa(i, "DragLeave"); } } if !vale { return; }
        let v = self.debajo(self.dedo.x, self.dedo.y); self.atendido = false; for i in v.into_iter().rev() { if self.a.vale(i) { self.avisa(i, "Drop"); } if self.atendido { break; } }
    }
    fn arrastra(&mut self, x: f32, y: f32) -> bool {
        let Some(a) = self.arrastre else { return false }; match a {
            Arrastre::Repite => return false, Arrastre::Lleva { copia, .. } => self.lleva_a(x, y, copia),
            Arrastre::Texto { id } => { if self.a.vale(id) { let (x, y) = self.dentro_del_texto(id); if let Some(e) = self.editores.borrow_mut().get_mut(&id) { e.raton_mueve(x, y); } self.tras_escribir(id); } }
            Arrastre::Desliza { id } => if self.a.vale(id) { self.desliza(id); },
            Arrastre::Tirador { id, x: ox, y: oy } => if self.a.vale(id) { let s = self.cajas.get(&id).map_or((0.0, 0.0), |c| (c.sitio.x, c.sitio.y)); (self.dedo.dx, self.dedo.dy) = (x - s.0 - ox, y - s.1 - oy); if self.dedo.dx != 0.0 || self.dedo.dy != 0.0 { self.avisa(id, "DragDelta"); } },
            Arrastre::Separa { id, x: x0, ancho } => if let Some((c, _, min, max)) = self.columna(id) { let n = self.a.nombres.de("Width"); let padre = self.a.e(id).padre.unwrap(); self.a.fija(padre, crate::anima::Canal::Nodo(c, n), Some((ancho + x - x0).clamp(min, max) as f64)); self.a.toca(padre); self.con(|p, v| p.separado(v)); },
            Arrastre::Barra { id, vert, en, desde } => if self.a.vale(id) { let c = self.a.e(id).dueno.unwrap_or(id); let (n, r) = (self.a.n, self.cajas.get(&id).map_or(Tam::default(), |c| Tam { w: c.sitio.w, h: c.sitio.h })); let (max, ver) = if vert { (n.max_y, n.ver_y) } else { (n.max_x, n.ver_x) }; let (max, ver) = (self.a.valor(c, max).num().unwrap_or(0.0), self.a.valor(c, ver).num().unwrap_or(0.0)); let largo = if vert { r.h } else { r.w } as f64;
                let tirador = if largo <= 72.0 { largo * ver / (max + ver).max(1.0) } else { (largo * ver / (max + ver).max(1.0)).max(36.0) }; let v = desde + ((if vert { y } else { x }) - en) as f64 * max / (largo - tirador).max(1.0); if vert { self.baja_a(c, v); } else { let b = self.bajado.entry(c).or_default(); b.0 = v.clamp(0.0, max) as f32; self.a.recoloca(id); self.a.toca(c); } },
        } true
    }
    // pulsar o arrastrar un deslizador lo lleva a ese punto
    fn desliza(&mut self, id: Id) {
        let Some(t) = self.a.baja_a_tipo(id, "Track") else { return }; let Some(r) = self.cajas.get(&t).map(|c| c.sitio) else { return }; let tir = self.a.baja_a_tipo(t, "Thumb").and_then(|h| self.cajas.get(&h)).map_or(Tam::default(), |c| Tam { w: c.sitio.w, h: c.sitio.h });
        let n = |p: &str, si_no: f64| self.a.propiedad(id, p).num().unwrap_or(si_no); let (min, max) = (n("Minimum", 0.0), n("Maximum", 10.0)); let vert = &*self.a.propiedad(id, "Orientation").texto() == "Vertical";
        let p = if vert { 1.0 - (self.dedo.y - r.y - tir.h / 2.0) / (r.h - tir.h).max(1.0) } else { (self.dedo.x - r.x - tir.w / 2.0) / (r.w - tir.w).max(1.0) }.clamp(0.0, 1.0); let mut v = min + (max - min) * p as f64; if self.a.propiedad(id, "IsSnapToTickEnabled").si() { let k = n("TickFrequency", 1.0); if k > 0.0 { v = (min + ((v - min) / k).round() * k).min(max); } } self.pon_valor(id, v);
    }
    /// Cambia un deslizador: lo lleva a su dato si está enlazado y avisa.
    pub fn pon_valor(&mut self, id: Id, v: f64) { let n = self.a.n.value; if self.a.valor(id, n).num() == Some(v) { return; } if self.escribe(id, "Value", V::Num(v)) { self.a.quita_puesto(id, n); self.a.toca(id); } else { self.a.pon(id, n, V::Num(v)); } self.avisa(id, "ValueChanged"); if let Some(mut p) = self.programa.take() { p.valor(self, id, v); self.programa = Some(p); } }
    // la columna que cambia un separador (`CurrentAndNext`): su nodo, su ancho y sus topes
    fn columna(&self, id: Id) -> Option<(*const crate::xaml::Nodo, f32, f32, f32)> {
        let padre = self.a.e(id).padre?; let k = self.a.propiedad(id, "Grid.Column").num().unwrap_or(0.0) as usize; let Some(Atr::Nodos(v)) = self.a.nombres.busca("ColumnDefinitions").and_then(|n| self.a.e(padre).nodo.atr(n)) else { return None }; let c = v.get(k)?; let n = |p: &str, si_no: f64| self.a.atr_de(padre, c, p).and_then(|v| v.num()).unwrap_or(si_no) as f32; Some((Rc::as_ptr(c), n("Width", 0.0), n("MinWidth", 0.0), n("MaxWidth", f64::MAX)))
    }

    /// Cambia lo que mide una fila o una columna de una rejilla (`Width`, `Height`, `MinWidth`, `MaxWidth`).
    pub fn pon_pista(&mut self, rejilla: Id, columna: bool, i: usize, p: &str, v: f64) {
        let Some(Atr::Nodos(x)) = self.a.nombres.busca(if columna { "ColumnDefinitions" } else { "RowDefinitions" }).and_then(|n| self.a.e(rejilla).nodo.atr(n)) else { return }; let Some(c) = x.get(i) else { return }; let (c, n) = (Rc::as_ptr(c), self.a.nombres.de(p));
        self.a.fija(rejilla, crate::anima::Canal::Nodo(c, n), Some(v)); self.a.toca(rejilla);
    }
    pub fn lee_pista(&self, rejilla: Id, columna: bool, i: usize, p: &str) -> f64 {
        let Some(Atr::Nodos(x)) = self.a.nombres.busca(if columna { "ColumnDefinitions" } else { "RowDefinitions" }).and_then(|n| self.a.e(rejilla).nodo.atr(n)) else { return 0.0 }; x.get(i).and_then(|c| self.a.atr_de(rejilla, c, p)).and_then(|v| v.num()).unwrap_or(0.0)
    }
    /// El primero de ese tipo que hay dentro.
    pub fn dentro(&self, id: Id, tipo: &str) -> Option<Id> { self.a.baja_a_tipo(id, tipo) }

    // ---------- desplazar ----------

    // pulsar en la barra, fuera del tirador, pasa una página
    fn pagina(&mut self, id: Id) {
        let Some(b) = self.a.e(id).dueno.filter(|d| self.a.es(*d, "ScrollBar")) else { return }; let Some(c) = self.a.e(b).dueno else { return }; if !self.vertical(b) { return; } let Some(r) = self.a.baja_a_tipo(b, "Thumb").and_then(|t| self.cajas.get(&t)).map(|c| c.sitio) else { return };
        let ver = self.a.valor(c, self.a.n.ver_y).num().unwrap_or(0.0); let y = self.bajado.get(&c).map_or(0.0, |v| v.1); if self.dedo.y < r.y { self.baja_a(c, y - ver); } else if self.dedo.y > r.y + r.h { self.baja_a(c, y + ver); }
    }
    pub fn rueda(&mut self, pasos: f32) -> bool {
        self.dedo.rueda = pasos; if self.burbuja("PreviewMouseWheel") || self.burbuja("MouseWheel") { return true; } if self.ayuda.is_some() { self.cierra_ayuda(); }
        let n = self.a.n; let Some(c) = self.encima.iter().rev().copied().find(|i| self.a.es(*i, "ScrollViewer") && self.a.valor(*i, n.max_y).num().unwrap_or(0.0) > 0.0) else { return false }; self.baja_a(c, self.bajado.get(&c).map_or(0.0, |b| b.1) - pasos as f64 * MUESCA)
    }
    pub fn baja_a(&mut self, c: Id, y: f64) -> bool {
        let max = self.a.valor(c, self.a.n.max_y).num().unwrap_or(0.0); let b = self.bajado.entry(c).or_default(); let y = y.clamp(0.0, max); if b.1 == y { return false; } b.1 = y;
        let mut p = vec![c]; while let Some(i) = p.pop() { if self.a.es(i, "ScrollContentPresenter") && self.a.e(i).dueno == Some(c) { let mut u = i; while let Some(h) = self.a.e(u).hijos.first().copied().filter(|h| self.a.es(u, "ScrollContentPresenter") || self.a.es(*h, "VirtualizingStackPanel")) { u = h; } self.a.recoloca(u); break; } p.extend(&self.a.e(i).hijos); } self.bajados.push(c); self.corridos.push(c); true
    }
    /// Baja lo justo para que se vea esa fila de una lista.
    pub fn a_la_vista(&mut self, panel: Id, i: usize) { let Some(c) = self.a.sube_a(panel, "ScrollViewer") else { return }; let Some((a, b)) = self.a.virtual_de(panel).map(|v| v.tramo(i)) else { return }; let ver = self.a.valor(c, self.a.n.ver_y).num().unwrap_or(0.0); let y = self.bajado.get(&c).map_or(0.0, |v| v.1); if a < y { self.baja_a(c, a); } else if b > y + ver { self.baja_a(c, b - ver); } }

    // ---------- listas ----------

    fn elige_fila(&mut self, fila: Id, ctrl: bool, mayus: bool, derecho: bool) {
        let Some(panel) = self.a.e(fila).padre else { return }; let Some((i, mut v, ancla)) = self.a.virtual_de(panel).and_then(|v| Some((v.reales().iter().find(|r| r.1 == fila)?.0, v.elegidas.clone(), v.ancla))) else { return };
        if derecho && v.contains(&i) { return; } let varias = self.a.sube_a(panel, "ListView").is_some_and(|l| &*self.a.propiedad(l, "SelectionMode").texto() == "Extended"); let mut nueva = i;
        if varias && mayus { if !ctrl { v.clear(); } v.extend(ancla.min(i)..=ancla.max(i)); nueva = ancla; } else if ctrl { if !v.remove(&i) { if !varias { v.clear(); } v.insert(i); } } else { v = BTreeSet::from([i]); } self.elige(panel, v, nueva); self.fila_en = Some((panel, i));
    }
    fn elige(&mut self, panel: Id, v: BTreeSet<usize>, ancla: usize) { if self.a.virtual_de(panel).is_some_and(|x| x.elegidas == v && x.ancla == ancla) { return; } self.a.elige_filas(panel, v, ancla); if let Some(l) = self.a.sube_a(panel, "ListView") { self.avisa(l, "SelectionChanged"); } }
    fn tecla_lista(&mut self, vk: u32) -> bool {
        let Some((panel, i)) = self.fila_en.filter(|f| self.a.vale(f.0) && self.a.visible(f.0)) else { return false }; let Some((n, ancla)) = self.a.virtual_de(panel).map(|v| (v.cuantas(), v.ancla)) else { return false }; if n == 0 { return false; }
        let varias = self.a.sube_a(panel, "ListView").is_some_and(|l| &*self.a.propiedad(l, "SelectionMode").texto() == "Extended"); let ver = self.a.sube_a(panel, "ScrollViewer").map_or(1, |c| { let h = self.a.valor(c, self.a.n.ver_y).num().unwrap_or(0.0); let (a, b) = self.a.virtual_de(panel).unwrap().tramo(i); ((h / (b - a).max(1.0)) as usize).max(1) });
        let j = match VIRTUAL_KEY(vk as u16) { VK_UP => i.saturating_sub(1), VK_DOWN => (i + 1).min(n - 1), VK_PRIOR => i.saturating_sub(ver), VK_NEXT => (i + ver).min(n - 1), VK_HOME => 0, VK_END => n - 1, VK_A if self.dedo.ctrl && varias => { self.elige(panel, (0..n).collect(), ancla); return true; } _ => return false };
        if self.dedo.mayus && varias { self.elige(panel, (ancla.min(j)..=ancla.max(j)).collect(), ancla); } else { self.elige(panel, BTreeSet::from([j]), j); } self.fila_en = Some((panel, j)); self.a_la_vista(panel, j); true
    }

    // ---------- llevar al dato ----------

    /// Lleva al dato lo que el usuario ha cambiado (`IsChecked`, `Text`, `Value`…), si está enlazado. Lo de dentro de una plantilla puede ir a su control.
    pub fn escribe(&mut self, id: Id, p: &str, v: V) -> bool {
        let Some(x) = self.a.enlace_de(id, p) else { return false }; if x.clave("Mode").is_some_and(|m| matches!(m, Atr::Texto(t) if matches!(&**t, "OneWay" | "OneTime"))) || x.clave("Converter").is_some() { return false; } let Some(Atr::Texto(r)) = x.principal("Path").cloned() else { return false };
        if let Some(Atr::Ext(s)) = x.clave("RelativeSource") { let modo = match s.principal("Mode") { Some(Atr::Texto(t)) => t.clone(), _ => "".into() }; if &*modo != "TemplatedParent" { return false; } let Some(d) = self.a.e(id).dueno else { return false }; if !self.escribe(d, &r, v.clone()) { let si = v.si(); match &*r { "IsExpanded" | "IsSubmenuOpen" => { self.a.cambia_estado(d, &r, |e| e.abierto = si); self.a.repasa_ya(d); } "IsSelected" => { self.a.cambia_estado(d, &r, |e| e.elegido = si); } "IsChecked" => { self.a.cambia_estado(d, &r, |e| e.marcado = si); } _ => { let n = self.a.nombres.de(&r); self.a.pon(d, n, v); } } } return true; }
        let (de, ultimo) = r.rsplit_once('.').unwrap_or(("", &r)); if let V::Modelo(m) = crate::arbol::sigue(self.a.datos(id), de) { m.pon(ultimo, v); self.a.cambia(); true } else { false }
    }

    // ---------- escribir ----------

    fn dentro_del_texto(&self, t: Id) -> (f32, f32) { let s = self.a.baja_a_tipo(t, "TextBoxView").and_then(|v| self.cajas.get(&v)).map_or((0.0, 0.0), |c| (c.sitio.x, c.sitio.y)); (self.dedo.x - s.0, self.dedo.y - s.1) }
    /// Da el teclado a un elemento (o a nadie).
    pub fn enfoca(&mut self, id: Option<Id>) {
        // como WPF: lo que no se ve no puede tener el teclado (y quien lo tenga lo conserva)
        if id.is_some_and(|i| self.a.vale(i) && !self.a.visible(i)) { return; }
        if self.foco == id { return; } if let Some(f) = std::mem::replace(&mut self.foco, None).filter(|f| self.a.vale(*f)) {
            self.a.cambia_estado(f, "IsKeyboardFocused", |e| e.foco = false); let t = self.editores.borrow_mut().get_mut(&f).map(|e| { e.pon_foco(false); e.texto().to_owned() });
            // lo escrito va a su dato al salir, si no iba yendo ya
            if let Some(t) = t { if self.escribe(f, "Text", V::Txt(t.into())) { let n = self.a.n.text; self.a.quita_puesto(f, n); } if let Some(v) = self.a.baja_a_tipo(f, "TextBoxView") { self.a.repinta.push(v); } } self.avisa(f, "LostKeyboardFocus"); self.avisa(f, "LostFocus");
        }
        let Some(id) = id.filter(|i| self.a.vale(*i)) else { return }; self.foco = Some(id); self.a.cambia_estado(id, "IsKeyboardFocused", |e| e.foco = true);
        if matches!(self.tipo(id), "TextBox" | "PasswordBox") { self.edita(id); let con = self.con_teclado; if let Some(e) = self.editores.borrow_mut().get_mut(&id) { e.pon_foco(con); } self.tras_escribir(id); } self.avisa(id, "GotKeyboardFocus"); self.avisa(id, "GotFocus");
    }
    pub fn con_foco(&self) -> Option<Id> { self.foco }
    fn edita(&mut self, id: Id) {
        if self.editores.borrow().contains_key(&id) { return; } let p = |k: &str| self.a.propiedad(id, k); let ajusta = &*p("TextWrapping").texto() == "Wrap"; let op = Opciones { varias_lineas: p("AcceptsReturn").si(), ajusta, solo_lectura: p("IsReadOnly").si(), max: p("MaxLength").num().unwrap_or(0.0) as usize, contrasena: self.a.es(id, "PasswordBox") };
        let (l, letras) = (self.a.letra(id), self.letras.clone()); let lado = match &*match p("TextAlignment").texto() { l if l.is_empty() => p("HorizontalContentAlignment").texto(), l => l } { "Center" => 2, "Right" => 1, _ => 0 };
        let mut e = Editor::nuevo(op, Box::new(move |t: &[u16], ancho: f32| -> windows::core::Result<_> { let d = letras.dispone(&String::from_utf16_lossy(t), &l, ancho, 1e6, ajusta)?; unsafe { d.SetTextAlignment(windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT(lado))?; } Ok(d) }), Box::new(escribir::PortapapelesWindows(self.hwnd))); e.pon_texto(&self.a.valor(id, self.a.n.text).texto()); self.editores.borrow_mut().insert(id, e);
    }
    /// Selecciona todo lo escrito en una caja.
    pub fn selecciona_todo(&mut self, id: Id) { self.edita(id); if let Some(e) = self.editores.borrow_mut().get_mut(&id) { e.selecciona_todo(); } self.tras_escribir(id); }
    // el programa ha cambiado el texto por su cuenta
    pub(crate) fn iguala_textos(&mut self) { let n = self.a.n.text; let mut v = self.editores.borrow_mut(); if v.is_empty() { return; } v.retain(|id, _| self.a.vale(*id)); for (id, e) in v.iter_mut() { if self.a.es(*id, "PasswordBox") { continue; } let t = self.a.valor(*id, n).texto(); if &*t != e.texto() { e.pon_texto(&t); } } }
    // si ha cambiado el texto, lo lleva a donde toque; y repinta la caja
    fn tras_escribir(&mut self, id: Id) {
        let n = self.a.n.text; let nuevo = self.editores.borrow().get(&id).map(|e| e.texto().to_owned()); if let Some(t) = nuevo { if *t != *self.a.valor(id, n).texto() { let ya = self.a.enlace_de(id, "Text").is_some_and(|x| matches!(x.clave("UpdateSourceTrigger"), Some(Atr::Texto(t)) if &**t == "PropertyChanged")); let v = V::Txt(t.into()); if ya && self.escribe(id, "Text", v.clone()) { self.a.quita_puesto(id, n); self.a.toca(id); } else { self.a.pon(id, n, v); } self.avisa(id, "TextChanged"); } }
        if let Some(v) = self.a.baja_a_tipo(id, "TextBoxView") { self.a.repinta.push(v); } self.cita_parpadeo();
    }
    fn en_editor<R>(&mut self, f: impl FnOnce(&mut Editor) -> R) -> Option<R> { let id = self.foco.filter(|f| self.a.vale(*f))?; let r = self.editores.borrow_mut().get_mut(&id).map(f); if r.is_some() { self.tras_escribir(id); } r }

    // ---------- teclado ----------

    pub(crate) fn mira_teclas(&mut self) { let k = |v: VIRTUAL_KEY| unsafe { GetKeyState(v.0 as i32) } < 0; self.dedo.mayus = k(VK_SHIFT); self.dedo.alt = k(VK_MENU); self.dedo.ctrl = k(VK_CONTROL) && !(k(VK_RMENU) && k(VK_LCONTROL)); }
    /// Una tecla. Primero el programa (sus atajos), luego lo que esté abierto, la caja de texto, la lista y los botones.
    pub fn tecla(&mut self, vk: u32) -> bool {
        self.dedo.tecla = vk; if self.llevando() { if vk == VK_ESCAPE.0 as u32 { self.suelta_lo_que_lleva(false); } return true; } if self.ayuda.is_some() { self.cierra_ayuda(); } if self.globos.iter().any(|g| g.clase == Clase::Menu) { return self.tecla_menu(vk); }
        if let Some(mut p) = self.programa.take() { let hecho = p.tecla(self, vk); self.programa = Some(p); if hecho { return true; } } self.atendido = false;
        let mut camino = vec![]; let mut a = self.foco.filter(|f| self.a.vale(*f)); while let Some(i) = a { camino.push(i); a = self.a.e(i).padre; } for i in camino.iter().rev() { if self.a.vale(*i) { self.avisa(*i, "PreviewKeyDown"); if self.atendido { return true; } } }
        if self.escape_popup(vk) { return true; }
        let (c, m) = (self.dedo.ctrl, self.dedo.mayus); if !self.dedo.alt && self.en_editor(|e| e.tecla(vk as u16, c, m)) == Some(true) { return true; }
        for i in camino.iter() { if self.a.vale(*i) { self.avisa(*i, "KeyDown"); if self.atendido { return true; } } } if let Some((p, _)) = self.fila_en.filter(|f| camino.is_empty() && self.a.vale(f.0)) { if let Some(f) = self.a.virtual_de(p).and_then(|v| v.reales().iter().find(|r| v.elegidas.contains(&r.0)).map(|r| r.1)) { self.avisa(f, "KeyDown"); if self.atendido { return true; } } }
        let k = VIRTUAL_KEY(vk as u16); let en_caja = self.foco.is_some_and(|f| self.a.vale(f) && matches!(self.tipo(f), "TextBox" | "PasswordBox"));
        match k { VK_TAB if !c => return self.tabula(m), VK_SPACE | VK_RETURN if !en_caja => if let Some(f) = self.foco.filter(|f| self.a.vale(*f) && matches!(self.tipo(*f), "Button" | "ToggleButton" | "CheckBox" | "RadioButton")) { self.acciona(f); return true; }, _ => {} }
        // el botón de aceptar o el de cancelar de un diálogo
        if matches!(k, VK_RETURN | VK_ESCAPE) { if let Some(b) = self.a.nombres.busca(if k == VK_RETURN { "IsDefault" } else { "IsCancel" }).and_then(|n| { let mut p = vec![self.raiz]; while let Some(i) = p.pop() { if self.a.es(i, "Button") && self.a.valor(i, n).si() && self.a.visible(i) && self.a.activo(i) { return Some(i); } p.extend(&self.a.e(i).hijos); } None }) { self.acciona(b); return true; } }
        !en_caja && self.tecla_lista(vk)
    }
    fn escape_popup(&mut self, vk: u32) -> bool { vk == VK_ESCAPE.0 as u32 && self.cierra_menus() }
    fn tabula(&mut self, atras: bool) -> bool {
        let mut v = vec![]; let mut p = vec![self.foco.filter(|f| self.a.vale(*f)).map_or(self.raiz, |f| self.a.cima(f))]; while let Some(i) = p.pop() { if self.a.es(i, "Popup") || !matches!(&*self.a.valor(i, self.a.n.visibility).texto(), "" | "Visible") { continue; } if matches!(self.tipo(i), "TextBox" | "PasswordBox" | "Button" | "ToggleButton" | "CheckBox" | "RadioButton") && !self.a.no(i, "Focusable") && !self.a.no(i, "IsTabStop") && self.a.activo(i) { v.push(i); } p.extend(self.a.e(i).hijos.iter().rev()); }
        if v.is_empty() { return false; } let n = v.len(); let i = match self.foco.and_then(|f| v.iter().position(|x| *x == f)) { Some(i) => if atras { (i + n - 1) % n } else { (i + 1) % n }, None => if atras { n - 1 } else { 0 } }; self.enfoca(Some(v[i])); if matches!(self.tipo(v[i]), "TextBox" | "PasswordBox") { self.selecciona_todo(v[i]); } true
    }
    pub fn caracter(&mut self, c: u16) -> bool { self.en_editor(|e| e.caracter_utf16(c)).unwrap_or(false) }
    /// La ventana gana o pierde el teclado.
    pub(crate) fn activa(&mut self, si: bool) { self.con_teclado = si; if !si { self.cierra_menus(); if self.ayuda.is_some() { self.cierra_ayuda(); } } self.en_editor(|e| e.pon_foco(si)); }
    pub(crate) fn ime(&mut self, m: u32, l: LPARAM) -> bool { let h = self.hwnd; self.en_editor(|e| match m { WM_IME_STARTCOMPOSITION => e.ime_empieza(h), WM_IME_COMPOSITION => e.ime_composicion(h, l), _ => { e.ime_termina(); false } }).unwrap_or(false) }
    /// El dibujo del ratón, según el diseño (`Cursor`).
    pub fn encima(&self, id: Id) -> bool { self.encima.contains(&id) }
    /// Esconde el ratón si está en la ventana (hasta que se mueva).
    pub fn esconde_raton(&self) { if !self.encima.is_empty() { unsafe { SetCursor(None); } } }
    pub fn cursor(&self) -> windows::core::PCWSTR {
        if let Some(Arrastre::Lleva { vale, .. }) = self.arrastre { return if vale { IDC_ARROW } else { IDC_NO }; }
        let k = self.a.nombres.busca("Cursor"); for i in self.encima.iter().rev() { if !self.a.vale(*i) { continue; } if let Some(k) = k { match &*self.a.valor(*i, k).texto() { "" => {} "Hand" => return IDC_HAND, "SizeWE" => return IDC_SIZEWE, "SizeNS" => return IDC_SIZENS, "SizeNWSE" => return IDC_SIZENWSE, "SizeNESW" => return IDC_SIZENESW, "SizeAll" => return IDC_SIZEALL, "IBeam" => return IDC_IBEAM, "No" => return IDC_NO, "None" => return windows::core::PCWSTR::null(), _ => return IDC_ARROW } } match self.tipo(*i) { "TextBox" | "PasswordBox" => return IDC_IBEAM, "Button" | "ToggleButton" => return IDC_ARROW, _ => {} } } IDC_ARROW
    }
}
