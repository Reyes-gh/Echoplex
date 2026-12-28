//! El estado de la app, lo que el diseño lee de ella y lo que se puede hacer. Vive lo que el programa, en el hilo de la ventana.
use crate::arbol::Nudo;
use crate::letras::Letras;
use crate::modelos::*;
use crate::paginas::{Cuerpo, Destino, Pag};
use crate::tapas::Sin;
use audio::reproductor::{Estado, Repetir, Reproductor};
use datos::Biblioteca;
use datos::ajustes::Ajustes;
use datos::biblioteca::{NINGUNA, RUTA_TODA};
use datos::cancion::marca;
use datos::formato;
use motor::arbol::{Modelo, V};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use union_echoplex::{Aviso, Casa, Nucleo};

/// Horas que se piden a la ventana.
pub mod hora {
    pub const TOAST: u32 = 1;
    pub const RELOJ: u32 = 2;
    pub const VISTA: u32 = 3;
    pub const SUENO: u32 = 4;
    pub const TAMANO: u32 = 5;
    pub const LETRA: u32 = 6;
    pub const BAJA: u32 = 7;
    pub const QUIETO: u32 = 8;
    pub const REPOSO: u32 = 9;
    pub const AJ_CURVA: u32 = 20;
}

pub type Accion = Box<dyn Fn(&mut motor::ventana::Ventana)>;
/// Lo que se hace en otro hilo y vuelve al de la ventana.
pub type Vuelta = Box<dyn FnOnce(&mut motor::ventana::Ventana) + Send>;

/// Lo que otros hilos dejan para la ventana.
#[derive(Default)]
pub struct Buzon {
    pub avisos: Mutex<Vec<Aviso>>,
    pub vueltas: Mutex<Vec<Vuelta>>,
    pub hwnd: std::sync::atomic::AtomicIsize,
}
impl Buzon {
    pub fn despierta(&self) {
        let h = self.hwnd.load(std::sync::atomic::Ordering::Acquire);
        if h != 0 {
            motor::ventana::avisa_a(h);
        }
    }
    pub fn vuelve(&self, f: impl FnOnce(&mut motor::ventana::Ventana) + Send + 'static) {
        self.vueltas.lock().unwrap().push(Box::new(f));
        self.despierta();
    }
}

