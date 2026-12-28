//! Listas: el contenedor de cada elemento (`ListViewItem`, `TreeViewItem`, `MenuItem`), quién elige su estilo y su plantilla,
//! y las que solo tienen creadas las filas que se ven. Al bajar no se crea nada: las filas que salen por un lado entran por el otro.
use crate::{arbol::{Arbol, Id, Lista, V}, medir::{Colocador, Rect, Tam, SIN_LIMITE}, valor::Largo, xaml::{Atr, Extension, Nodo}};
use std::{collections::BTreeSet, rc::Rc};

/// Una columna de la tabla de canciones. `ve`: si está puesta.
#[derive(Clone, Debug, PartialEq)]
pub struct Columna { pub clave: Rc<str>, pub parte: bool, pub ancho: f64, pub min: f64, pub ve: bool }
#[derive(Clone, Debug, PartialEq)]
pub struct Columnas { pub numero: bool, pub cols: Vec<Columna> }
impl Default for Columnas {
    fn default() -> Self {
        let c = |k: &str, parte, ancho, min| Columna { clave: k.into(), parte, ancho, min, ve: k != "bpm" };
        Columnas { numero: true, cols: vec![c("title", true, 4.0, 120.0), c("artist", true, 3.0, 80.0), c("album", true, 3.0, 80.0), c("extra", false, 130.0, 70.0), c("format", false, 76.0, 56.0), c("bpm", false, 58.0, 44.0), c("fav", false, 36.0, 30.0), c("duration", false, 62.0, 50.0)] }
    }
}
impl Columnas {
    pub(crate) fn pistas(&self) -> Vec<(Largo, f32, f32)> {
        std::iter::once(Largo::Fijo(if self.numero { 44.0 } else { 0.0 })).chain(self.cols.iter().map(|c| if !c.ve { Largo::Fijo(0.0) } else if &*c.clave == "extra" { Largo::Auto } else if c.parte { Largo::Parte(c.ancho as f32) } else { Largo::Fijo(c.ancho as f32) })).map(|l| (l, 0.0, SIN_LIMITE)).collect()
    }
    pub fn cual(&self, k: &str) -> Option<usize> { if k == "number" { Some(0) } else { self.cols.iter().position(|c| &*c.clave == k).map(|i| i + 1) } }
}

struct Clase { cual: u32, alto: f32, muestra: usize }
#[derive(Default)]
pub struct Virtual { lista: Option<Rc<dyn Lista>>, clases: Option<Vec<Clase>>, /** dónde empieza cada fila; vacío si todas miden lo mismo */ sumas: Vec<f64>, reales: Vec<(usize, Id)>, libres: Vec<(u32, Id)>, pub elegidas: BTreeSet<usize>, pub ancla: usize }
impl Virtual {
    pub fn cuantas(&self) -> usize { self.lista.as_ref().map_or(0, |l| l.cuantos()) }
    fn alto(&self) -> f64 { self.clases.as_ref().and_then(|c| c.first()).map_or(0.0, |c| c.alto as f64) }
    fn empieza(&self, i: usize) -> f64 { self.sumas.get(i).copied().unwrap_or_else(|| i as f64 * self.alto()) }
    /// La fila que hay a esa altura.
    fn fila_en(&self, y: f64) -> usize { let i = if self.sumas.is_empty() { if self.alto() > 0.0 { (y.max(0.0) / self.alto()) as usize } else { 0 } } else { self.sumas.partition_point(|s| *s <= y).saturating_sub(1) }; i.min(self.cuantas().saturating_sub(1)) }
    pub(crate) fn sueltas(self) -> impl Iterator<Item = Id> { self.libres.into_iter().map(|x| x.1) }
    /// Dónde empieza y dónde acaba una fila.
    pub fn tramo(&self, i: usize) -> (f64, f64) { (self.empieza(i), if self.sumas.is_empty() { self.empieza(i) + self.alto() } else { self.empieza(i + 1) }) }
    pub fn reales(&self) -> &[(usize, Id)] { &self.reales }
}

pub(crate) fn enlaza(ruta: &str) -> Atr { Atr::Ext(Rc::new(Extension { nombre: "Binding".into(), sueltos: if ruta.is_empty() { vec![] } else { vec![Atr::Texto(ruta.into())] }, claves: vec![] })) }
fn suelto(n: &Rc<Nodo>) -> Atr { Atr::Nodos(Rc::from([n.clone()])) }

