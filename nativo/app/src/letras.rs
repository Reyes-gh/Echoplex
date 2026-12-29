//! La letra de la que suena: se busca en otro hilo y se ilumina con la música.
use crate::app::{app, hora};
use crate::modelos::{lista, t};
use datos::ajustes::{de_ruta, poner_ruta};
use datos::letras::Linea;
use motor::arbol::{Modelo, V};
use motor::ventana::Ventana;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub struct Letras {
    /// Se puede volver a buscar en internet.
    otra_vez: Cell<bool>,
    lineas: RefCell<Vec<Rc<Verso>>>,
    v: RefCell<V>,
    estado: RefCell<Option<String>>,
    de_internet: Cell<bool>,
    /// La que se ilumina.
    pub activa: Cell<Option<usize>>,
    pub desfase: Cell<f64>,
    /// La próxima vez se coloca sin deslizarse: se acaba de abrir o la ventana vuelve de no verse.
    pub directa: Cell<bool>,
    /// De qué petición es lo que se espera.
    turno: Cell<u32>,
}
impl Default for Letras {
    fn default() -> Self {
        Self { lineas: Default::default(), v: RefCell::new(lista(vec![])), estado: Default::default(), de_internet: Cell::new(false), otra_vez: Cell::new(false), activa: Cell::new(None), desfase: Cell::new(0.0), directa: Cell::new(false), turno: Cell::new(0) }
    }
}

pub struct Verso {
    i: usize,
    ms: Option<u32>,
    texto: String,
}
impl Modelo for Verso {
    fn tipo(&self) -> &str {
        "LyricLine"
    }
    fn dame(&self, p: &str) -> V {
        match p {
            "Text" => t(&self.texto),
            "Ms" => self.ms.map_or(V::Nada, |m| V::Num(m as f64)),
            "Emphasis" => V::Num(match app().letras.activa.get() { Some(a) if a == self.i => 1.0, Some(a) if self.i < a => 0.55, _ => 0.4 }),
            _ => V::Nada,
        }
    }
}

impl Letras {
    pub fn dame(&self, p: &str) -> Option<V> {
        Some(match p {
            "Lyrics" => self.v.borrow().clone(),
            "HasLyrics" => (!self.lineas.borrow().is_empty()).into(),
            "LyricsSynced" => self.con_tiempo().into(),
            "LyricsStatus" => self.estado.borrow().as_ref().map_or(V::Nada, t),
            "LyricsFromOnline" => self.de_internet.get().into(),
            "ActiveLyric" => self.activa.get().and_then(|i| self.lineas.borrow().get(i).cloned()).map_or(V::Nada, |l| V::Modelo(l)),
            "CanRetryLyrics" => self.otra_vez.get().into(),
            "LyricsRetryInfo" => t(self.explica()),
            "HasLyricsOffset" => (self.desfase.get().abs() >= 0.005).into(),
            "LyricsOffsetText" => {
                let d = self.desfase.get();
                t(if d.abs() < 0.005 { "0,0 s".into() } else { format!("{}{} s", if d > 0.0 { "+" } else { "−" }, format!("{:.1}", d.abs()).replace('.', ",")) })
            }
            _ => return None,
        })
    }
    /// Para qué sirve volver a buscarla.
    pub fn explica(&self) -> &'static str {
        if self.de_internet.get() {
            "Si la letra de LRCLIB no es la de esta versión de la canción (la de otro álbum, más corta o más larga), este botón olvida la guardada y la busca otra vez."
        } else {
            "A veces, al buscar la letra y no encontrarla, se guarda vacía y no se vuelve a intentar hasta dentro de 7 días. Con este botón se vuelve a buscar al momento."
        }
    }
    pub fn con_tiempo(&self) -> bool {
        self.lineas.borrow().first().is_some_and(|l| l.ms.is_some())
    }
    fn pon(&self, v: Option<Vec<Linea>>, de_internet: bool) {
        let v: Vec<_> = v.unwrap_or_default().into_iter().enumerate().map(|(i, l)| Rc::new(Verso { i, ms: l.ms, texto: l.texto })).collect();
        *self.v.borrow_mut() = lista(v.iter().map(|l| V::Modelo(l.clone())).collect());
        self.de_internet.set(de_internet && !v.is_empty());
        *self.lineas.borrow_mut() = v;
        self.activa.set(None);
    }
    /// Qué línea toca a esa hora, y cuántos segundos faltan para la siguiente.
    pub fn sigue(&self, segundos: f64) -> (Option<usize>, Option<f64>) {
        let l = self.lineas.borrow();
        let ms = (segundos + 0.25 + self.desfase.get()) * 1000.0;
        let n = l.partition_point(|x| x.ms.is_some_and(|m| m as f64 <= ms));
        (n.checked_sub(1), l.get(n).and_then(|x| x.ms).map(|m| (m as f64 - ms) / 1000.0))
    }
}

