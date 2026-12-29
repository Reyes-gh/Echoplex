//! De dónde sale la letra de una canción: enseña su archivo, lo que ha dado LRCLIB y una dirección propia, y deja elegir.
use crate::app::app;
use crate::mando::{self, toast};
use crate::modelos::t;
use datos::letras::{Linea, Propia};
use motor::arbol::{Id, Modelo, V};
use motor::ventana::Ventana;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use union_echoplex::letra::{DeLrclib, Fuente, elegir, eleccion};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const DISEÑO: &str = include_str!("origen.xaml");
pub const CERRADA: u32 = 904;

/// Lo que hay en la dirección escrita.
#[derive(Default)]
enum Bajada {
    #[default]
    Sin,
    Bajando,
    Bien(Vec<Linea>),
    Mal(String),
}
struct Modal {
    /// Lo que se baja en otro hilo llega con el número de su ventana: si ya es otra, no vale.
    vez: u32,
    ruta: String,
    cancion: String,
    internet: bool,
    /// Está solo en OneDrive: no se sabe si trae letra en las etiquetas.
    nube: bool,
    /// Se ha cambiado algo: sin tocar nada, Guardar lo deja todo como estaba.
    tocado: Cell<bool>,
    /// `None`: todavía no se sabe cuál se usa.
    de: Cell<Option<Fuente>>,
    propia: RefCell<Option<Propia>>,
    lrclib: RefCell<Option<DeLrclib>>,
    url: RefCell<String>,
    bajada: RefCell<Bajada>,
    /// Cambia con cada dirección que se pide.
    pedida: Cell<u32>,
    /// Se le dio a Guardar antes de tener lo que hacía falta.
    guardar: Cell<bool>,
    /// Se ha vuelto a preguntar a LRCLIB: la que suena puede ser otra.
    otra: Cell<bool>,
}
thread_local! {
    static ABIERTO: RefCell<Option<(Id, Rc<Modal>, bool)>> = const { RefCell::new(None) };
    static VEZ: Cell<u32> = const { Cell::new(0) };
    /// Se lee una vez: cada lectura deja sus estilos en la memoria del motor.
    static LEIDO: RefCell<Option<Rc<motor::xaml::Nodo>>> = const { RefCell::new(None) };
}

fn ve(si: bool) -> V {
    t(if si { "Visible" } else { "Collapsed" })
}
fn reloj(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}
fn con_tiempos(l: &[Linea]) -> &'static str {
    if l.first().is_some_and(|l| l.ms.is_some()) { "sincronizada" } else { "sin tiempos" }
}
/// La letra entera, con su hora delante si la tiene.
fn texto(l: &[Linea]) -> String {
    let v: Vec<String> = l.iter().map(|l| match l.ms { Some(m) => format!("{}   {}", reloj(m as f64 / 1e3), l.texto), None => l.texto.clone() }).collect();
    v.join("\n")
}