impl Arbol {
    // `RowStyleSelector` y `GalleryTemplateSelector`: cabecera o fila, según el dato
    fn elige(&self, c: Id, que: &str, v: &V) -> Option<Rc<Nodo>> {
        let V::Nodo(s) = self.valor(c, self.nombres.busca(que)?) else { return None }; let t = if let V::Modelo(m) = v { m.tipo() } else { "" };
        let k = match self.nombres.texto(s.tipo) { "RowStyleSelector" => if matches!(v, V::Lista(_)) || matches!(t, "ListHeader" | "GalleryHeader" | "GroupHeader") { "HeaderStyle" } else { "RowStyle" }, "GalleryTemplateSelector" => if t == "GalleryHeader" { "HeaderTemplate" } else { "RowTemplate" }, _ => return None };
        match self.interpreta(c, s.atr(self.nombres.busca(k)?)?) { V::Nodo(n) => Some(n), _ => None }
    }
    /// El elemento que envuelve a cada dato, si ese control los envuelve.
    fn contenedor(&mut self, c: Id, v: &V) -> Option<Rc<Nodo>> {
        let tipo = match self.nombres.texto(self.e(c).nodo.tipo) { "ListView" => "ListViewItem", "TreeView" | "TreeViewItem" => "TreeViewItem", "ContextMenu" | "MenuItem" => if matches!(v, V::Modelo(m) if m.tipo() == "Separator") { "Separator" } else { "MenuItem" }, _ => return None };
        let estilo_de = self.nombres.de("ItemContainerStyle"); let estilo = match self.valor(c, estilo_de) { V::Nodo(s) => Some(s), _ => self.elige(c, "ItemContainerStyleSelector", v) };
        let plantilla = match self.valor(c, self.n.item_template) { V::Nodo(p) => Some(p), _ => self.elige(c, "ItemTemplateSelector", v).or_else(|| self.de_dato(c, v)) };
        let clave = (tipo, estilo.as_ref().map_or(0, |s| Rc::as_ptr(s) as usize), plantilla.as_ref().map_or(0, |s| Rc::as_ptr(s) as usize)); if let Some(n) = self.contenedores.get(&clave) { return Some(n.clone()); }
        let mut a = vec![]; if let Some(s) = &estilo { a.push((self.n.style, suelto(s))); }
        match tipo {
            "MenuItem" => for (p, r) in [("Header", "Header"), ("Tag", "Tag"), ("InputGestureText", "InputGestureText"), ("IsEnabled", "IsEnabled"), ("IsChecked", "IsChecked"), ("ItemsSource", "Items")] { let k = self.nombres.de(p); a.push((k, enlaza(r))); },
            "Separator" => if let (None, Some(s)) = (&estilo, self.de_base("SeparadorDeMenu")) { a.push((self.n.style, suelto(&s))); },
            "TreeViewItem" => { let (h, ht) = (self.nombres.de("Header"), self.nombres.de("HeaderTemplate")); a.push((h, enlaza(""))); if let Some(p) = &plantilla { a.push((ht, suelto(p))); if let Some(i) = p.atr(self.n.items_source) { a.push((self.n.items_source, i.clone())); } } if let Some(s) = &estilo { a.push((estilo_de, suelto(s))); } }
            _ => { a.push((self.n.content, enlaza(""))); if let Some(p) = &plantilla { a.push((self.n.content_template, suelto(p))); } }
        }
        let n = Rc::new(Nodo { tipo: self.nombres.de(tipo), atrs: a, hijos: vec![], texto: None, linea: 0 }); self.contenedores.insert(clave, n.clone()); Some(n)
    }
    /// Lo que enseña una lista ahora mismo: una carpeta cerrada, nada.
    pub(crate) fn que_lista(&self, c: Id) -> V { if self.es(c, "TreeViewItem") && !self.estado(c, "IsExpanded").si() { return V::Nada; } self.valor(c, self.n.items_source) }

    /// Crea el elemento de un dato dentro de su panel.
    pub(crate) fn pon_fila(&mut self, control: Id, panel: Id, v: V) -> Option<Id> {
        if let Some(n) = self.contenedor(control, &v) { return Some(self.mete_suelto(panel, &n, v)); }
        let p = match self.valor(control, self.n.item_template) { V::Nodo(p) => p, _ => match self.elige(control, "ItemTemplateSelector", &v) { Some(p) => p, None => self.de_dato(control, &v)? } }; self.mete_dato(panel, p, v)
    }
    /// Crea el elemento `i` de la lista dentro de su panel.
    pub fn fila(&mut self, control: Id, panel: Id, i: usize) -> Option<Id> { let V::Lista(l) = self.que_lista(control) else { return None }; if i >= l.cuantos() { return None; } let v = l.elemento(i); self.pon_fila(control, panel, v) }

