#![windows_subsystem = "windows"]
//! Echoplex: abre la biblioteca y la ventana, y reparte lo que pasa en ella.
mod actualiza;
mod app;
mod arbol;
mod arrastrar;
mod columnas;
mod completa;
mod inteligente;
mod ecualizador;
mod letras;
mod origen;
mod mando;
mod bandeja;
mod marco;
mod menus;
mod mini;
mod modelos;
mod onda;
mod opciones;
mod opciones_datos;
mod paginas;
mod sistema;
mod tapas;
mod volumen;

use app::{App, Buzon, app, hora};
use datos::ajustes::Ajustes;
use mando::{abre, id, pon, ve_a};
pub use marco::marco;
use modelos::{propiedad, t};
use motor::arbol::{Id, Modelo, V};
use motor::ventana::{Programa, Ventana};
use paginas::{Cuerpo, Destino, Pag};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use union_echoplex::{Aviso, Casa, Opciones};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, SetEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::HSTRING;

const PRINCIPAL: &str = include_str!(concat!(env!("OUT_DIR"), "/principal.xaml"));
const TEMA: &str = include_str!(concat!(env!("OUT_DIR"), "/tema.xaml"));

#[derive(Default)]
struct Mando {
    /// El mensaje de otra Echoplex que se ha intentado abrir.
    trae: u32,
    /// El deslizador que se está arrastrando.
    lleva: Option<Id>,
    segundo: i64,
    barra: Option<Id>,
    /// Las canciones que había antes de volver a leer la biblioteca, si lo han pedido.
    antes: Option<usize>,
    ancho_extras: f32,
}

/// Lo que se ha pulsado: su dato.
fn dato_de(v: &Ventana, i: Id) -> Option<Rc<dyn Modelo>> {
    match v.a.datos(i) {
        V::Modelo(m) => Some(m),
        _ => None,
    }
}
fn cancion_de(m: &dyn Modelo) -> Option<u32> {
    m.dame("N").num().map(|n| n as u32)
}
fn texto_de(v: &mut Ventana, i: Id, p: &str) -> Rc<str> {
    let n = v.a.nombres.de(p);
    v.a.valor(i, n).texto()
}

fn tiempo(s: f64) -> String {
    datos::cancion::tiempo((if s.is_finite() { s.max(0.0) } else { 0.0 } * 1e3) as u64)
}

/// Las luces de detrás de la página: los colores de su carátula o de la que suena.
pub fn luces(v: &mut Ventana) {
    luces_tarjeta(v);
    let a = app();
    let clave = a.pag().and_then(|p| match (&p.cuerpo, p.dame("Cover")) { (Cuerpo::Canciones(_), V::Txt(k)) => Some(k), _ => None }).or_else(|| match a.tapa_actual(640) { V::Txt(k) => Some(k), _ => None });
    let Some(c) = colores_de(clave.as_deref(), luces) else { return };
    if let Some(i) = id(v, "Aurora") {
        v.aurora(i, false, &c, if a.oscuro() { 92 } else { 58 }, a.ajustes.borrow().animations);
    }
}
/// Los colores de esa carátula. Si aún no se saben, `None`: se buscan en otro hilo y después se llama a `luego`.
pub fn colores_de(clave: Option<&str>, luego: fn(&mut Ventana)) -> Option<[[u8; 3]; 3]> {
    let a = app();
    let c = match clave {
        None => datos::paleta::DE_SERIE,
        Some(k) => match a.color.borrow().get(k) {
            Some(c) => *c,
            None => {
                let (k, n, b) = (k.to_string(), a.nucleo.clone(), a.buzon.clone());
                let _ = std::thread::Builder::new().name("colores".into()).stack_size(512 << 10).spawn(move || {
                    let c = tapas::colores(&n, &k).unwrap_or(datos::paleta::DE_SERIE);
                    b.vuelve(move |v| {
                        let mut m = app().color.borrow_mut();
                        if m.len() > 256 { m.clear(); }
                        m.insert(k, c);
                        drop(m);
                        luego(v);
                    });
                });
                return None;
            }
        },
    };
    Some(c.map(|c| [(c >> 16) as u8, (c >> 8) as u8, c as u8]))
}

/// La de Cargo.toml.
const VERSION: (u32, u32, u32) = {
    const fn n(s: &str) -> u32 {
        let (b, mut i, mut x) = (s.as_bytes(), 0, 0);
        while i < b.len() {
            x = x * 10 + (b[i] - b'0') as u32;
            i += 1;
        }
        x
    }
    (n(env!("CARGO_PKG_VERSION_MAJOR")), n(env!("CARGO_PKG_VERSION_MINOR")), n(env!("CARGO_PKG_VERSION_PATCH")))
};
/// El aviso con el que una versión de .NET pide a la que está abierta que se enseñe.
const ENSENA: &str = "Echoplex.Show.Echoplex";

/// Avisos de fuera, con los mismos nombres que en las versiones de .NET. Salir (para sustituir los archivos): se cierra como con
/// Salir, guardando todo; cerrar la ventana no sirve, puede que solo la esconda. Y enseñarse, si se abre una de aquellas.
fn espera_avisos(buzon: Arc<Buzon>, de_siempre: bool) {
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForMultipleObjects};
    // la de pruebas puede estar abierta a la vez que la de siempre
    let salir = if cfg!(feature = "prueba") { std::env::var("ECHOPLEX_SALIR").unwrap_or_else(|_| "Echoplex.Exit.Nativo".into()) } else { "Echoplex.Exit.Echoplex".into() };
    let _ = std::thread::Builder::new().name("avisos".into()).stack_size(64 << 10).spawn(move || unsafe {
        let crea = |n: &str| CreateEventW(None, false, false, &HSTRING::from(n)).ok();
        let e: Vec<HANDLE> = [crea(&salir), de_siempre.then(|| crea(ENSENA)).flatten()].into_iter().flatten().collect();
        loop {
            match WaitForMultipleObjects(&e, false, INFINITE).0 {
                0 => buzon.vuelve(marco::sal),
                1 => buzon.vuelve(marco::trae),
                _ => return,
            }
        }
    });
}

/// El panel de detalles de la que suena.
fn detalles(a: &App) {
    let Some(n) = a.actual.get() else { return };
    let sonido = a.sonido(n);
    let v = a.con_biblioteca(|b| {
        let c = b.cancion(n);
        let nube = app::es_nube(b, n);
        let ruta = b.ruta(n);
        let mut v = vec![];
        let mut mas = |g: &str, e: &str, x: String| if !x.trim().is_empty() { v.push(propiedad(g, e, x)) };
        mas("\u{E8D6}", "Título", b.titulo(n).into());
        mas("\u{E77B}", "Artista", b.artista(n).into());
        mas("\u{E93C}", "Álbum", b.album(n).into());
        mas("\u{E8EF}", "Pista", if c.pista > 0 { c.pista.to_string() } else { String::new() });
        mas("\u{E823}", "Duración", if c.ms > 0 { datos::cancion::tiempo(c.ms as u64) } else { String::new() });
        mas("\u{E8A5}", "Formato", b.formato(n));
        for ((g, e), x) in [("\u{E9D9}", "Bitrate"), ("\u{E9D9}", "Frecuencia"), ("\u{E9D9}", "Profundidad"), ("\u{E767}", "Canales")].into_iter().zip(sonido) {
            mas(g, e, x);
        }
        mas("\u{EDA2}", "Tamaño", format!("{:.1} MB", c.tam as f64 / 1048576.0).replace('.', ","));
        mas(if nube { "\u{E753}" } else { "\u{E8F7}" }, "Disponibilidad", if nube { "Solo en OneDrive" } else { "En este dispositivo" }.into());
        a.con_usuario(|u| {
            let e = u.escucha(&ruta);
            mas("\u{E768}", "Reproducciones", e.map_or(0, |e| e.veces).to_string());
            if let Some(x) = e.map(|e| e.ultima).filter(|x| !x.es_nunca()) {
                mas("\u{E81C}", "Última vez", datos::formato::hace(x, datos::fechas::Fecha::ahora()));
            }
        });
        mas("\u{E710}", "Añadida", datos::formato::dia_mes_ano(datos::fechas::Fecha::de_utc(c.creada)));
        mas("\u{E838}", "Ubicación", b.relativa(n));
        if let Some(s) = a.nucleo.linea.0.source_of(&ruta) {
            mas("\u{E774}", "En línea", format!("{} (se escucha desde la nube)", s.name));
        }
        v
    });
    *a.detalles.borrow_mut() = modelos::lista(v);
}