impl Modal {
    fn suya(&self) -> bool {
        self.propia.borrow().as_ref().is_some_and(|p| !p.lineas.is_empty())
    }
    fn vista(&self) -> String {
        let lee = |l: &[Linea], nada: &str| if l.is_empty() { nada.to_owned() } else { texto(l) };
        match self.de.get() {
            None => "Buscando la letra…".into(),
            Some(Fuente::Archivo) => match &*self.propia.borrow() { None => "Leyendo el archivo…".into(), Some(p) => lee(&p.lineas, "Sin letra que mostrar.") },
            Some(Fuente::Lrclib) => match &*self.lrclib.borrow() { None => "Buscando la letra en LRCLIB…".into(), Some(x) => lee(&x.lineas, "Sin letra que mostrar.") },
            Some(Fuente::Url) => match &*self.bajada.borrow() {
                Bajada::Sin => "Pega la dirección y pulsa Cargar para ver la letra.".into(),
                Bajada::Bajando => "Cargando la letra…".into(),
                Bajada::Bien(l) => texto(l),
                Bajada::Mal(_) => "Sin letra que mostrar.".into(),
            },
        }
    }
    fn archivo(&self) -> (String, String, String) {
        let p = self.propia.borrow();
        let Some(p) = &*p else { return ("Leyendo el archivo…".into(), String::new(), String::new()) };
        match &p.lrc {
            Some(l) => {
                let vacio = p.lineas.is_empty() || p.de_etiquetas;
                let nota = if p.de_etiquetas { "Está vacío: se usa la letra guardada dentro de la canción.".to_owned() } else if vacio { "No tiene ninguna letra dentro.".into() } else { datos::rutas::padre(l).unwrap_or("").to_owned() };
                (datos::rutas::nombre(l).to_owned(), nota, l.clone())
            }
            None if p.de_etiquetas => ("No tiene .lrc".into(), "Se usa la letra guardada dentro de la canción.".into(), String::new()),
            None => ("No tiene".into(), String::new(), String::new()),
        }
    }
    fn de_lrclib(&self) -> (String, String) {
        if !self.internet {
            return ("La búsqueda de letras en internet está desactivada.".into(), "Se activa en Ajustes → Letras.".into());
        }
        let x = self.lrclib.borrow();
        let Some(x) = &*x else { return ("Buscando…".into(), String::new()) };
        if x.lineas.is_empty() {
            return (x.motivo.clone().unwrap_or_else(|| "No tiene la letra de esta canción.".into()), String::new());
        }
        let Some(e) = &x.entrada else { return ("Hay letra, pero no se ha podido saber de qué canción es.".into(), con_tiempos(&x.lineas).into()) };
        let nota: Vec<String> = [Some(e.album.clone()).filter(|a| !a.is_empty()), e.duration.map(reloj), Some(con_tiempos(&x.lineas).into()), Some(format!("n.º {}", e.id))].into_iter().flatten().collect();
        (format!("{} — {}", e.title, e.artist), nota.join(" · "))
    }
}
impl Modelo for Modal {
    fn dame(&self, p: &str) -> V {
        let es = |f: Fuente| (self.de.get() == Some(f)).into();
        let nota = |s: String| if s.is_empty() { V::Nada } else { t(s) };
        match p {
            "Cancion" => t(&self.cancion),
            "Es_archivo" => es(Fuente::Archivo),
            "Es_lrclib" => es(Fuente::Lrclib),
            "Es_url" => es(Fuente::Url),
            "HayArchivo" => self.suya().into(),
            "HayLrclib" => self.internet.into(),
            "ArchivoDato" => t(self.archivo().0),
            "ArchivoNota" => nota(self.archivo().1),
            "ArchivoRuta" => nota(self.archivo().2),
            "VeArchivo" => ve(self.propia.borrow().as_ref().is_some_and(|p| p.lrc.is_some())),
            "LrclibDato" => t(self.de_lrclib().0),
            "LrclibNota" => nota(self.de_lrclib().1),
            "VeLrclib" => ve(self.lrclib.borrow().as_ref().is_some_and(|x| x.entrada.is_some())),
            "VeBuscar" => ve(self.internet && self.lrclib.borrow().is_some()),
            "Url" => t(&*self.url.borrow()),
            "UrlMal" => matches!(*self.bajada.borrow(), Bajada::Mal(_)).into(),
            "UrlEstado" => match &*self.bajada.borrow() {
                Bajada::Sin => V::Nada,
                Bajada::Bajando => t("Cargando…"),
                Bajada::Bien(l) => t(format!("Letra cargada: {} líneas, {}.", l.len(), con_tiempos(l))),
                Bajada::Mal(x) => t(x),
            },
            "Vista" => t(self.vista()),
            _ => V::Nada,
        }
    }
    fn pon(&self, p: &str, v: V) {
        let f = match p {
            "Es_archivo" => Fuente::Archivo,
            "Es_lrclib" => Fuente::Lrclib,
            "Es_url" => Fuente::Url,
            "Url" => {
                let x = v.texto();
                if *x != **self.url.borrow() {
                    x.as_ref().clone_into(&mut self.url.borrow_mut());
                    self.pedida.set(self.pedida.get() + 1);
                    self.bajada.replace(Bajada::Sin);
                    self.guardar.set(false);
                    self.de.set(Some(Fuente::Url));
                    self.tocado.set(true);
                }
                return;
            }
            _ => return,
        };
        if v.si() {
            self.guardar.set(false);
            self.tocado.set(true);
            self.de.set(Some(f));
        }
    }
}

pub fn abierta() -> bool {
    ABIERTO.with_borrow(|a| a.as_ref().is_some_and(|a| !a.2))
}
fn este(vez: u32) -> Option<Rc<Modal>> {
    ABIERTO.with_borrow(|a| a.as_ref().filter(|a| !a.2 && a.1.vez == vez).map(|a| a.1.clone()))
}
fn ahora() -> Option<Rc<Modal>> {
    ABIERTO.with_borrow(|a| a.as_ref().filter(|a| !a.2).map(|a| a.1.clone()))
}
fn en_otro_hilo(f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name("origen".into()).stack_size(512 << 10).spawn(f);
}