/// Dentro de `ms`, la lleva directamente a la línea que suena.
pub fn coloca(v: &mut Ventana, ms: f64) {
    app().letras.directa.set(true);
    v.dentro_de(ms, hora::LETRA);
}

/// Busca la de la canción que suena: primero la suya y, si se quiere, en internet.
pub fn pide(v: &mut Ventana) {
    let a = app();
    let l = &a.letras;
    l.turno.set(l.turno.get() + 1);
    l.pon(None, false);
    *l.estado.borrow_mut() = None;
    v.ya_no(hora::LETRA);
    // la letra nueva empieza desde arriba
    if let Some(s) = crate::mando::id(v, "FullLyricsScroll") {
        v.desliza_en(s, 0.0, 0.0);
    }
    crate::completa::coloca(v);
    v.a.cambia();
    let Some(n) = a.actual.get() else { return };
    let (ruta, nube) = a.con_biblioteca(|b| (b.ruta(n), crate::app::es_nube(b, n)));
    l.desfase.set(de_ruta(&a.ajustes.borrow().lyric_offsets, &ruta).copied().unwrap_or(0.0));
    l.otra_vez.set(false);
    let sigue = a.rep.la_siguiente().and_then(|s| a.nucleo.cancion_de(s)).map(|x| x.1).filter(|s| *s != n).and_then(|s| a.con_biblioteca(|b| (b.cancion(s).es(datos::cancion::marca::LEIDA)).then(|| (b.ruta(s), crate::app::es_nube(b, s)))));
    let (turno, nucleo, buzon, internet) = (l.turno.get(), a.nucleo.clone(), a.buzon.clone(), a.ajustes.borrow().online_lyrics);
    let _ = std::thread::Builder::new().name("letra".into()).stack_size(512 << 10).spawn(move || {
        let suya = datos::letras::cargar(&ruta, nube, &nucleo.linea).filter(|v| !v.is_empty());
        if suya.is_some() || !internet {
            buzon.vuelve(move |v| llega(v, turno, suya, false, None));
            if let (Some((ruta, nube)), true) = (sigue, internet) && datos::letras::cargar(&ruta, nube, &nucleo.linea).is_none_or(|v| v.is_empty()) {
                let _ = nucleo.letra_de_internet(&ruta);
            }
            return;
        }
        buzon.vuelve(move |v| llega(v, turno, None, false, Some("Buscando la letra en LRCLIB…")));
        let r = nucleo.letra_de_internet(&ruta);
        buzon.vuelve(move |v| {
            let (l, nada, otra_vez) = match r { Ok(l) => (Some(l), None, true), Err((x, si)) => (None, Some(x), si) };
            if app().letras.turno.get() == turno { app().letras.otra_vez.set(otra_vez); }
            llega(v, turno, l, true, nada.as_deref())
        });
        // la de la siguiente, si no trae la suya: queda guardada y al empezar sale al momento
        if let Some((ruta, nube)) = sigue && datos::letras::cargar(&ruta, nube, &nucleo.linea).is_none_or(|v| v.is_empty()) {
            let _ = nucleo.letra_de_internet(&ruta);
        }
    });
}
fn llega(v: &mut Ventana, turno: u32, l: Option<Vec<Linea>>, de_internet: bool, estado: Option<&str>) {
    let a = app();
    if a.letras.turno.get() != turno {
        return;
    }
    a.letras.pon(l, de_internet);
    *a.letras.estado.borrow_mut() = estado.map(Into::into);
    crate::completa::coloca(v);
    v.a.cambia();
    v.dentro_de(0.0, hora::LETRA);
}

/// Olvida la guardada y pregunta ya.
pub fn otra_vez(v: &mut Ventana) {
    let a = app();
    let Some(n) = a.actual.get().filter(|_| a.ajustes.borrow().online_lyrics) else { return };
    a.nucleo.olvidar_letra(&a.con_biblioteca(|b| b.ruta(n)));
    pide(v);
}
pub fn desfasa(v: &mut Ventana, segundos: f64) {
    let a = app();
    let Some(n) = a.actual.get() else { return };
    let s = (segundos.clamp(-30.0, 30.0) * 100.0).round() / 100.0;
    a.letras.desfase.set(s);
    let ruta = a.con_biblioteca(|b| b.ruta(n));
    a.cambia_ajustes(|x| { poner_ruta(&mut x.lyric_offsets, &ruta, (s.abs() >= 0.005).then_some(s)); });
    v.a.cambia();
    v.dentro_de(0.0, hora::LETRA);
}