impl Mando {
    fn posicion(&mut self, v: &mut Ventana, todo: bool) {
        let a = app();
        let (dura, suena) = { let e = a.est.borrow(); (e.duracion, e.sonando) };
        let Some(s) = self.barra.filter(|b| v.a.vale(*b)).or_else(|| id(v, "SeekSlider")) else { return };
        self.barra = Some(s);
        let p = a.rep.posicion();
        if todo {
            pon(v, s, "Maximum", V::Num(dura.max(0.001)));
            if let Some(i) = id(v, "DurText") {
                pon(v, i, "Text", t(tiempo(dura)));
            }
            self.segundo = -1;
        }
        if completa::abierta() && let Some(f) = id(v, "FullSeek") {
            pon(v, f, "Maximum", V::Num(dura.max(0.001)));
            if self.lleva != Some(f) {
                v.pon_valor(f, p);
                for (n, x) in [("FullPos", p), ("FullDur", dura)] {
                    if let Some(i) = id(v, n) {
                        let (nuevo, k) = (t(tiempo(x)), v.a.nombres.de("Text"));
                        if v.a.valor(i, k) != nuevo { v.a.pon(i, k, nuevo) }
                    }
                }
            }
        }
        // al saltar a otro punto no hay que esperar a la línea que tocaba
        if a.letras.con_tiempo() && a.letras.sigue(p).0 != a.letras.activa.get() {
            self.letra(v);
        }
        if self.lleva != Some(s) {
            v.pon_valor(s, p);
            onda::va(v);
            if self.segundo != p.max(0.0) as i64 {
                self.segundo = p.max(0.0) as i64;
                if let Some(i) = id(v, "PosText") {
                    pon(v, i, "Text", t(tiempo(p)));
                }
            }
        }
        let falta = if mini::abierto() { mini::posicion(v, p, dura) } else { 250.0 };
        if suena && (v.a_la_vista_ya() || mini::abierto()) {
            v.dentro_de(falta, hora::RELOJ);
        }
    }
    fn letra(&mut self, v: &mut Ventana) {
        let a = app();
        if !a.letras.con_tiempo() {
            return;
        }
        let (cual, falta) = a.letras.sigue(a.rep.posicion());
        let (cambia, directa) = (a.letras.activa.replace(cual) != cual, a.letras.directa.take());
        // la enseñan el panel, la vista completa y la tarjeta de Inicio
        if cambia {
            v.a.cambia();
        }
        // solo al cambiar de línea o al abrirla: si no, quien la mueve con la rueda la perdería al pausar
        if cambia || directa {
            self.centra_letra(v, directa);
        }
        if let (true, true, Some(f)) = (a.est.borrow().sonando, v.a_la_vista_ya(), falta) {
            v.dentro_de((f * 1e3).max(15.0), hora::LETRA);
        }
    }
    /// Lleva la línea que suena a su altura, como `LyricsFollower` en C#: 550 ms, o directa.
    fn centra_letra(&self, v: &mut Ventana, directa: bool) {
        let Some(i) = app().letras.activa.get() else { return };
        for (lista, baja, altura) in [("LyricsList", "LyricsScroll", 0.35), ("FullLyricsList", "FullLyricsScroll", 0.36)] {
            let (Some(l), Some(s)) = (id(v, lista), id(v, baja)) else { continue };
            // con la vista completa delante, solo la suya: la de detrás no se ve y se coloca al volver
            if !v.a.visible(s) || (baja == "LyricsScroll" && completa::abierta()) { continue }
            let Some(panel) = v.dentro(l, "StackPanel").or_else(|| v.dentro(l, "VirtualizingStackPanel")) else { continue };
            let Some(fila) = v.a.e(panel).hijos.get(i).copied() else { continue };
            let (Some(f), Some(c)) = (v.cajas.get(&fila).map(|c| c.sitio), v.cajas.get(&s).map(|c| c.sitio)) else { continue };
            let y = v.bajado.get(&s).map_or(0.0, |b| b.1) + (f.y - c.y - c.h * altura) as f64;
            v.desliza_en(s, y, if directa { 0.0 } else { 550.0 });
        }
    }

    fn reproductor(&mut self, v: &mut Ventana, que: audio::reproductor::Aviso) {
        use audio::reproductor::Aviso as R;
        let a = app();
        match que {
            R::Estado | R::Duracion(..) => {
                let paraba = a.est.borrow().parar_al_acabar;
                let cambia = a.mira_reproductor();
                if paraba && !a.est.borrow().parar_al_acabar { mando::sueno_cumplido() }
                sistema::suena(v, a.est.borrow().sonando);
                v.a.cambia();
                self.posicion(v, true);
                v.dentro_de(0.0, hora::LETRA);
                if cambia {
                    self.otra(v);
                }
            }
            R::Cola => { a.mira_cola(); v.a.cambia() }
            R::Nota(x) => mando::toast_de(v, x, 7.0),
            _ => {}
        }
    }
    fn otra(&mut self, v: &mut Ventana) {
        let a = app();
        a.mira_cola();
        detalles(a);
        onda::carga(v);
        let titulo = a.actual.get().map_or("Echoplex".into(), |n| a.con_biblioteca(|b| format!("{} · {} — Echoplex", b.titulo(n), b.artista(n))));
        bandeja::texto(v, &titulo);
        let _ = unsafe { SetWindowTextW(v.hwnd, &HSTRING::from(titulo)) };
        if let (Some(p), Some(g)) = (id(v, "PlayerCover"), id(v, "CoverGlow")) {
            v.voltea(p, g);
        }
        letras::pide(v);
        luces(v);
        completa::arte(v);
    }
    fn biblioteca(&mut self, v: &mut Ventana, ahora: &[u32]) {
        let a = app();
        let primera = !a.cargada.replace(true);
        a.vuelta.set(a.vuelta.get() + 1);
        a.escaneando.set(false);
        a.sin.lock().unwrap().claves.clear();
        *a.en_la_nube.borrow_mut() = a.con_biblioteca(|b| b.solo_en_la_nube());
        *a.nudos.borrow_mut() = arbol::raices(a);
        app::renueva_arbol(a);
        a.mira_playlists();
        let hay = a.con_biblioteca(|b| b.len());
        let raices = a.ajustes.borrow().music_roots.clone();
        a.falta_carpeta.set(raices.is_empty() && hay == 0);
        *a.estado.borrow_mut() = match (hay, raices.first()) { (0, Some(r)) => format!("No hay canciones en {r}.\nAñade la carpeta donde tienes tu música."), (0, None) => "Elige la carpeta donde tienes tu música.".into(), _ => String::new() };
        if a.mira_reproductor() || primera {
            self.otra(v);
        }
        self.posicion(v, true);
        a.mira_cola();
        if primera || a.pag().is_none() {
            ve_a(v, Destino::Inicio);
        } else {
            mando::rehace(v);
        }
        if let Some(n) = self.antes.take() {
            mando::biblioteca_leida(v, n);
        }
        let _ = ahora;
        v.a.cambia();
    }