pub struct App {
    casa: RefCell<Option<Casa>>,
    pub nucleo: Arc<Nucleo>,
    pub rep: Arc<Reproductor>,
    pub buzon: Arc<Buzon>,
    pub sin: Arc<Mutex<Sin>>,
    pub ajustes: RefCell<Ajustes>,
    pub est: RefCell<Estado>,
    /// La que suena, si sigue en la biblioteca.
    pub actual: Cell<Option<u32>>,
    pub cancion: RefCell<V>,
    pub cola: RefCell<(V, V)>,
    pub cargada: Cell<bool>,
    pub falta_carpeta: Cell<bool>,
    pub estado: RefCell<String>,
    pub escaneando: Cell<bool>,
    pub pagina: RefCell<Option<Rc<Pag>>>,
    pub atras: RefCell<Vec<Rc<Pag>>>,
    pub adelante: RefCell<Vec<Rc<Pag>>>,
    /// Cambia con cada biblioteca: las páginas de antes se rehacen al volver a ellas.
    pub vuelta: Cell<u32>,
    pub columnas: Cell<usize>,
    pub ancho_inicio: Cell<usize>,
    pub toast: RefCell<Option<String>>,
    pub sueno: Cell<Option<Sueno>>,
    pub nudos: RefCell<Vec<Rc<Nudo>>>,
    pub abiertas: RefCell<HashSet<String>>,
    pub elegida: RefCell<Option<String>>,
    /// Carpetas enteras en la nube, por su número.
    pub en_la_nube: RefCell<Vec<bool>>,
    pub playlists: RefCell<V>,
    pub letras: Letras,
    pub completa: crate::completa::Completa,
    pub volumen: V,
    pub detalles: RefCell<V>,
    /// La forma de onda de la que suena.
    pub onda: RefCell<V>,
    /// Cómo es el sonido de la que suena (su ruta, y None si aún se está leyendo).
    pub tecnica: RefCell<(String, Option<datos::etiquetas::Tecnica>)>,
    pub acciones: RefCell<Vec<Accion>>,
    /// Lo que pide un dato al cambiar (el árbol, un interruptor): se hace al volver a la ventana.
    pub luego: RefCell<Vec<Accion>>,
    pub busca: RefCell<Option<datos::busqueda::Buscador>>,
    pub color: RefCell<HashMap<String, [u32; 3]>>,
    pub extra: RefCell<HashMap<&'static str, V>>,
    pub yo: OnceCell<V>,
    pub jugador: OnceCell<V>,
    pub nav: OnceCell<V>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Sueno {
    /// A qué hora (ms de la ventana).
    A(f64),
    AlAcabar,
}

thread_local! { static APP: Cell<Option<&'static App>> = const { Cell::new(None) }; }
pub fn app() -> &'static App {
    APP.get().expect("la app aún no está abierta")
}

impl App {
    pub fn abre(casa: Casa, buzon: Arc<Buzon>, sin: Arc<Mutex<Sin>>) -> &'static App {
        let (nucleo, rep, ajustes) = (casa.nucleo(), casa.reproductor(), casa.ajustes());
        let a = Box::leak(Box::new(App {
            est: RefCell::new(rep.estado()), casa: RefCell::new(Some(casa)), nucleo, rep, buzon, sin, actual: Cell::new(None), cancion: RefCell::new(V::Nada),
            cola: RefCell::new((lista(vec![]), lista(vec![]))), cargada: Cell::new(false), falta_carpeta: Cell::new(ajustes.music_roots.is_empty()),
            estado: RefCell::new(if ajustes.music_roots.is_empty() { "Elige la carpeta donde tienes tu música." } else { "Cargando tu biblioteca…" }.into()),
            escaneando: Cell::new(false), pagina: RefCell::new(None), atras: Default::default(), adelante: Default::default(), vuelta: Cell::new(0), columnas: Cell::new(5),
            ancho_inicio: Cell::new(5), toast: Default::default(), sueno: Cell::new(None), nudos: Default::default(), abiertas: Default::default(),
            tecnica: Default::default(), onda: RefCell::new(V::Nada), elegida: Default::default(), en_la_nube: Default::default(), playlists: RefCell::new(lista(vec![])), letras: Letras::default(), completa: Default::default(), volumen: V::Modelo(Rc::new(crate::volumen::Volumen)), detalles: RefCell::new(lista(vec![])),
            acciones: Default::default(), luego: Default::default(), busca: Default::default(), color: Default::default(), extra: Default::default(), yo: OnceCell::new(), jugador: OnceCell::new(), nav: OnceCell::new(),
            ajustes: RefCell::new(ajustes),
        }));
        APP.set(Some(a));
        let _ = a.yo.set(V::Modelo(Rc::new(Principal)));
        let _ = a.jugador.set(V::Modelo(Rc::new(Jugador)));
        let _ = a.nav.set(V::Modelo(Rc::new(Accesos)));
        a
    }
    pub fn casa<R>(&self, f: impl FnOnce(&Casa) -> R) -> R {
        f(self.casa.borrow().as_ref().expect("ya cerrada"))
    }
    /// Lo guarda todo y para la música.
    pub fn cierra(&self) {
        if let Some(c) = self.casa.borrow_mut().take() {
            c.cerrar();
        }
    }
    pub fn con_biblioteca<R>(&self, f: impl FnOnce(&Biblioteca) -> R) -> R {
        f(&self.nucleo.biblioteca())
    }
    pub fn con_usuario<R>(&self, f: impl FnOnce(&datos::usuario::DatosUsuario) -> R) -> R {
        self.casa(|c| c.con_usuario(f))
    }
    pub fn cambia_ajustes(&self, f: impl FnOnce(&mut Ajustes)) {
        self.casa(|c| c.cambiar_ajustes(f));
        *self.ajustes.borrow_mut() = self.casa(|c| c.ajustes());
    }
    pub fn despues(&self, f: impl Fn(&mut motor::ventana::Ventana) + 'static) {
        self.luego.borrow_mut().push(Box::new(f));
        self.buzon.despierta();
    }

    /// La carátula de una canción (`s`), carpeta (`f`) o playlist (`p`), si no se sabe ya que no tiene.
    pub fn tapa(&self, tipo: char, px: u32, clave: &str) -> V {
        if self.sin.lock().unwrap().claves.contains(&format!("{tipo}:{clave}")) { V::Nada } else { t(format!("{tipo}{px}:{clave}")) }
    }
    pub fn tapa_actual(&self, px: u32) -> V {
        self.actual.get().map_or(V::Nada, |n| self.con_biblioteca(|b| self.tapa('s', px, &b.ruta(n))))
    }

    // ---------- páginas ----------

