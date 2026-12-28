//! El árbol de carpetas del panel lateral.
use crate::app::{App, app};
use crate::modelos::{lista, t};
use datos::Biblioteca;
use motor::arbol::{Modelo, V};
use std::cell::{Cell, OnceCell};
use std::rc::Rc;

pub struct Nudo {
    pub carpeta: u32,
    pub ruta: String,
    raiz: bool,
    abierto: Cell<bool>,
    hijos: OnceCell<(Vec<Rc<Nudo>>, V)>,
}

impl Nudo {
    fn nuevo(a: &App, b: &Biblioteca, id: u32, raiz: bool) -> Rc<Self> {
        let ruta = b.ruta_carpeta(id);
        let abierto = Cell::new(a.abiertas.borrow().contains(&ruta));
        Rc::new(Self { carpeta: id, ruta, raiz, abierto, hijos: OnceCell::new() })
    }
    /// Entera en la nube, y se ha pedido no verlas.
    pub fn escondida(&self) -> bool {
        let a = app();
        a.ajustes.borrow().only_local_folders && self.en_la_nube(a)
    }
    fn en_la_nube(&self, a: &App) -> bool {
        a.en_la_nube.borrow().get(self.carpeta as usize).copied().unwrap_or(false)
    }
    fn hijos(&self) -> &(Vec<Rc<Nudo>>, V) {
        self.hijos.get_or_init(|| {
            let a = app();
            let v: Vec<_> = a.con_biblioteca(|b| b.hijas(self.carpeta).iter().map(|h| Self::nuevo(a, b, *h, false)).collect());
            let l = lista(v.iter().map(|n| V::Modelo(n.clone())).collect());
            (v, l)
        })
    }
    fn suena(&self, a: &App) -> bool {
        a.actual.get().is_some_and(|n| a.con_biblioteca(|b| (n as usize) < b.len() && b.cae_en(b.cancion(n).carpeta, self.carpeta)))
    }
}

impl Modelo for Nudo {
    fn tipo(&self) -> &str {
        "FolderNode"
    }
    fn dame(&self, p: &str) -> V {
        let a = app();
        match p {
            "Name" => t(a.con_biblioteca(|b| b.nombre_visible(self.carpeta))),
            "Path" => t(&self.ruta),
            "IsRoot" => self.raiz.into(),
            "IsOnline" => (self.raiz && a.con_biblioteca(|b| b.carpeta(self.carpeta).en_linea)).into(),
            "IsDisconnected" => (self.raiz && a.con_biblioteca(|b| b.carpeta(self.carpeta).en_linea && !b.carpeta(self.carpeta).conectada)).into(),
            "IsActive" => self.suena(a).into(),
            // la más honda del camino que se ve
            "ShowsBars" => (self.suena(a) && !(self.abierto.get() && self.hijos().0.iter().any(|h| h.suena(a)))).into(),
            "IsCloudOnly" => self.en_la_nube(a).into(),
            "IsFilteredOut" => self.escondida().into(),
            "IsExpanded" => self.abierto.get().into(),
            "IsSelected" => (a.elegida.borrow().as_deref() == Some(&*self.ruta)).into(),
            "Cover" => a.tapa('f', 48, &self.ruta),
            // sin crear las de dentro hasta que hagan falta: solo si las hay
            "Children" => self.hijos().1.clone(),
            _ => V::Nada,
        }
    }
    fn pon(&self, p: &str, v: V) {
        let a = app();
        match p {
            "IsExpanded" => {
                self.abierto.set(v.si());
                let mut m = a.abiertas.borrow_mut();
                if v.si() { m.insert(self.ruta.clone()); } else { m.remove(&self.ruta); }
            }
            "IsSelected" if v.si() => {
                let r = self.ruta.clone();
                a.despues(move |w| crate::mando::abre(w, &format!("folder:{r}")));
            }
            _ => {}
        }
    }
}

pub fn raices(a: &App) -> Vec<Rc<Nudo>> {
    a.con_biblioteca(|b| b.presentes().iter().map(|r| Nudo::nuevo(a, b, *r, true)).collect())
}

/// Abre el camino hasta esa carpeta y la marca.
pub fn marca(a: &App, ruta: Option<&str>) {
    *a.elegida.borrow_mut() = ruta.map(Into::into);
    let Some(ruta) = ruta else { return };
    let mut v = a.nudos.borrow().clone();
    while let Some(n) = v.iter().find(|n| n.ruta != ruta && datos::rutas::dentro(ruta, &n.ruta)).cloned() {
        n.abierto.set(true);
        a.abiertas.borrow_mut().insert(n.ruta.clone());
        v = n.hijos().0.clone();
    }
}