    /// Si no caben todos los botones de la derecha, los de la letra, la cola y los detalles se guardan en un menú.
    fn extras(&mut self, v: &mut Ventana) {
        let (Some(d), Some(dentro), Some(b)) = (id(v, "PlayerRight"), id(v, "ExtrasInline"), id(v, "ExtrasToggle")) else { return };
        let Some(todo) = v.a.e(d).padre.and_then(|p| v.cajas.get(&p)).map(|c| c.sitio.w) else { return };
        if todo <= 0.0 {
            return;
        }
        let hay = ((todo - (todo * 0.4).min(720.0)) / 2.0).max(220.0);
        let mide = |i: Id| v.cajas.get(&i).filter(|_| v.a.visible(i)).map_or(0.0, |c| c.quiere.w);
        let otros: f32 = v.a.e(d).hijos.iter().filter(|h| **h != dentro && **h != b).map(|h| mide(*h)).sum();
        let cabe = if v.a.visible(dentro) {
            let x = mide(dentro);
            if x > 0.0 { self.ancho_extras = x }
            otros + x <= hay + 0.5
        } else {
            otros + self.ancho_extras <= hay - 12.0
        };
        if cabe != v.a.visible(dentro) {
            for (i, si) in [(dentro, cabe), (b, !cabe)] {
                pon(v, i, "Visibility", t(if si { "Visible" } else { "Collapsed" }));
            }
            v.a.cambia();
        }
    }
    fn vista(&self, v: &mut Ventana) {
        // las que se ven, las primeras en leerse
        let Some(s) = id(v, "PageHost").and_then(|h| v.dentro(h, "ScrollViewer")) else { return };
        let Some(p) = v.dentro(s, "VirtualizingStackPanel") else { return };
        let ns: Vec<u32> = v.a.virtual_de(p).map(|x| x.reales().iter().filter_map(|r| dato_de(v, r.1).filter(|m| m.tipo() == "SongRow").and_then(|m| cancion_de(&*m))).collect()).unwrap_or_default();
        if !ns.is_empty() {
            app().casa(|c| c.a_la_vista(&ns));
        }
    }
    /// Las canciones elegidas si esa fila lo está; si no, solo ella.
    pub fn elegidas(&self, v: &Ventana, i: Id) -> (Vec<u32>, Option<usize>, bool) {
        let Some(m) = dato_de(v, i) else { return (vec![], None, false) };
        let Some(n) = cancion_de(&*m) else { return (vec![], None, false) };
        let indice = m.dame("Index").num().map(|x| x as usize);
        let panel = v.a.e(i).padre.filter(|p| v.a.virtual_de(*p).is_some()).or_else(|| v.a.sube_a(i, "VirtualizingStackPanel"));
        let Some(x) = panel.and_then(|p| v.a.virtual_de(p)) else { return (vec![n], indice, false) };
        let filas = app().pag().and_then(|p| match p.dame("Items") { V::Lista(l) => Some(l), _ => None });
        let v: Vec<u32> = filas.map(|l| x.elegidas.iter().filter_map(|k| match l.elemento(*k) { V::Modelo(m) if m.tipo() == "SongRow" => cancion_de(&*m), _ => None }).collect()).unwrap_or_default();
        (if v.contains(&n) { v } else { vec![n] }, indice, true)
    }
    fn suena_fila(&self, m: &dyn Modelo) {
        if let (Some(p), Some(n), Some(i)) = (app().pag(), cancion_de(m), m.dame("Index").num()) {
            app().suena_fila(&p, i as usize, n);
        }
    }
    fn medidas(&self, v: &mut Ventana, i: Id, maneja: &str) {
        let a = app();
        let Some(r) = v.cajas.get(&i).map(|c| c.sitio) else { return };
        match maneja {
            "MainArea_SizeChanged" => {
                marco::cabe(v);
                let n = (((r.w as f64 - 96.0) / 192.0) as usize).max(1);
                if a.columnas.replace(n) != n {
                    // se recolocan: sin volver a lanzar su entrada
                    if a.pag().is_some() { v.recoloca_tarjetas() }
                    for p in a.pag().iter().filter(|p| matches!(p.cuerpo, Cuerpo::Galeria(_))) {
                        p.rehace();
                    }
                    v.a.cambia();
                }
            }
            "HomeCards_SizeChanged" => {
                let n = ((r.w as f64 + 0.01) / 192.0) as usize;
                if n > 0 && let antes = a.ancho_inicio.replace(n) && antes != n {
                    if n > antes { v.recoloca_tarjetas() }
                    v.a.cambia();
                }
            }
            "RightPanel_SizeChanged" => {
                let estrecho = V::Si(r.w < 300.0);
                if a.extra.borrow_mut().insert("DetailsCompact", estrecho.clone()) != Some(estrecho) { v.a.cambia() }
            }
            // la portada difuminada y las luces, dentro de las esquinas redondeadas de la tarjeta
            "NowPlayingCardClip_SizeChanged" => pon(v, i, "Clip", V::Num(9.0)),
            "NowPlayingCard_SizeChanged" => tarjeta_de_lo_que_suena(v, i, r.w as f64),
            _ => {}
        }
    }
}

/// La tarjeta del vinilo según su ancho: el texto se queda al menos 200 y el vinilo se lleva casi la mitad (hasta su tamaño
/// entero); si así no llega a 150, no sale. El título va en una línea o, si el texto queda estrecho, en dos.
fn tarjeta_de_lo_que_suena(v: &mut Ventana, rejilla: Id, ancho: f64) {
    let vinilo = (ancho * 0.48).min(ancho - 200.0).min(320.0);
    let vinilo = if vinilo < 150.0 { 0.0 } else { vinilo };
    if (v.lee_pista(rejilla, true, 1, "Width") - vinilo).abs() > 0.5 {
        v.pon_pista(rejilla, true, 1, "Width", vinilo);
    }
    let dos = ancho - vinilo < 380.0;
    let tag = v.a.nombres.de("Tag");
    for h in v.a.e(rejilla).hijos.clone() {
        if v.a.es(h, "Vinyl") {
            pon(v, h, "Visibility", t(if vinilo > 0.0 { "Visible" } else { "Collapsed" }));
        } else if let Some(x) = v.a.e(h).hijos.iter().copied().find(|x| &*v.a.valor(*x, tag).texto() == "title") {
            pon(v, x, "TextWrapping", t(if dos { "Wrap" } else { "NoWrap" }));
            pon(v, x, "MaxHeight", V::Num(if dos { 72.0 } else { 36.0 }));
        }
    }
    if let Some(tarjeta) = v.a.e(rejilla).padre.and_then(|p| v.a.e(p).padre) {
        pon(v, tarjeta, "Height", V::Num(if dos { 280.0 } else { 244.0 }));
    }
}
/// Sus dos luces, con los colores de la portada.
fn luces_tarjeta(v: &mut Ventana) {
    let a = app();
    let clave = match a.tapa_actual(640) { V::Txt(k) => Some(k), _ => None };
    let Some(c) = colores_de(clave.as_deref(), luces_tarjeta) else { return };
    for (n, [r, g, b]) in ["NowPlayingLightA", "NowPlayingLightB"].into_iter().zip(c) {
        let x = format!("<RadialGradientBrush><GradientStop Color=\"#6E{r:02X}{g:02X}{b:02X}\" Offset=\"0\"/><GradientStop Color=\"#2C{r:02X}{g:02X}{b:02X}\" Offset=\"0.5\"/><GradientStop Color=\"#00{r:02X}{g:02X}{b:02X}\" Offset=\"1\"/></RadialGradientBrush>");
        if let Ok(x) = motor::xaml::leer(&x, &mut v.a.nombres) {
            a.extra.borrow_mut().insert(n, V::Nodo(Rc::new(x)));
        }
    }
    v.a.cambia();
}