    pub fn pag(&self) -> Option<Rc<Pag>> {
        self.pagina.borrow().clone()
    }
    pub fn oscuro(&self) -> bool {
        datos::temas::tema(&self.ajustes.borrow().theme).oscuro
    }
    pub fn arriba(&self) -> bool {
        let a = self.ajustes.borrow();
        a.neoplex && a.neo_top_bar
    }

    fn acceso(&self) -> &'static str {
        use datos::paginas::Clase;
        match self.pagina.borrow().as_deref() {
            None => "home",
            Some(p) => match &p.cuerpo {
                Cuerpo::Canciones(c) => match c.p.clase {
                    Clase::Favoritas => "favorites",
                    Clase::Historial => "history",
                    Clase::Recientes => "recent",
                    Clase::Artista => "artists",
                    Clase::Album => "albums",
                    Clase::Genero => "genres",
                    Clase::Busqueda => "search",
                    Clase::Salud => "stats",
                    _ => "",
                },
                _ => match p.destino {
                    Destino::Artistas => "artists",
                    Destino::Carpetas => "folders",
                    Destino::Albumes => "albums",
                    Destino::Generos => "genres",
                    Destino::Buscar => "search",
                    Destino::Resumen | Destino::Salud => "stats",
                    _ => "home",
                },
            },
        }
    }

    // ---------- la que suena ----------

    /// Mira el reproductor. Dice si ha cambiado la canción.
    pub fn mira_reproductor(&self) -> bool {
        let e = self.rep.estado();
        let n = e.actual.and_then(|i| self.nucleo.cancion_de(i)).and_then(|(b, n)| {
            // la biblioteca de su número puede ser la de antes
            let ahora = self.nucleo.biblioteca();
            if Arc::ptr_eq(&b, &ahora) || b.version() == ahora.version() { Some(n) } else { ahora.buscar(&b.ruta(n)) }
        });
        *self.est.borrow_mut() = e;
        let cambia = n != self.actual.replace(n);
        if cambia {
            *self.cancion.borrow_mut() = n.map_or(V::Nada, |n| V::Modelo(Rc::new(Cancion(n))));
        }
        cambia
    }
    pub fn mira_cola(&self) {
        let de = |v: Vec<u64>, cola: bool| {
            lista(v.into_iter().enumerate().filter_map(|(i, x)| self.nucleo.cancion_de(x).map(|(_, n)| V::Modelo(Rc::new(EnCola { cancion: Cancion(n), id: x, puesto: i, cola })))).collect())
        };
        *self.cola.borrow_mut() = (de(self.rep.cola(), true), de(self.rep.proximas(), false));
    }
    /// Bitrate, frecuencia, profundidad y canales, para leer. Vacíos hasta que se sepan: lo lee otro hilo.
    pub fn sonido(&self, n: u32) -> [String; 4] {
        let (ruta, nube) = self.con_biblioteca(|b| (b.ruta(n), es_nube(b, n)));
        if self.tecnica.borrow().0 != ruta {
            *self.tecnica.borrow_mut() = (ruta.clone(), None);
            if !nube {
                let (nucleo, buzon) = (self.nucleo.clone(), self.buzon.clone());
                std::thread::spawn(move || {
                    let Some(x) = datos::etiquetas::tecnica(&ruta, &nucleo.linea) else { return };
                    buzon.vuelve(move |v| {
                        let a = app();
                        if a.tecnica.borrow().0 == ruta {
                            a.tecnica.borrow_mut().1 = Some(x);
                            crate::detalles(a);
                            v.a.cambia();
                        }
                    });
                });
            }
        }
        let x = self.tecnica.borrow().1.unwrap_or_default();
        let si = |n: u32, t: String| if n > 0 { t } else { String::new() };
        [
            si(x.kbps, format!("{} kbps", x.kbps)),
            si(x.hz, format!("{} kHz", ((x.hz as f64 / 100.0).round() / 10.0).to_string().replace('.', ","))),
            si(x.bits, format!("{} bits", x.bits)),
            match x.canales { 0 => String::new(), 1 => "Mono".into(), 2 => "Estéreo".into(), n => format!("{n} canales") },
        ]
    }
    pub fn mira_playlists(&self) {
        let v = self.con_usuario(|u| u.playlists().iter().map(|p| V::Modelo(Rc::new(Lista1 { id: p.id.clone(), nombre: p.nombre.clone(), lista: p.reglas.is_some() }) as Rc<dyn Modelo>)).collect());
        *self.playlists.borrow_mut() = lista(v);
    }

    // ---------- sonar ----------

    pub fn suena_contexto(&self, id: &str, mezclado: bool) {
        if !self.cargada.get() {
            return;
        }
        if let Some(p) = id.strip_prefix("playlist:") {
            self.nucleo.refrescar_lista(p, false);
        }
        if !mezclado && self.est.borrow().contexto == id && self.actual.get().is_some() {
            self.rep.sonar_o_pausar();
            return;
        }
        if mezclado {
            self.rep.poner_aleatorio(true);
        }
        self.casa(|c| c.sonar(id, None));
    }
    pub fn suena_cancion(&self, n: u32) {
        if self.actual.get() == Some(n) {
            self.rep.sonar_o_pausar();
            return;
        }
        let (ctx, nombre, v, i) = self.con_biblioteca(|b| {
            let c = b.cancion(n).carpeta;
            let v = b.canciones_bajo(c);
            let i = v.iter().position(|x| *x == n);
            (format!("folder:{}", b.ruta_carpeta(c)), b.nombre_visible(c), v, i)
        });
        self.casa(|c| c.sonar_canciones(&ctx, &nombre, &v, i.or(Some(0))));
    }
    pub fn suena_pagina(&self, p: &Pag, mezclado: bool) {
        let Cuerpo::Canciones(c) = &p.cuerpo else { return };
        if !mezclado && self.est.borrow().contexto == c.p.id && self.actual.get().is_some() {
            self.rep.sonar_o_pausar();
            return;
        }
        if mezclado {
            self.rep.poner_aleatorio(true);
        }
        let v = c.visibles.borrow().clone();
        self.casa(|k| k.sonar_canciones(&c.p.id, &p.titulo, &v, None));
    }
    pub fn suena_fila(&self, p: &Pag, indice: usize, n: u32) {
        let Cuerpo::Canciones(c) = &p.cuerpo else { return self.suena_cancion(n) };
        if self.actual.get() == Some(n) && self.est.borrow().contexto == c.p.id {
            self.rep.sonar_o_pausar();
            return;
        }
        let v = c.visibles.borrow().clone();
        let i = if v.get(indice) == Some(&n) { Some(indice) } else { v.iter().position(|x| *x == n) };
        match i {
            Some(i) => self.casa(|k| k.sonar_canciones(&c.p.id, &p.titulo, &v, Some(i))),
            None => self.casa(|k| k.sonar_canciones(&c.p.id, &p.titulo, &[n], Some(0))),
        };
    }
    pub fn suena_o_para(&self) {
        if self.actual.get().is_some() {
            self.rep.sonar_o_pausar();
        } else if let Some(p) = self.pag().filter(|p| matches!(&p.cuerpo, Cuerpo::Canciones(c) if !c.p.canciones.is_empty())) {
            self.suena_pagina(&p, false);
        } else {
            self.suena_contexto(&format!("folder:{RUTA_TODA}"), false);
        }
    }
    pub fn repite(&self) {
        let r = match self.est.borrow().repetir { Repetir::No => Repetir::Todo, Repetir::Todo => Repetir::Una, Repetir::Una => Repetir::No };
        self.rep.poner_repetir(r);
    }
    pub fn volumen(&self, v: f64) {
        let v = v.clamp(0.0, 1.0) as f32;
        {
            let mut e = self.est.borrow_mut();
            e.volumen = v;
            if e.mudo && v > 0.0 {
                e.mudo = false;
                self.rep.poner_mudo(false);
            }
        }
        self.rep.poner_volumen(v);
    }

    fn accesible(&self, k: &str) -> bool {
        let a = self.ajustes.borrow();
        !a.neoplex || !a.neo_hidden_nav.as_ref().is_some_and(|v| v.iter().any(|x| x == k))
    }
}