    pub(crate) fn prepara_virtual(&mut self, panel: Id, l: V) {
        let e = self.uno(panel); let mut v = e.virt.take().unwrap_or_default(); let hijos = std::mem::take(&mut e.hijos);
        // las filas que hay sirven para la lista nueva, si son de la misma clase
        for (i, h) in v.reales.drain(..) { let c = v.lista.as_ref().map_or(0, |l| if i < l.cuantos() { l.clase(i) } else { 0 }); v.libres.push((c, h)); } debug_assert!(hijos.len() <= v.libres.len());
        v.lista = if let V::Lista(l) = l { Some(l) } else { None }; v.clases = None; v.sumas.clear(); v.elegidas.clear(); v.ancla = 0; self.uno(panel).virt = Some(v); self.toca(panel);
    }
    /// Cambia el dato que enseña una fila ya hecha.
    fn asigna(&mut self, fila: Id, v: V, elegida: bool) {
        let e = self.uno(fila); let igual = e.datos.as_ref() == Some(&v); if igual && e.estado.elegido == elegida { return; }
        // el ratón ya no está encima: ahora es otra fila
        e.datos = Some(v); e.estado = crate::arbol::Estado { elegido: elegida, ..Default::default() }; self.toca(fila); self.repasa(fila); self.para_guiones(fila);
    }
    pub fn virtual_de(&self, panel: Id) -> Option<&Virtual> { self.e(panel).virt.as_deref() }
    /// Marca las filas elegidas de una lista.
    pub fn elige_filas(&mut self, panel: Id, cuales: BTreeSet<usize>, ancla: usize) {
        let Some(v) = &mut self.uno(panel).virt else { return }; v.ancla = ancla; v.elegidas = cuales; let filas: Vec<(Id, bool)> = v.reales.iter().map(|(i, h)| (*h, v.elegidas.contains(i))).collect(); for (h, si) in filas { self.cambia_estado(h, "IsSelected", |e| e.elegido = si); }
    }
}