fn pagina() -> Option<Rc<Pag>> {
    app().pag()
}

impl Programa for Mando {
    fn evento(&mut self, v: &mut Ventana, i: Id, que: &str, maneja: &str) {
        let a = app();
        let m = || dato_de(v, i);
        match maneja {
            // ---------- filas ----------
            "Row_DoubleClick" => if v.bajo_el_raton("Button").is_none() && let Some(m) = m() { self.suena_fila(&*m) },
            "RowPlay_Click" => if let Some(m) = m() { self.suena_fila(&*m) },
            "Row_KeyDown" => {
                let Some(m) = m() else { return };
                match VIRTUAL_KEY(v.dedo.tecla as u16) {
                    VK_RETURN => { self.suena_fila(&*m); v.atendido = true }
                    VK_DELETE => if let Some(Destino::Contexto(c)) = pagina().map(|p| p.destino.clone()) && let Some(k) = c.strip_prefix("playlist:") {
                        let (ns, ..) = self.elegidas(v, i);
                        mando::quita_de_playlist(v, k, &ns);
                        v.atendido = true;
                    },
                    _ => {}
                }
            }
            "RowHeart_Click" => if let Some(n) = m().and_then(|m| cancion_de(&*m)) { mando::cambia_favorita(v, n) },
            "SearchRow_MouseDown" => if v.dedo.clics == 2 && let (Some(p), Some(m)) = (pagina(), m()) && let Some(n) = cancion_de(&*m) {
                mando::suena_buscada(&p, m.dame("Index").num().unwrap_or(0.0) as usize, n);
            },
            "SearchAll_Click" => if let Some(q) = pagina().and_then(|p| match &p.cuerpo { Cuerpo::Buscar(s) => Some(s.texto.borrow().trim().to_owned()), _ => None }) { ve_a(v, Destino::Encontradas(q)) },
            "OpenArtistCommand" | "OpenAlbumCommand" => if let Some(m) = m() {
                let n = cancion_de(&*m);
                if let Some(n) = n {
                    if maneja == "OpenAlbumCommand" { mando::al_album(v, n) } else { let c = a.con_biblioteca(|b| format!("artist:{}", datos::cancion::principal(b.artista(n)))); abre(v, &c) }
                }
            },
            "row" => { let (ns, k, tabla) = self.elegidas(v, i); menus::canciones(v, ns, k, tabla) }
            "folder" => if let Some(m) = m() { menus::carpeta(v, m.dame("Path").texto().to_string(), m.dame("IsRoot").si()) },
            "playlist" => if let Some(m) = m() { menus::playlist(v, m.dame("Id").texto().to_string()) },
            // ---------- tarjetas ----------
            "Card_Click" => if let Some(m) = m() {
                match cancion_de(&*m) { Some(n) => mando::al_album(v, n), None => abre(v, &m.dame("Contexto").texto()) }
            },
            "CardPlay_Click" => if let Some(m) = m() {
                match cancion_de(&*m) { Some(n) => a.suena_cancion(n), None => a.suena_contexto(&m.dame("Contexto").texto(), false) }
            },
            "Card_RightClick" => { let d = v.a.datos(i); menus::tarjeta(v, d); v.atendido = true }
            "Card_Loaded" => v.entra_tarjeta(i),
            "Card_MouseEnter" => v.tarjeta(i, true),
            "Card_MouseLeave" => v.tarjeta(i, false),
            "GreetChar_Loaded" => { let n = m().and_then(|m| m.dame("Index").num()).unwrap_or(0.0); v.saluda(i, n as usize) }
            "GreetIcon_Loaded" => { let n = pagina().is_some_and(|p| p.dame("IsNight").si()); v.astro(i, n) }
            // ---------- cabecera de una lista ----------
            "PagePlay_Click" => if let Some(p) = pagina() { a.suena_pagina(&p, false) },
            "PageShuffle_Click" => if let Some(p) = pagina() { a.suena_pagina(&p, true) },
            "PageRadio_Click" => if let Some(p) = pagina() && let Cuerpo::Canciones(c) = &p.cuerpo && !c.p.canciones.is_empty() {
                let n = c.p.canciones[(v.ahora() * 1e3) as usize % c.p.canciones.len()];
                mando::radio(v, n);
            },
            "PageMore_Click" => if let Some(p) = pagina() { menus::mas(v, i, &p) },
            "PageDownload_Click" => if let Some(p) = pagina() { menus::descarga(v, i, &p) },
            "PageAddCover_Click" => if let Some(p) = pagina() && let Cuerpo::Canciones(c) = &p.cuerpo && let Some(f) = c.p.portada { let r = a.con_biblioteca(|b| b.ruta_carpeta(f)); mando::elige_caratula(v, r) },
            "HeaderCover_VisibleChanged" => if let (Some(b), Some(c @ V::Txt(_))) = (id(v, "Bloom"), pagina().map(|p| p.dame("Cover"))) { v.sale_portada(i, &c, b) },
            "BigSearch_Loaded" => v.enfoca(Some(i)),
            "HeaderCover_Click" => { let x = !a.ajustes.borrow().show_big_cover; a.cambia_ajustes(|s| s.show_big_cover = x); v.a.cambia() }
            "HeaderCover_RightClick" => { mando::menu_caratula(v); v.atendido = true }
            "PageFileNames_Click" | "PageFavoritesOnly_Click" => if let Some(p) = pagina() && let Cuerpo::Canciones(c) = &p.cuerpo && let Some(f) = c.p.carpeta {
                if maneja == "PageFileNames_Click" { let r = a.con_biblioteca(|b| b.ruta_carpeta(f)); mando::nombres(v, &r, Some(!c.p.nombres)) } else { let x = !c.p.solo_favoritas; a.cambia_ajustes(|s| s.folder_favorites_only = x); mando::rehace(v) }
            },
            "PageConnect_Click" => if let Some(p) = pagina() && let Cuerpo::Canciones(c) = &p.cuerpo && let Some(f) = c.p.carpeta {
                let r = a.con_biblioteca(|b| b.ruta_carpeta(f));
                if let Some(s) = a.nucleo.linea.0.source_of(&r) { let si = !p.dame("IsConnected").si(); a.casa(|c| c.conectar_en_linea(&s.id, si)) }
            },
            "Sort_Click" => if let Some(p) = pagina() {
                use datos::paginas::Columna::*;
                let por = match &*texto_de(v, i, "Tag") { "title" => Some(Titulo), "artist" => Some(Artista), "album" => Some(Album), "duration" => Some(Duracion), "format" => Some(Formato), "bpm" => Some(Bpm), "extra" => Some(Extra), _ => None };
                p.ordena(por);
                v.a.cambia();
            },
            "GroupPlay_Click" | "GroupShuffle_Click" | "GroupTitle_Click" => if let Some(m) = m() {
                let c = m.dame("Contexto").texto();
                if maneja == "GroupTitle_Click" { abre(v, &c) } else { a.suena_contexto(&c, maneja == "GroupShuffle_Click") }
            },
            // ---------- navegar ----------
            "Home_Click" => ve_a(v, Destino::Inicio),
            "Search_Click" => mando::busca(v),
            "Favorites_Click" => abre(v, "favorites"),
            "History_Click" => abre(v, "history"),
            "Recent_Click" => abre(v, "recent"),
            "Stats_Click" => ve_a(v, Destino::Resumen),
            "Artists_Click" => ve_a(v, Destino::Artistas),
            "Albums_Click" => ve_a(v, Destino::Albumes),
            "Genres_Click" => ve_a(v, Destino::Generos),
            "Folders_Click" => ve_a(v, Destino::Carpetas),
            "Health_Click" => ve_a(v, Destino::Salud),
            "HealthIssue_Click" => if let Some(m) = m() { mando::problema(v, &m.dame("Clave").texto()) },
            "EmptyFolder_Click" => if let Some(m) = m() { mando::enlaza_archivo(v, &m.dame("Path").texto(), false) },
            "Rank_Click" => if let Some(m) = m() { match cancion_de(&*m) { Some(n) => a.suena_cancion(n), None => abre(v, &m.dame("Contexto").texto()) } },
            "Playlist_Click" => if let Some(m) = m() { abre(v, &format!("playlist:{}", m.dame("Id").texto())) },
            "Back_Click" => mando::atras(v, false),
            "Forward_Click" => mando::atras(v, true),
            "Settings_Click" => mando::ajustes(v),
            "Workspace_Click" => menus::logo(v, i),
            "NewPlaylist_Click" => menus::nueva(v, i),
            "Rescan_Click" => { self.antes = Some(a.con_biblioteca(|b| b.len())); mando::reescanea(v) }
            "ChangeFolder_Click" => mando::anade_raiz(v),
            "ExploreFold_Click" => { let x = !a.ajustes.borrow().neo_explore_folded; a.cambia_ajustes(|s| s.neo_explore_folded = x); v.a.cambia() }
            "TopSearchClear_Click" => { a.extra.borrow_mut().insert("TopSearch", t("")); mando::busca_arriba(v, ""); v.a.cambia(); let c = id(v, "TopSearchBox"); v.enfoca(c) }
            "TopSearch_PreviewKeyDown" => if VIRTUAL_KEY(v.dedo.tecla as u16) == VK_ESCAPE { a.extra.borrow_mut().insert("TopSearch", t("")); v.enfoca(None); v.a.cambia(); v.atendido = true },
            // ---------- panel derecho ----------
            "Tab_Click" => { let c = texto_de(v, i, "CommandParameter"); mando::pestana(v, &c, true) }
            "QueueToggle_Click" => mando::pestana(v, "queue", false),
            "LyricsToggle_Click" => mando::pestana(v, "lyrics", false),
            "InfoToggle_Click" => mando::pestana(v, "info", false),
            "NowPlayingCover_RightClick" => { menus::portada_que_suena(v, i); v.atendido = true }
            "NowPlayingCover_Click" => mando::pestana(v, "info", false),
            "CloseRight_Click" => { a.cambia_ajustes(|s| s.show_right_panel = false); v.a.cambia() }
            "UpNext_Click" => if let Some(k) = m().and_then(|m| m.dame("Id").texto().parse().ok()) { a.rep.sonar_proxima(k) },
            "QueueRemove_Click" => { if let Some(n) = m().and_then(|m| m.dame("Puesto").num()) { a.rep.quitar_de_cola(n as usize) } v.atendido = true }
            "ClearQueue_Click" => a.rep.vaciar_cola(),
            "Lyric_Click" => if let Some(ms) = m().and_then(|m| m.dame("Ms").num()) { a.rep.sonar_desde((ms / 1e3 - a.letras.desfase.get()).max(0.0)) },
            "LyricsOffset_Click" => { let s: f64 = texto_de(v, i, "Tag").parse().unwrap_or(0.0); let d = a.letras.desfase.get(); let paso = if v.dedo.mayus { 0.5 } else { 0.1 }; letras::desfasa(v, d + s * paso) }
            "LyricsOffset_Wheel" => { let d = a.letras.desfase.get(); let paso = if v.dedo.mayus { 0.5 } else { 0.1 }; let r = v.dedo.rueda.signum() as f64; letras::desfasa(v, d + r * paso); v.atendido = true }
            "LyricsOffsetReset_Click" => letras::desfasa(v, 0.0),
            "RightResizer_DragDelta" => if let (Some(p), Some(z)) = (id(v, "RightPanel"), id(v, "MainArea")) {
                let (w, medio) = (v.cajas.get(&p).map_or(330.0, |c| c.sitio.w) as f64, v.cajas.get(&z).map_or(0.0, |c| c.sitio.w) as f64);
                let n = (w - v.dedo.dx as f64).clamp(180.0, (medio - 480.0 + w).clamp(180.0, 640.0));
                pon(v, p, "Width", V::Num(n));
                v.a.toca(p);
            },
            "RightResizer_DoubleClick" => if let Some(p) = id(v, "RightPanel") { pon(v, p, "Width", V::Num(330.0)); v.a.toca(p) },
            // ---------- barra de abajo ----------
            "PlayPause_Click" | "NowPlayingPlay_Click" => a.suena_o_para(),
            "Previous_Click" => a.rep.anterior(),
            "Next_Click" => a.rep.siguiente(),
            "Repeat_Click" => a.repite(),
            "Mute_Click" => { let x = !a.est.borrow().mudo; a.rep.poner_mudo(x) }
            "BitPerfect_Click" => menus::bit_a_bit(v, i),
            "Sleep_Click" => menus::sueno(v, i),
            "CurrentHeart_Click" => if let Some(n) = a.actual.get() { mando::cambia_favorita(v, n) },
            "CurrentTitle_Click" => if let Some(n) = a.actual.get() { mando::al_album(v, n) },
            "CurrentArtist_Click" => if let Some(n) = a.actual.get() { let c = a.con_biblioteca(|b| format!("artist:{}", datos::cancion::principal(b.artista(n)))); abre(v, &c) },
            // ---------- ventana ----------
            "CaptionMin_Click" => { let _ = unsafe { ShowWindowAsync(v.hwnd, SW_MINIMIZE) }; }
            "CaptionMax_Click" => marco::maximiza(v),
            "CaptionClose_Click" => { let _ = unsafe { PostMessageW(Some(v.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }; }
            "Ok_Click" => mando::responde(v, true),
            "Cancel_Click" => mando::responde(v, false),
            "MainArea_SizeChanged" | "HomeCards_SizeChanged" | "RightPanel_SizeChanged" | "NowPlayingCardClip_SizeChanged" | "NowPlayingCard_SizeChanged" => self.medidas(v, i, maneja),
            "PlayerExtras_SizeChanged" => self.extras(v),
            "ExtrasToggle_Checked" => if let Some(p) = id(v, "ExtrasPopup") { pon(v, p, "IsOpen", true.into()); v.a.cambia() },
            "ExtrasPopup_Closed" => if let Some(b) = id(v, "ExtrasToggle") { v.escribe(b, "IsChecked", false.into()); v.a.cambia() },
            "FullView_Click" => completa::abre(v, false),
            "FullView_RightClick" => { completa::abre(v, true); v.atendido = true }
            "FullScreenToggle_Click" => completa::cambia_pantalla(v),
            "FullClose_Click" => completa::cierra(v, true),
            "FullLyricsToggle_Click" => completa::letra(v),
            "FullView_MouseMove" => completa::raton(v),
            "FullView_SizeChanged" => completa::coloca(v),
            "Volume_Wheel" => {
                let (x, up) = (a.est.borrow().volumen as f64, v.dedo.rueda.signum() as f64);
                let q = if up > 0.0 { x } else { x - 1e-6 };
                let paso = if q < 0.1 { 0.005 } else if q < 0.25 { 0.01 } else { 0.05 };
                a.volumen((((x + up * paso) / paso).round() * paso).clamp(0.0, 1.0));
                v.a.cambia();
                v.atendido = true;
            }
            "LyricsRetry_Click" => letras::otra_vez(v),
            "LyricsRetryInfo_Click" => mando::informa(v, "Búsqueda de letras en LRCLIB", a.letras.explica()),
            "Mini_Click" => mini::abre(v),
            "InstallUpdate_Click" | "SkipUpdate_Click" | "DismissUpdate_Click" => actualiza::evento(v, maneja),
            "SidebarSplitter_DoubleClick" => if { let s = a.ajustes.borrow(); s.neoplex && s.neo_sidebar_fit } { marco::lateral_de_serie(v); v.atendido = true }
            _ => if !volumen::evento(v, i, maneja) && !inteligente::evento(v, i, maneja) && !origen::evento(v, maneja) && !arrastrar::evento(self, v, i, maneja) { mini::evento(v, i, maneja); opciones::evento(v, i, que, maneja) }
        }
        if maneja == "SidebarScroll_ScrollChanged" {
            marco::menu_fijo(v);
        }
        if que == "ScrollChanged" && !v.espera_a(hora::VISTA) {
            v.dentro_de(300.0, hora::VISTA);
        }
    }

    fn tecla(&mut self, v: &mut Ventana, tecla: u32) -> bool {
        let a = app();
        let k = VIRTUAL_KEY(tecla as u16);
        if mando::hay_dialogo() {
            match k { VK_RETURN => mando::responde(v, true), VK_ESCAPE => mando::responde(v, false), _ => return false }
            return true;
        }
        if inteligente::abierta() {
            return inteligente::tecla(v, k);
        }
        if origen::abierta() {
            return origen::tecla(v, k);
        }
        if volumen::tecla(v, k) {
            return true;
        }
        if opciones::abierto() {
            return opciones::tecla(v, tecla);
        }
        let en_caja = v.con_foco().is_some_and(|f| v.a.vale(f) && v.a.es(f, "TextBox"));
        let (ctrl, alt) = (v.dedo.ctrl && !v.dedo.mayus && !v.dedo.alt, v.dedo.alt && !v.dedo.ctrl && !v.dedo.mayus);
        let vol = a.est.borrow().volumen as f64;
        let z = a.ajustes.borrow().zoom;
        match k {
            VK_SPACE if !en_caja => a.suena_o_para(),
            VK_K if ctrl => mando::busca(v),
            VK_F if ctrl => match id(v, "FilterBox").filter(|i| v.a.visible(*i) && pagina().is_some_and(|p| p.dame("HasFilter").si())) { Some(i) => { v.enfoca(Some(i)); v.selecciona_todo(i) } None => mando::busca(v) },
            VK_RIGHT if ctrl => a.rep.siguiente(),
            VK_LEFT if ctrl => a.rep.anterior(),
            VK_UP if ctrl => { a.volumen(vol + 0.1); v.a.cambia() }
            VK_DOWN if ctrl => { a.volumen(vol - 0.1); v.a.cambia() }
            VK_S if ctrl => { let x = !a.est.borrow().aleatorio; a.rep.poner_aleatorio(x) }
            VK_R if ctrl => a.repite(),
            VK_L if ctrl => if let Some(n) = a.actual.get() { mando::cambia_favorita(v, n) },
            VK_Q if ctrl => mando::pestana(v, "queue", false),
            VK_D if ctrl => mando::cambia_tema(v),
            VK_E if ctrl => mando::animaciones(v),
            VK_OEM_COMMA if ctrl => mando::ajustes(v),
            VK_OEM_PLUS | VK_ADD if ctrl => mando::zoom(v, z + 0.1, true),
            VK_OEM_MINUS | VK_SUBTRACT if ctrl => mando::zoom(v, z - 0.1, true),
            VK_0 | VK_NUMPAD0 if ctrl => mando::zoom(v, 1.0, true),
            VK_M if ctrl => mini::abre(v),
            VK_N if ctrl => mando::nueva_playlist(v, None),
            VK_F1 => mando::atajos(v),
            VK_OEM_2 if ctrl => mando::atajos(v),
            VK_F11 if !ctrl && !alt => completa::cambia_pantalla(v),
            VK_ESCAPE if completa::abierta() => completa::cierra(v, true),
            VK_LEFT if alt => mando::atras(v, false),
            VK_RIGHT if alt => mando::atras(v, true),
            VK_BROWSER_BACK => mando::atras(v, false),
            VK_BROWSER_FORWARD => mando::atras(v, true),
            // en el buscador de arriba, primero borra lo escrito; con la caja vacía, deja de escribir
            VK_ESCAPE if en_caja && v.con_foco() == id(v, "TopSearchBox") && a.extra.borrow().get("TopSearch").is_some_and(|x| !x.vacio() && !x.texto().is_empty()) => {
                if let Some(f) = v.con_foco() { v.escribe(f, "Text", t("")); }
                a.extra.borrow_mut().insert("TopSearch", t(""));
                mando::busca_arriba(v, "");
                v.a.cambia();
            }
            VK_ESCAPE if en_caja => {
                if let Some(f) = v.con_foco().filter(|f| Some(*f) == id(v, "FilterBox") || Some(*f) == id(v, "TopSearchBox")) { v.escribe(f, "Text", t("")); }
                v.enfoca(None);
                v.a.cambia();
            }
            _ => return false,
        }
        true
    }

    fn acabada(&mut self, v: &mut Ventana, aviso: u32) {
        if aviso == completa::CERRADA { completa::esconde(v) } else if aviso == inteligente::CERRADA { inteligente::destruye(v) } else if aviso == origen::CERRADA { origen::destruye(v) } else { opciones::acabada(v, aviso) }
    }
    fn elegido(&mut self, v: &mut Ventana, que: &V) {
        let (V::Modelo(m), a) = (que, app()) else { return };
        let Some(n) = m.dame("Accion").num() else { return };
        // fuera de la lista mientras se hace: puede abrir otro menú
        let v_ = std::mem::take(&mut *a.acciones.borrow_mut());
        if let Some(f) = v_.get(n as usize) {
            f(v);
        }
        self.pendientes(v);
    }
    fn valor(&mut self, v: &mut Ventana, i: Id, x: f64) {
        let grande = Some(i) == id(v, "FullSeek");
        if v.dedo.abajo && (grande || Some(i) == self.barra || Some(i) == id(v, "SeekSlider")) {
            self.lleva = Some(i);
            if let Some(k) = id(v, if grande { "FullPos" } else { "PosText" }) {
                pon(v, k, "Text", t(tiempo(x)));
            }
            onda::va(v);
        }
    }
    fn suelto(&mut self, v: &mut Ventana, i: Id) {
        if self.lleva.take() == Some(i) {
            let n = v.a.nombres.de("Value");
            if let Some(x) = v.a.valor(i, n).num() {
                app().rep.saltar(x);
            }
            self.segundo = -1;
            v.dentro_de(250.0, hora::RELOJ);
        }
    }

    fn aviso(&mut self, v: &mut Ventana) {
        let a = app();
        let avisos = std::mem::take(&mut *a.buzon.avisos.lock().unwrap());
        // varios seguidos del mismo estado: con mirar una vez basta
        let mut mirado = false;
        for x in avisos {
            match x {
                Aviso::Reproductor(audio::reproductor::Aviso::Estado) if mirado => {}
                Aviso::Reproductor(x) => { mirado |= matches!(x, audio::reproductor::Aviso::Estado); self.reproductor(v, x) }
                Aviso::Biblioteca { ahora } => self.biblioteca(v, &ahora),
                Aviso::SinCambios => {
                    a.escaneando.set(false);
                    if let Some(n) = self.antes.take() { mando::biblioteca_leida(v, n) }
                    v.a.cambia();
                }
                Aviso::Etiquetas => {
                    if let Some(p) = pagina() { a.con_biblioteca(|b| p.cuenta(b)) }
                    if a.actual.get().is_some() { detalles(a) }
                    v.a.cambia();
                }
                Aviso::Bpm => v.a.cambia(),
                Aviso::Imagen(d) => mando::olvida_carpeta(v, &d),
                Aviso::Usuario => { a.mira_playlists(); mando::rehace(v) }
                Aviso::AbrirWeb(u) => mando::abre_web(&u),
                Aviso::Nota(x) => mando::toast_de(v, x, 5.0),
                _ => opciones_datos::aviso(v, x),
            }
        }
        for f in std::mem::take(&mut *a.buzon.vueltas.lock().unwrap()) {
            f(v);
        }
        if std::mem::take(&mut a.sin.lock().unwrap().nuevas) {
            completa::arte(v);
            v.a.cambia();
        }
        self.pendientes(v);
    }
    fn hora(&mut self, v: &mut Ventana, cual: u32) {
        match cual {
            hora::TOAST => { *app().toast.borrow_mut() = None; v.a.cambia() }
            hora::RELOJ => self.posicion(v, false),
            hora::VISTA => self.vista(v),
            hora::SUENO => mando::tic_sueno(v),
            hora::TAMANO => marco::apunta(v),
            hora::LETRA => self.letra(v),
            hora::QUIETO => completa::quieto(v),
            hora::BAJA => mando::baja(v),
            hora::REPOSO => sistema::reposo(v),
            hora::AJ_CURVA => opciones::colocado(v),
            _ => {}
        }
        self.pendientes(v);
    }
    fn cierra(&mut self, v: &mut Ventana) -> bool {
        opciones::cierra_ya(v);
        completa::cierra(v, false);
        marco::apunta(v);
        if marco::se_esconde() {
            let _ = unsafe { ShowWindowAsync(v.hwnd, SW_HIDE) };
            return false;
        }
        bandeja::quita(v);
        let _ = unsafe { ShowWindow(v.hwnd, SW_HIDE) };
        app().cierra();
        true
    }
    fn separado(&mut self, v: &mut Ventana) {
        marco::cabe(v);
    }
    fn medida(&mut self, v: &mut Ventana) {
        marco::cabe(v);
        app().casa(|c| c.en_segundo_plano(!v.a_la_vista_ya() && !mini::abierto()));
        marco::cambia_estado(v);
        if v.a_la_vista_ya() {
            v.ya_no(hora::REPOSO);
            v.dentro_de(0.0, hora::RELOJ);
            // al volver, la línea ya está en su sitio en el primer fotograma
            if app().letras.con_tiempo() {
                app().letras.directa.set(true);
                self.letra(v);
            }
            v.dentro_de(1000.0, hora::TAMANO);
        } else {
            if !mini::abierto() { v.ya_no(hora::RELOJ) }
            v.ya_no(hora::LETRA);
            // con un respiro: si solo se minimiza un momento no hay nada que soltar
            v.dentro_de(5000.0, hora::REPOSO);
        }
    }
    fn mensaje(&mut self, v: &mut Ventana, m: u32, w: WPARAM, l: LPARAM) -> Option<isize> {
        if m == WM_ENDSESSION && w.0 != 0 {
            // se apaga el PC: no habrá otra ocasión de guardar
            marco::apunta(v);
            bandeja::quita(v);
            app().cierra();
            std::process::exit(0);
        }
        if m == WM_MOUSEWHEEL {
            let z = app().ajustes.borrow().zoom;
            mando::zoom(v, z + if (w.0 >> 16) as i16 > 0 { 0.1 } else { -0.1 }, true);
            return Some(0);
        }
        if m == self.trae && m != 0 {
            marco::trae(v);
            return Some(0);
        }
        if let Some(fuera) = sistema::aparte(m, w, l) && v.aparta(fuera && app().ajustes.borrow().light_when_away) {
            self.medida(v);
            let _ = v.pinta();
        }
        if sistema::mensaje(v, m, w) {
            return Some(0);
        }
        bandeja::mensaje(v, m, l).or_else(|| marco::mensaje(v, m, w, l))
    }
}
impl Mando {
    fn pendientes(&mut self, v: &mut Ventana) {
        loop {
            let x = std::mem::take(&mut *app().luego.borrow_mut());
            if x.is_empty() {
                break;
            }
            for f in x {
                f(v);
            }
        }
    }
}

fn avisa(titulo: &str, x: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(x), &HSTRING::from(titulo), MB_ICONERROR) };
}