pub fn abre(v: &mut Ventana, n: u32) {
    destruye(v);
    let a = app();
    let (ruta, nube, cancion) = a.con_biblioteca(|b| (b.ruta(n), b.cancion(n).es(datos::cancion::marca::NUBE), [b.titulo(n), b.artista(n)].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" — ")));
    let (elegida, url, internet) = { let s = a.ajustes.borrow(); let (de, url) = eleccion(&s, &ruta); (de, url.unwrap_or_default(), s.online_lyrics) };
    let vez = VEZ.get() + 1;
    VEZ.set(vez);
    let m = Rc::new(Modal {
        vez, ruta: ruta.clone(), cancion, internet, nube, tocado: Cell::new(false), de: Cell::new(elegida.filter(|f| *f != Fuente::Lrclib || internet)), propia: Default::default(), lrclib: Default::default(), url: RefCell::new(url.clone()), bajada: Default::default(),
        pedida: Cell::new(0), guardar: Cell::new(false), otra: Cell::new(false),
    });
    let nodo = match LEIDO.with_borrow(Clone::clone) {
        Some(n) => n,
        None => match motor::xaml::leer(DISEÑO, &mut v.a.nombres) { Ok(n) => Rc::new(n), Err(x) => return mando::informa(v, "No se pudo abrir", &format!("{x:?}")) },
    };
    LEIDO.set(Some(nodo.clone()));
    v.cierra_menus();
    let raiz = v.a.anade_con(v.raiz, &nodo, V::Modelo(m.clone() as Rc<dyn Modelo>));
    ABIERTO.set(Some((raiz, m.clone(), false)));
    if let Some(c) = v.a.con_nombre(raiz, "OrigenCard") {
        v.abre_tarjeta(c);
    }
    v.enfoca(None);
    v.a.cambia();
    let (nucleo, buzon) = (a.nucleo.clone(), a.buzon.clone());
    en_otro_hilo(move || {
        let p = nucleo.letra_propia(&ruta);
        buzon.vuelve(move |v| {
            let Some(m) = este(vez) else { return };
            // sin nada elegido se usa la suya y, si no tiene, la de LRCLIB
            if m.de.get().is_none() {
                m.de.set(Some(if p.lineas.is_empty() && m.internet { Fuente::Lrclib } else { Fuente::Archivo }));
            }
            m.propia.replace(Some(p));
            llegado(v, &m);
        });
    });
    if internet {
        pregunta(&m, false);
    }
    if !url.is_empty() {
        carga(&m, false);
    }
}
/// Pregunta a LRCLIB (o mira lo guardado) y dice qué canción ha cogido.
fn pregunta(m: &Modal, de_nuevo: bool) {
    let (a, vez, ruta) = (app(), m.vez, m.ruta.clone());
    let (nucleo, buzon) = (a.nucleo.clone(), a.buzon.clone());
    m.lrclib.replace(None);
    en_otro_hilo(move || {
        if de_nuevo {
            nucleo.olvidar_letra(&ruta);
        }
        let x = nucleo.letra_de_lrclib(&ruta, true);
        buzon.vuelve(move |v| if let Some(m) = este(vez) { m.lrclib.replace(Some(x)); v.a.cambia() });
    });
}
fn carga(m: &Modal, de_nuevo: bool) {
    let a = app();
    let url = m.url.borrow().trim().to_owned();
    let pedida = m.pedida.get() + 1;
    m.pedida.set(pedida);
    if url.is_empty() {
        m.guardar.set(false);
        m.bajada.replace(Bajada::Mal("Falta la dirección.".into()));
        return;
    }
    m.bajada.replace(Bajada::Bajando);
    let (nucleo, buzon, vez) = (a.nucleo.clone(), a.buzon.clone(), m.vez);
    en_otro_hilo(move || {
        let r = nucleo.letra_de_url(&url, de_nuevo);
        buzon.vuelve(move |v| {
            let Some(m) = este(vez).filter(|m| m.pedida.get() == pedida) else { return };
            m.bajada.replace(match r { Ok(l) => Bajada::Bien(l), Err(x) => { m.guardar.set(false); Bajada::Mal(x) } });
            llegado(v, &m);
        });
    });
}
fn llegado(v: &mut Ventana, m: &Rc<Modal>) {
    v.a.cambia();
    if m.guardar.get() {
        guarda(v);
    }
}

