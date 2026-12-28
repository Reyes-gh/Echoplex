//! Crear o cambiar una playlist inteligente: sus reglas, con la cuenta de lo que saldría ahora mismo.
use crate::app::app;
use crate::mando::{self, abre as ve_a, toast};
use crate::modelos::{lista, t};
use datos::busqueda::Consulta;
use datos::en_linea::EnLinea;
use datos::listas::Reglas;
use motor::arbol::{Id, Modelo, V};
use motor::ventana::Ventana;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const DISEÑO: &str = include_str!(concat!(env!("OUT_DIR"), "/inteligente.xaml"));
pub const CERRADA: u32 = 903;
const CAJAS: [&str; 6] = ["NotPlayedBox", "MinPlaysBox", "AddedBox", "YearFromBox", "YearToBox", "LimitBox"];
const SI: [&str; 5] = ["FavOnly", "NotPlayedOn", "MinPlaysOn", "AddedOn", "YearsOn"];

struct Editor {
    id: Option<String>,
    nombre: RefCell<String>,
    de: RefCell<String>,
    cual: RefCell<String>,
    orden: RefCell<String>,
    si: [Cell<bool>; 5],
    cajas: [RefCell<String>; 6],
    /// Los artistas, géneros o carpetas entre los que elegir.
    hay: RefCell<Rc<Vec<String>>>,
    /// Se cuentan una vez por cambio, no cada vez que se pinta.
    saldria: RefCell<String>,
    sugeridas: RefCell<V>,
}
struct Sugerencia {
    texto: String,
    entero: String,
}
thread_local! { static ABIERTA: RefCell<Option<(Id, Rc<Editor>, bool)>> = const { RefCell::new(None) }; }

impl Modelo for Sugerencia {
    fn dame(&self, p: &str) -> V {
        match p { "Texto" => t(&self.texto), "Entero" => t(&self.entero), _ => V::Nada }
    }
}
impl Modelo for Editor {
    fn dame(&self, p: &str) -> V {
        if let Some(x) = p.strip_prefix("De_") {
            return (*self.de.borrow() == x).into();
        }
        if let Some(x) = p.strip_prefix("Orden_") {
            return (*self.orden.borrow() == x).into();
        }
        if let Some(i) = SI.iter().position(|x| *x == p) {
            return self.si[i].get().into();
        }
        if let Some(i) = CAJAS.iter().position(|x| *x == p) {
            return t(&*self.cajas[i].borrow());
        }
        match p {
            "Titulo" => t(if self.id.is_some() { "Editar playlist inteligente" } else { "Nueva playlist inteligente" }),
            "Boton" => t(if self.id.is_some() { "Guardar" } else { "Crear" }),
            "Nombre" => t(&*self.nombre.borrow()),
            "Cual" => t(&*self.cual.borrow()),
            "VeCual" => t(if *self.de.borrow() == "all" { "Collapsed" } else { "Visible" }),
            "Sugerencias" => self.sugeridas.borrow().clone(),
            "Saldria" => t(&*self.saldria.borrow()),
            _ => V::Nada,
        }
    }
    fn pon(&self, p: &str, v: V) {
        if let Some(x) = p.strip_prefix("De_") {
            if !v.si() || *self.de.borrow() == x {
                return;
            }
            x.clone_into(&mut self.de.borrow_mut());
            self.cual.borrow_mut().clear();
            self.elecciones();
            self.sugiere();
        } else if let Some(x) = p.strip_prefix("Orden_") {
            if !v.si() || *self.orden.borrow() == x {
                return;
            }
            x.clone_into(&mut self.orden.borrow_mut());
        } else if let Some(i) = SI.iter().position(|x| *x == p) {
            self.si[i].set(v.si());
        } else if let Some(i) = CAJAS.iter().position(|x| *x == p) {
            *self.cajas[i].borrow_mut() = v.texto().to_string();
        } else if p == "Cual" {
            *self.cual.borrow_mut() = v.texto().to_string();
            self.sugiere();
        } else {
            if p == "Nombre" {
                *self.nombre.borrow_mut() = v.texto().to_string();
            }
            return;
        }
        self.cuenta();
    }
}