/// Lo que se enlaza con la ventana (`DataContext` de `MainWindow`).
struct Principal;
impl Modelo for Principal {
    fn tipo(&self) -> &str {
        "MainViewModel"
    }
    fn dame(&self, p: &str) -> V {
        let a = app();
        match p {
            "Player" => a.jugador.get().unwrap().clone(),
            "NavShown" => a.nav.get().unwrap().clone(),
            "CurrentPage" => a.pagina.borrow().clone().map_or(V::Nada, |p| V::Modelo(p)),
            "ActiveNav" => t(a.acceso()),
            "CanGoBack" => (!a.atras.borrow().is_empty()).into(),
            "CanGoForward" => (!a.adelante.borrow().is_empty()).into(),
            "IsDark" => a.oscuro().into(),
            "TopBarOn" => a.arriba().into(),
            "TopSearch" => a.extra.borrow().get("TopSearch").cloned().unwrap_or_else(|| "".into()),
            "ExploreOpen" => { let x = a.ajustes.borrow(); (!(x.neoplex && x.neo_explore_foldable && x.neo_explore_folded)).into() },
            "ExploreFoldable" => { let x = a.ajustes.borrow(); (x.neoplex && x.neo_explore_foldable).into() }
            "Volumen" => a.volumen.clone(),
            "MiniResizable" => { let x = a.ajustes.borrow(); (x.neoplex && x.neo_mini_resize).into() }
            "SidebarFit" => { let x = a.ajustes.borrow(); (x.neoplex && x.neo_sidebar_fit).into() }
            "Playlists" => a.playlists.borrow().clone(),
            "Folders" => lista_de_nudos(a),
            "IsScanning" => a.escaneando.get().into(),
            "IsLoading" => (!a.cargada.get()).into(),
            "NeedsFolder" => a.falta_carpeta.get().into(),
            "StatusText" => t(&*a.estado.borrow()),
            "ShowLocalFilter" => a.en_la_nube.borrow().iter().any(|x| *x).into(),
            "OnlyLocalFolders" => a.ajustes.borrow().only_local_folders.into(),
            "ShowRightPanel" => a.ajustes.borrow().show_right_panel.into(),
            "RightTab" => t(&a.ajustes.borrow().right_panel_tab),
            "QueueTabActive" | "LyricsTabActive" | "InfoTabActive" => {
                let x = a.ajustes.borrow();
                (x.show_right_panel && x.right_panel_tab == match p { "QueueTabActive" => "queue", "LyricsTabActive" => "lyrics", _ => "info" }).into()
            }
            "NowPlayingCover" => a.tapa_actual(640),
            "NowPlayingFormat" => a.actual.get().map_or(V::Nada, |n| {
                let [kbps, hz, bits, _] = a.sonido(n);
                t([a.con_biblioteca(|b| b.formato(n)), if bits.is_empty() { kbps } else { bits }, hz].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "))
            }),
            "ShowNowPlayingCard" => { let x = a.ajustes.borrow(); (x.neoplex && x.neo_now_playing && a.actual.get().is_some()).into() }
            // escondida no se pinta nada: no hace falta parar las barras
            "Away" => false.into(),
            "TileColumns" => num(if a.columnas.get() >= 5 { 4 } else { 2 }),
            "Toast" => a.toast.borrow().as_ref().map_or(V::Nada, t),
            "SleepActive" => a.sueno.get().is_some().into(),
            "ShowBigCover" => a.ajustes.borrow().show_big_cover.into(),
            "OnlineLyrics" => a.ajustes.borrow().online_lyrics.into(),
            "CurrentWaveform" => a.onda.borrow().clone(),
            "InfoItems" => a.detalles.borrow().clone(),
            _ => crate::actualiza::dame(p).or_else(|| crate::opciones_datos::dame(p)).or_else(|| a.letras.dame(p)).or_else(|| a.extra.borrow().get(p).cloned()).unwrap_or(V::Nada),
        }
    }
    fn pon(&self, p: &str, v: V) {
        let a = app();
        match p {
            "OnlyLocalFolders" => a.despues(move |w| crate::mando::solo_locales(w, v.si())),
            "OnlineLyrics" => { a.cambia_ajustes(|x| x.online_lyrics = v.si()); a.despues(|w| crate::letras::pide(w)) }
            "ShowBigCover" => a.cambia_ajustes(|x| x.show_big_cover = v.si()),
            "TopSearch" => { a.extra.borrow_mut().insert("TopSearch", v.clone()); a.despues(move |w| crate::mando::busca_arriba(w, &v.texto())) }
            _ => { crate::opciones_datos::pon_dato(p, &v); }
        }
    }
}

struct Accesos;
impl Modelo for Accesos {
    fn dame(&self, p: &str) -> V {
        app().accesible(p).into()
    }
}

struct Jugador;
impl Modelo for Jugador {
    fn tipo(&self) -> &str {
        "PlayerService"
    }
    fn dame(&self, p: &str) -> V {
        let a = app();
        let e = a.est.borrow();
        match p {
            "Current" => a.cancion.borrow().clone(),
            "IsPlaying" => e.sonando.into(),
            "Duration" => num(e.duracion.max(0.001)),
            "PlayGlyph" => t(if e.sonando { "\u{F8AE}" } else { "\u{F5B0}" }),
            "Shuffle" => e.aleatorio.into(),
            "RepeatGlyph" => t(if e.repetir == Repetir::Una { "\u{E8ED}" } else { "\u{E8EE}" }),
            "RepeatTip" => t(match e.repetir { Repetir::No => "Repetir: desactivado (Ctrl+R)", Repetir::Todo => "Repetir: toda la lista (Ctrl+R)", Repetir::Una => "Repetir: esta canción (Ctrl+R)" }),
            "IsRepeatOn" => (e.repetir != Repetir::No).into(),
            "Volume" => num(e.volumen),
            "VolumeGlyph" => t(if e.mudo || e.volumen <= 0.001 { "\u{E74F}" } else if e.volumen < 0.34 { "\u{E993}" } else if e.volumen < 0.67 { "\u{E994}" } else { "\u{E995}" }),
            "Error" => e.error.as_ref().map_or(V::Nada, t),
            "IsBuffering" => e.cargando.is_some().into(),
            "LoadingText" => e.cargando.as_ref().map_or(V::Nada, t),
            "OutputInfo" => t(&e.salida),
            "ExclusiveMode" => e.exclusivo.into(),
            "HasQueue" => e.hay_cola.into(),
            "QueueNext" => a.cola.borrow().0.clone(),
            "ContextNext" => a.cola.borrow().1.clone(),
            "ContextName" => if e.contexto_nombre.is_empty() { V::Nada } else { t(&e.contexto_nombre) },
            "AutoRadio" => e.radio_automatica.into(),
            _ => V::Nada,
        }
    }
    fn pon(&self, p: &str, v: V) {
        let a = app();
        match p {
            "Shuffle" => { a.est.borrow_mut().aleatorio = v.si(); a.rep.poner_aleatorio(v.si()); }
            "AutoRadio" => { a.est.borrow_mut().radio_automatica = v.si(); a.rep.poner_radio_automatica(v.si()); }
            "Volume" => a.volumen(v.num().unwrap_or(0.0)),
            _ => {}
        }
    }
}

/// Una de las que vienen después.
struct EnCola {
    cancion: Cancion,
    id: u64,
    puesto: usize,
    cola: bool,
}
impl Modelo for EnCola {
    fn tipo(&self) -> &str {
        "Song"
    }
    fn dame(&self, p: &str) -> V {
        match p {
            "Id" => t(self.id.to_string()),
            "Puesto" => num(self.puesto as u32),
            "Cola" => self.cola.into(),
            _ => self.cancion.dame(p),
        }
    }
}

/// Una playlist en el panel lateral.
struct Lista1 {
    id: String,
    nombre: String,
    lista: bool,
}
impl Modelo for Lista1 {
    fn tipo(&self) -> &str {
        "Playlist"
    }
    fn dame(&self, p: &str) -> V {
        let a = app();
        match p {
            "Id" => t(&self.id),
            "Name" => t(&self.nombre),
            "IsSmart" => self.lista.into(),
            "IsActive" => (a.actual.get().is_some() && a.est.borrow().contexto.strip_prefix("playlist:") == Some(&self.id)).into(),
            "IsDropTarget" => crate::arrastrar::sobre(&self.id).into(),
            "IsSelected" => matches!(a.pagina.borrow().as_deref(), Some(Pag { destino: Destino::Contexto(c), .. }) if c.strip_prefix("playlist:") == Some(&self.id)).into(),
            _ => false.into(),
        }
    }
}

fn lista_de_nudos(a: &App) -> V {
    let v = a.nudos.borrow();
    a.extra.borrow().get("Nudos").cloned().unwrap_or_else(|| lista(v.iter().filter(|n| !n.escondida()).map(|n| V::Modelo(n.clone())).collect()))
}

/// La lista del árbol se hace una vez por biblioteca (y por filtro): si no, se volvería a crear en cada pintado.
pub fn renueva_arbol(a: &App) {
    a.extra.borrow_mut().remove("Nudos");
    let l = lista_de_nudos(a);
    a.extra.borrow_mut().insert("Nudos", l);
}

/// «1.234 canciones · 98 álbumes».
pub fn cuenta(n: usize) -> String {
    formato::canciones(n)
}
pub fn quedan(ahora: &[u32], n: u32) -> Option<u32> {
    ahora.get(n as usize).copied().filter(|x| *x != NINGUNA)
}
pub fn es_nube(b: &Biblioteca, n: u32) -> bool {
    b.cancion(n).es(marca::NUBE)
}