pub fn destruye(v: &mut Ventana) {
    if let Some((r, ..)) = ABIERTO.take() {
        v.a.quita(r);
        v.a.cambia();
    }
}
fn cierra(v: &mut Ventana, cambiada: bool) {
    let Some((r, m)) = ABIERTO.with_borrow_mut(|a| a.as_mut().filter(|a| !a.2).map(|a| { a.2 = true; (a.0, a.1.clone()) })) else { return };
    v.enfoca(None);
    if v.a.con_nombre(r, "OrigenCard").is_none_or(|c| !v.cierra_tarjeta(c, CERRADA)) {
        destruye(v);
    }
    let a = app();
    let suena = a.actual.get().is_some_and(|n| a.con_biblioteca(|b| b.ruta(n)) == m.ruta);
    if suena && (cambiada || m.otra.get()) {
        crate::letras::pide(v);
    }
}
fn guarda(v: &mut Ventana) {
    let Some(m) = ahora() else { return };
    m.guardar.set(false);
    let lista = m.propia.borrow().is_some();
    let Some(mut de) = m.de.get().filter(|_| lista) else { m.guardar.set(true); return };
    if !m.tocado.get() {
        return cierra(v, false);
    }
    let a = app();
    let antes = eleccion(&a.ajustes.borrow(), &m.ruta);
    // dejar la caja vacía quita la que había
    let quita = de == Fuente::Url && antes.1.is_some() && m.url.borrow().trim().is_empty();
    if quita {
        de = Fuente::Archivo;
    }
    if de == Fuente::Url {
        match &*m.bajada.borrow() {
            Bajada::Bien(_) => {}
            Bajada::Bajando => { m.guardar.set(true); return }
            _ => {
                m.guardar.set(true);
                let m = m.clone();
                app().despues(move |v| { m.otra.set(true); carga(&m, true); v.a.cambia() });
                return;
            }
        }
    }
    let (suya, url) = (m.suya() || m.nube, m.url.borrow().trim().to_owned());
    a.cambia_ajustes(|x| elegir(x, &m.ruta, de, suya, &url));
    let ya = eleccion(&a.ajustes.borrow(), &m.ruta);
    let cambiada = antes.0 != ya.0 || (ya.0 == Some(Fuente::Url) && antes.1 != ya.1);
    cierra(v, cambiada);
    if cambiada {
        toast(v, match de { _ if quita => "Se ha quitado tu URL", Fuente::Archivo => "Se usa la letra de la canción", Fuente::Lrclib => "Se usa la letra de LRCLIB", Fuente::Url => "Se usa la letra de tu URL" });
    }
}

/// Dice si era suyo.
pub fn evento(v: &mut Ventana, maneja: &str) -> bool {
    if !maneja.starts_with("Origen_") {
        return false;
    }
    let Some(m) = ahora() else { return true };
    match maneja {
        "Origen_Guarda" => guarda(v),
        "Origen_Cancela" => cierra(v, false),
        "Origen_Carga" => {
            m.de.set(Some(Fuente::Url));
            m.tocado.set(true);
            m.otra.set(true);
            if !matches!(*m.bajada.borrow(), Bajada::Bajando) {
                app().despues(move |v| { carga(&m, true); v.a.cambia() });
            }
        }
        "Origen_Busca" => { m.otra.set(true); pregunta(&m, true) }
        "Origen_VeArchivo" => if let Some(l) = m.propia.borrow().as_ref().and_then(|p| p.lrc.as_ref()) { mando::enlaza_archivo(v, l, true) },
        "Origen_VeLrclib" => if let Some(e) = m.lrclib.borrow().as_ref().and_then(|x| x.entrada.as_ref()) { mando::abre_web(&e.page()) },
        _ => {}
    }
    v.a.cambia();
    true
}
pub fn tecla(v: &mut Ventana, k: VIRTUAL_KEY) -> bool {
    // con el tabulador en otro botón, Intro es ese botón
    let en_boton = v.con_foco().is_some_and(|f| v.a.nombres.texto(v.a.e(f).nodo.tipo) == "Button" && v.a.con_nombre(v.raiz, "OrigenCarga") != Some(f));
    match k { VK_RETURN if en_boton => return false, VK_RETURN => guarda(v), VK_ESCAPE => cierra(v, false), _ => return false }
    v.a.cambia();
    true
}