fn plegado(s: &str) -> String {
    datos::texto::plegar(s)
}
impl Editor {
    fn elecciones(&self) {
        let de = self.de.borrow().clone();
        let v = app().con_biblioteca(|b| {
            let nombres = |l: datos::catalogo::Grupitos| l.items.iter().map(|g| b.textos.ver(g.nombre).to_owned()).collect();
            match &*de {
                "artist" => nombres(datos::catalogo::artistas(b)),
                "genre" => nombres(datos::catalogo::generos(b)),
                "folder" => {
                    let (mut p, mut v): (Vec<u32>, Vec<String>) = (b.presentes().iter().rev().copied().collect(), vec![]);
                    while let Some(c) = p.pop() {
                        v.push(b.ruta_carpeta(c));
                        p.extend(b.hijas(c).iter().rev());
                    }
                    v
                }
                _ => vec![],
            }
        });
        *self.hay.borrow_mut() = Rc::new(v);
    }
    /// Hasta 8 que encajan con lo escrito, con erratas incluidas.
    fn sugiere(&self) {
        let (hay, c, carpeta) = (self.hay.borrow().clone(), Consulta::nueva(&self.cual.borrow()), *self.de.borrow() == "folder");
        let corto = |x: &String| if carpeta { datos::rutas::nombre(x).to_owned() } else { x.clone() };
        let v: Vec<&String> = if c.vacia() { hay.iter().take(8).collect() } else {
            let mut v: Vec<(f64, &String)> = hay.iter().map(|x| (c.puntos(&[(&corto(x), 1.0)]), x)).filter(|x| x.0 > 0.0).collect();
            v.sort_by(|a, b| b.0.total_cmp(&a.0));
            v.into_iter().take(8).map(|x| x.1).collect()
        };
        let texto = |x: &String| if carpeta { app().nucleo.linea.nombre_raiz(x).unwrap_or_else(|| Some(corto(x)).filter(|n| !n.is_empty()).unwrap_or_else(|| x.clone())) } else { x.clone() };
        *self.sugeridas.borrow_mut() = lista(v.into_iter().map(|x| V::Modelo(Rc::new(Sugerencia { texto: texto(x), entero: x.clone() }) as Rc<dyn Modelo>)).collect());
    }
    /// Lo escrito, tal y como está en la biblioteca (sin importar mayúsculas ni acentos).
    fn elegido(&self) -> Option<String> {
        let x = self.cual.borrow().trim().to_owned();
        if x.is_empty() {
            return None;
        }
        let (hay, k) = (self.hay.borrow().clone(), plegado(&x));
        let carpeta = *self.de.borrow() == "folder";
        hay.iter().find(|c| plegado(c) == k).or_else(|| hay.iter().find(|c| carpeta && plegado(datos::rutas::nombre(c)) == k)).cloned().or(Some(x))
    }
    fn reglas(&self) -> Reglas {
        let n = |i: usize| self.cajas[i].borrow().trim().parse::<i32>().unwrap_or(0).max(0);
        let con = |s: usize, i: usize| if self.si[s].get() { n(i) } else { 0 };
        let de = self.de.borrow().clone();
        // lo que hubiera en el archivo y aquí no se conoce, se conserva
        let otros = self.id.as_ref().and_then(|id| app().con_usuario(|u| u.playlist(id).and_then(|p| p.reglas.as_ref().and_then(|r| r.otros.clone()))));
        Reglas {
            scope_value: if de == "all" { None } else { self.elegido() }, scope: de, favorites_only: self.si[0].get(), not_played_days: con(1, 0), min_plays: con(2, 1), added_days: con(3, 2),
            year_from: con(4, 3), year_to: con(4, 4), order: self.orden.borrow().clone(), limit: n(5), otros,
        }
    }
    fn cuenta(&self) {
        let r = self.reglas();
        *self.saldria.borrow_mut() = if r.scope != "all" && r.scope_value.is_none() { "Elige de dónde.".into() } else {
            match app().nucleo.cuantas_darian(&r) {
                0 => "Ahora mismo no saldría ninguna canción.".into(),
                1 => "Ahora mismo saldría 1 canción.".into(),
                n => format!("Ahora mismo saldrían {} canciones.", datos::formato::miles(n as i64)),
            }
        };
    }
}