/// La versión para probar trabaja con una copia: la de siempre puede seguir abierta y no se le toca nada.
/// Da la carpeta con la que se nombran las canciones en línea en lo copiado: la de los datos de siempre.
fn copia_de_datos() -> Option<String> {
    if !cfg!(feature = "prueba") || std::env::var_os("ECHOPLEX_DATA").is_some() {
        return None;
    }
    // ECHOPLEX_COPIA: otra carpeta de la que copiar, para comprobar esto sin tocar la de verdad
    let de = std::env::var("ECHOPLEX_COPIA").unwrap_or_else(|_| datos::ajustes::carpeta_de_datos());
    let a = format!("{de}-Nativo");
    let (d, h) = (std::path::Path::new(&de), std::path::Path::new(&a));
    if !h.join("settings.json").exists() && ["covers", "online"].iter().all(|c| std::fs::create_dir_all(h.join(c)).is_ok()) {
        // lo pendiente de enviar a Last.fm no: se enviaría dos veces
        for f in ["userdata.json", "metadata.json", "bpm-local.json", "bpm-online.json", "discord-covers.json", "loudness.json"] {
            let _ = std::fs::copy(d.join(f), h.join(f));
        }
        // también los índices de las carpetas en línea: sin ellos se vuelven a listar enteras
        for c in ["covers", "online"] {
            for f in std::fs::read_dir(d.join(c)).into_iter().flatten().flatten().filter(|f| f.path().is_file()) {
                let _ = std::fs::copy(f.path(), h.join(c).join(f.file_name()));
            }
        }
        let _ = std::fs::copy(d.join("settings.json"), h.join("settings.json"));
        let (mut s, donde) = Ajustes::cargar(&a);
        // con la otra abierta, se pisarían
        (s.remote_enabled, s.global_hotkeys) = (false, false);
        let _ = donde.guardar(&s);
    }
    // aún no hay más hilos
    unsafe { std::env::set_var("ECHOPLEX_DATA", a) };
    Some(datos::rutas::unir(&de, "online"))
}