impl Colocador<'_> {
    fn con_virtual<T>(&mut self, id: Id, f: impl FnOnce(&mut Self, &mut Virtual, Id) -> T) -> Option<T> {
        let mut v = self.a.uno(id).virt.take()?; let mut c = self.a.e(id).padre; while let Some(i) = c { if !self.a.es(i, "ItemsPresenter") { break; } c = self.a.e(i).dueno; }
        let t = f(self, &mut v, c.unwrap_or(id)); self.a.uno(id).virt = Some(v); Some(t)
    }
    fn saca_fila(&mut self, v: &mut Virtual, c: Id, panel: Id, i: usize) -> Option<Id> {
        let l = v.lista.clone()?; let clase = l.clase(i); let dato = l.elemento(i); let elegida = v.elegidas.contains(&i);
        // mejor la que ya enseñaba este dato: así no hay que recalcular nada
        let k = v.libres.iter().position(|(k, h)| *k == clase && self.a.e(*h).datos.as_ref() == Some(&dato)).or_else(|| v.libres.iter().position(|x| x.0 == clase));
        if let Some(k) = k { let h = v.libres.swap_remove(k).1; self.a.asigna(h, dato, elegida); return Some(h); }
        let h = self.a.pon_fila(c, panel, dato)?; self.a.uno(panel).hijos.retain(|x| *x != h); if elegida { self.a.uno(h).estado.elegido = true; } Some(h)
    }
    pub(crate) fn mide_virtual(&mut self, id: Id, d: Tam) -> Tam {
        let fijo = self.a.nombres.busca("RowHeight").and_then(|n| self.a.valor(id, n).num()).map(|n| n as f32);
        self.con_virtual(id, |s, v, c| {
            let Some(l) = v.lista.clone() else { return Tam::default() }; let n = l.cuantos(); if n == 0 { v.clases = None; v.sumas.clear(); return Tam::default(); }
            if let Some(h) = fijo { v.clases = Some(vec![Clase { cual: 0, alto: h, muestra: 0 }]); return Tam { w: if d.w.is_finite() { d.w } else { 0.0 }, h: h * n as f32 }; }
            let nueva = v.clases.is_none(); if nueva { let mut k: Vec<Clase> = vec![]; for i in 0..n { let q = l.clase(i); if k.last().is_none_or(|u| u.cual != q) && !k.iter().any(|x| x.cual == q) { k.push(Clase { cual: q, alto: 0.0, muestra: i }); } } v.clases = Some(k); }
            // el alto de cada clase, con una fila de muestra: la que se ve o, si no hay, una guardada
            let mut ks = v.clases.take().unwrap(); let mut cambia = nueva; let mut w = 0.0f32;
            for k in &mut ks {
                let (h, de) = match v.reales.iter().find(|(i, _)| l.clase(*i) == k.cual) { Some((_, h)) => (Some(*h), false), None => (s.saca_fila(v, c, id, k.muestra), true) }; let Some(h) = h else { continue };
                let q = s.mide(h, Tam { w: d.w, h: SIN_LIMITE }); w = w.max(q.w); if q.h != k.alto { k.alto = q.h; cambia = true; } if de { v.libres.push((k.cual, h)); }
            }
            if cambia { v.sumas.clear(); if ks.len() > 1 { let mut t = 0.0f64; let mut u = 0; v.sumas.reserve(n + 1); for i in 0..n { v.sumas.push(t); let q = l.clase(i); if ks[u].cual != q { u = ks.iter().position(|k| k.cual == q).unwrap(); } t += ks[u].alto as f64; } v.sumas.push(t); } }
            v.clases = Some(ks); Tam { w: if d.w.is_finite() { d.w } else { w }, h: v.empieza(n) as f32 }
        }).unwrap_or_default()
    }
    pub(crate) fn coloca_virtual(&mut self, id: Id, r: Rect) {
        // desde lo alto de lo que se ve y con doble precisión: con 100.000 filas, un `f32` no llega
        let marco = self.marco; let mut p = self.a.e(id).padre; while p.is_some_and(|i| self.a.es(i, "ItemsPresenter")) { p = self.a.e(p.unwrap()).padre; }
        let arriba = match p { Some(i) if self.a.es(i, "ScrollContentPresenter") => { let c = self.a.e(i).dueno.unwrap_or(i); let b = self.bajado.get(&c).map_or(0.0, |b| b.1); let q = &self.cajas[&i]; let e = self.escala as f64; q.sitio.y as f64 - (b.clamp(0.0, (q.dentro.h - q.hueco.h).max(0.0) as f64) * e).round_ties_even() / e } _ => r.y as f64 };
        self.con_virtual(id, |s, v, c| {
            let n = v.cuantas(); let (y0, y1) = (marco.y as f64 - arriba, (marco.y + marco.h) as f64 - arriba); let vacio = n == 0 || marco.vacio() || y1 <= 0.0 || y0 >= v.empieza(n); let (a, b) = if vacio { (1, 0) } else { (v.fila_en(y0), v.fila_en(y1 - 0.01)) };
            let l = v.lista.clone(); let viejas = std::mem::take(&mut v.reales); let mut quedan: Vec<(usize, Id)> = vec![];
            for (i, h) in viejas { if (a..=b).contains(&i) { quedan.push((i, h)); } else { if let Some(l) = &l { v.libres.push((l.clase(i), h)); } if let Some(q) = s.cajas.get_mut(&h) { let z = std::mem::take(&mut q.visto); s.ensucia(z); } } }
            let mut q = quedan.into_iter().peekable(); let mut todas = Vec::with_capacity((b + 1).saturating_sub(a)); for i in a..(b + 1).max(a) { if q.peek().is_some_and(|x| x.0 == i) { todas.push(q.next().unwrap()); } else if let Some(h) = s.saca_fila(v, c, id, i) { todas.push((i, h)); } }
            s.a.uno(id).hijos = todas.iter().map(|x| x.1).collect(); let antes = std::mem::replace(&mut s.padre, (r.x, marco.y));
            for (i, h) in &todas { let y = v.empieza(*i); let alto = (v.empieza(*i + 1) - y) as f32; s.mide(*h, Tam { w: r.w, h: SIN_LIMITE }); s.coloca(*h, Rect { x: r.x, y: (arriba + y) as f32, w: r.w, h: alto }); }
            s.padre = antes; v.reales = todas;
            // no se guardan más de las que caben en dos pantallas
            let tope = v.reales.len() * 2 + 8; while v.libres.len() > tope { let h = v.libres.remove(0).1; s.a.quita_suelto(h); s.cajas.remove(&h); }
        });
    }
}