pub fn abierta() -> bool {
    ABIERTA.with_borrow(|a| a.as_ref().is_some_and(|a| !a.2))
}
/// Con `id`, para cambiar sus reglas; si no, una nueva.
pub fn abre(v: &mut Ventana, id: Option<String>) {
    destruye(v);
    let a = app();
    let (nombre, r) = match &id {
        Some(i) => match a.con_usuario(|u| u.playlist(i).and_then(|p| Some((p.nombre.clone(), p.reglas.clone()?)))) { Some(x) => x, None => return },
        None => (format!("Inteligente n.º {}", a.con_usuario(|u| u.playlists().iter().filter(|p| p.reglas.is_some()).count()) + 1), Reglas::default()),
    };
    let de = |x: &str, vale: &[&str], si_no: &str| if vale.contains(&x) { x.to_owned() } else { si_no.to_owned() };
    let n = |x: i32, si_no: &str| RefCell::new(if x > 0 { x.to_string() } else { si_no.to_owned() });
    let e = Rc::new(Editor {
        id, nombre: RefCell::new(nombre), de: RefCell::new(de(&r.scope, &["artist", "genre", "folder"], "all")), cual: RefCell::new(r.scope_value.clone().unwrap_or_default()),
        orden: RefCell::new(de(&r.order, &["least", "recent", "added", "random", "album"], "plays")),
        si: [r.favorites_only, r.not_played_days > 0, r.min_plays > 0, r.added_days > 0, r.year_from > 0 || r.year_to > 0].map(Cell::new),
        cajas: [n(r.not_played_days, "30"), n(r.min_plays, "5"), n(r.added_days, "30"), n(r.year_from, "2000"), n(r.year_to, "2010"), RefCell::new(r.limit.to_string())],
        hay: Default::default(), saldria: Default::default(), sugeridas: RefCell::new(lista(vec![])),
    });
    e.elecciones();
    e.sugiere();
    e.cuenta();
    let nodo = match motor::xaml::leer(DISEÑO, &mut v.a.nombres) { Ok(n) => Rc::new(n), Err(x) => return mando::informa(v, "No se pudo abrir", &format!("{x:?}")) };
    v.cierra_menus();
    let raiz = v.a.anade_con(v.raiz, &nodo, V::Modelo(e.clone() as Rc<dyn Modelo>));
    ABIERTA.set(Some((raiz, e, false)));
    if let Some(c) = v.a.con_nombre(raiz, "SmartCard") {
        v.abre_tarjeta(c);
    }
    if let Some(c) = v.a.con_nombre(raiz, "SmartName") {
        v.enfoca(Some(c));
        v.selecciona_todo(c);
    }
    v.a.cambia();
}
pub fn destruye(v: &mut Ventana) {
    if let Some((r, ..)) = ABIERTA.take() {
        v.a.quita(r);
        v.a.cambia();
    }
}
fn cierra(v: &mut Ventana) {
    let Some(r) = ABIERTA.with_borrow_mut(|a| a.as_mut().map(|a| { a.2 = true; a.0 })) else { return };
    v.enfoca(None);
    if v.a.con_nombre(r, "SmartCard").is_none_or(|c| !v.cierra_tarjeta(c, CERRADA)) {
        destruye(v);
    }
}
fn acepta(v: &mut Ventana) {
    let Some((raiz, e)) = ABIERTA.with_borrow(|a| a.as_ref().map(|a| (a.0, a.1.clone()))) else { return };
    let r = e.reglas();
    if r.scope != "all" && r.scope_value.is_none() {
        let c = v.a.con_nombre(raiz, "SmartScope");
        return v.enfoca(c);
    }
    cierra(v);
    let a = app();
    let nombre = Some(e.nombre.borrow().trim().to_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Playlist inteligente".into());
    match &e.id {
        None => {
            let id = a.casa(|c| c.cambiar_usuario(|u, _| u.crear_playlist(&nombre, [], Some(r))));
            a.nucleo.refrescar_lista(&id, true);
            let n = a.con_usuario(|u| u.playlist(&id).map_or(0, |p| p.len()));
            a.mira_playlists();
            toast(v, format!("Playlist inteligente «{nombre}» creada: {n} canciones"));
            ve_a(v, &format!("playlist:{id}"));
        }
        Some(id) => {
            a.casa(|c| c.cambiar_usuario(|u, _| { u.renombrar_playlist(id, &nombre); u.poner_reglas(id, r) }));
            a.nucleo.refrescar_lista(id, true);
            a.mira_playlists();
            mando::olvida_tapa(v, &format!("p:{id}"));
            mando::rehace_si(v, &format!("playlist:{id}"));
        }
    }
    v.a.cambia();
}

/// Dice si era suyo.
pub fn evento(v: &mut Ventana, i: Id, maneja: &str) -> bool {
    match maneja {
        "Smart_Ok" => acepta(v),
        "Smart_Cancel" => cierra(v),
        "Smart_Pick" => {
            let (V::Modelo(m), Some((raiz, e))) = (v.a.datos(i), ABIERTA.with_borrow(|a| a.as_ref().map(|a| (a.0, a.1.clone())))) else { return true };
            e.pon("Cual", m.dame("Entero"));
            let c = v.a.con_nombre(raiz, "SmartScope");
            v.enfoca(c);
            v.a.cambia();
        }
        _ => return false,
    }
    true
}
pub fn tecla(v: &mut Ventana, k: VIRTUAL_KEY) -> bool {
    match k { VK_RETURN => acepta(v), VK_ESCAPE => cierra(v), _ => return false }
    true
}