fn main() {
    let nombres_en_linea = copia_de_datos();
    let empieza = std::time::Instant::now();
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    // una por carpeta de datos: dos a la vez se pisarían lo guardado
    let datos = datos::ajustes::carpeta_de_datos();
    // un fallo de los que cierran el programa: queda escrito dónde fue
    let d = datos.clone();
    std::panic::set_hook(Box::new(move |x| {
        let _ = std::fs::write(std::path::Path::new(&d).join("fallo-nativo.txt"), format!("Echoplex {}\n{x}\n", env!("CARGO_PKG_VERSION")));
        eprintln!("{x}");
    }));
    // los de la tarjeta gráfica no lo cierran, pero conviene saber cuál es y qué le pasa
    let _ = motor::tarjeta::APUNTA.set(|x| {
        use std::io::Write;
        let f = std::path::Path::new(&datos::ajustes::carpeta_de_datos()).join("graficos.txt");
        let grande = std::fs::metadata(&f).is_ok_and(|m| m.len() > 64 * 1024);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).write(true).append(!grande).truncate(grande).open(f) {
            let _ = writeln!(f, "Echoplex {}. {x}", env!("CARGO_PKG_VERSION"));
        }
    });
    let clave: String = datos.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    let trae = unsafe { RegisterWindowMessageW(&HSTRING::from(format!("Echoplex.Trae.{clave}"))) };
    // con los datos de siempre, la misma marca que las versiones de .NET (hasta la 2.0.5): tampoco pueden estar abiertas a la vez
    let de_siempre = std::env::var_os("ECHOPLEX_DATA").is_none();
    let marca = if de_siempre { "Echoplex.SingleInstance".into() } else { format!("Local\\EchoplexNativo.{clave}") };
    let solo = unsafe { CreateMutexW(None, true, &HSTRING::from(marca)) };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // la que ya está abierta sabrá qué enseñar: puede estar en la bandeja o en el mini reproductor
        unsafe {
            let _ = AllowSetForegroundWindow(u32::MAX);
            let _ = PostMessageW(Some(HWND_BROADCAST), trae, WPARAM(0), LPARAM(0));
            if de_siempre && let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(ENSENA)) {
                let _ = SetEvent(e);
            }
        }
        return;
    }
    let (buzon, sin) = (Arc::new(Buzon::default()), Arc::new(Mutex::new(tapas::Sin::default())));
    let b = buzon.clone();
    let mut o = Opciones { nombres_en_linea, ..Opciones::nuevas(VERSION) };
    // para probar las actualizaciones sin GitHub
    if let (true, Ok(x)) = (cfg!(feature = "prueba"), std::env::var("ECHOPLEX_RELEASES")) {
        o.sitios.releases = x;
    }
    let casa = Casa::abrir(o, move |x| {
        b.avisos.lock().unwrap().push(x);
        b.despierta();
    });
    let casa = match casa { Ok(c) => c, Err(e) => return avisa("Echoplex", &format!("No se pudo abrir Echoplex: {e}")) };
    let a = App::abre(casa, buzon.clone(), sin.clone());
    a.mira_reproductor();
    let s: Ajustes = a.ajustes.borrow().clone();
    let b = buzon.clone();
    let bytes = tapas::bytes(a.nucleo.clone(), sin, move || b.despierta());
    // para probar sin molestar: ECHOPLEX_VENTANA=x,y,ancho,alto, sin quitar el foco a nadie
    // (con «,marco» detrás, con el marco de verdad)
    let con_marco = std::env::var("ECHOPLEX_VENTANA").is_ok_and(|x| x.ends_with(",marco"));
    let prueba = std::env::var("ECHOPLEX_VENTANA").ok().and_then(|x| { let v: Vec<i32> = x.split(',').filter_map(|n| n.parse().ok()).collect(); <[i32; 4]>::try_from(v).ok() });
    let (sitio, estilo) = match prueba { Some([x, y, w, h]) => ((x, y, w, h), if con_marco { marco::estilo(&s) } else { WS_POPUP }), None => (marco::sitio(&s), marco::estilo(&s)) };
    let mal = std::cell::RefCell::new(None);
    let r = Ventana::nueva("Echoplex", sitio, estilo, prueba.is_none(), bytes, |ar| {
        ar.animaciones = s.animations;
        ar.columnas = columnas::guardadas(&s);
        for (que, d) in [("tema", TEMA), ("colores", &*mando::colores(a))] {
            match motor::xaml::leer(d, &mut ar.nombres) { Ok(d) => ar.carga_recursos(&d), Err(e) => *mal.borrow_mut() = Some(format!("{que}: {e:?}")) }
        }
        let n = motor::xaml::leer(PRINCIPAL, &mut ar.nombres).expect("el diseño no se puede leer");
        ar.crea(&Rc::new(n), None, Some(a.yo.get().unwrap().clone()))
    }, Box::new(Mando { trae, ..Default::default() }));
    if let Some(e) = mal.borrow().as_ref() {
        return avisa("Echoplex", e);
    }
    let v = match r { Ok(v) => v, Err(e) => return avisa("Echoplex", &format!("No se pudo abrir la ventana: {e}")) };
    {
        let mut v = v.borrow_mut();
        let h = v.hwnd.0 as isize;
        marco::monta(&mut v, &s, prueba.is_some() && !con_marco);
        a.rep.enganchar_ventana(h);
        if s.exclusive_mode { a.rep.poner_exclusivo(true, s.exclusive_device_id.clone()); }
        buzon.hwnd.store(h, std::sync::atomic::Ordering::Release);
        espera_avisos(buzon.clone(), de_siempre);
        v.a.delante = id(&v, "FullView");
        luces(&mut v);
        if prueba.is_none() || con_marco { bandeja::pon(&v); }
        sistema::engancha(&v);
    }
    // ya con todo puesto, y maximizada si lo estaba: si no, se vería cambiar
    {
        let h = v.borrow().hwnd;
        unsafe {
            if prueba.is_none() { let _ = ShowWindow(h, if s.maximized { SW_SHOWMAXIMIZED } else { SW_SHOW }); }
            else if con_marco && s.maximized { let _ = ShowWindowAsync(h, SW_MAXIMIZE); }
        }
    }
    actualiza::al_abrir();
    buzon.despierta();
    if std::env::var_os("ECHOPLEX_TIEMPOS").is_some() {
        let _ = std::fs::write(std::path::Path::new(&datos).join("tiempos.txt"), format!("ventana: {:.0} ms\n", empieza.elapsed().as_secs_f64() * 1e3));
    }
    motor::ventana::atiende();
    actualiza::reinicia_si_toca(|| if let Ok(m) = solo { let _ = unsafe { CloseHandle(m) }; });
}
