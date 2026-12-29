//! Lo que se puede hacer en la ventana: ir a páginas, avisar, preguntar, tocar playlists y carpetas.
use crate::app::{App, Sueno, app, hora, renueva_arbol};
use crate::arbol;
use crate::menus::Menu;
use crate::modelos::t;
use crate::paginas::{Cuerpo, Destino, Pag, clave_de_problema};
use datos::biblioteca::{RUTA_TODA, TODA};
use datos::formato::miles;
use datos::paginas::Clase;
use datos::texto::iguales;
use motor::arbol::{Id, V};
use motor::globos::Donde;
use motor::ventana::Ventana;
use std::cell::RefCell;
use std::rc::Rc;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, PCWSTR, w};

pub fn id(v: &Ventana, nombre: &str) -> Option<Id> {
    v.a.con_nombre(v.raiz, nombre)
}
pub fn pon(v: &mut Ventana, i: Id, p: &str, x: V) {
    let n = v.a.nombres.de(p);
    v.a.pon(i, n, x);
}

// ---------- avisos ----------

pub fn toast(v: &mut Ventana, texto: impl AsRef<str>) {
    toast_de(v, texto, 2.6);
}
pub fn toast_de(v: &mut Ventana, texto: impl AsRef<str>, segundos: f64) {
    *app().toast.borrow_mut() = Some(texto.as_ref().into());
    v.dentro_de(segundos * 1e3, hora::TOAST);
    v.a.cambia();
}

type Tras = Box<dyn Fn(&mut Ventana, String)>;
thread_local! { static DIALOGO: RefCell<Option<Tras>> = const { RefCell::new(None) }; }
const DIALOGO_FUERA: u32 = 900;

/// `inicial`: con un campo para escribir (y lo que lleva puesto).
#[allow(clippy::too_many_arguments)]
pub fn pregunta(v: &mut Ventana, titulo: &str, mensaje: &str, inicial: Option<&str>, ok: &str, peligro: bool, tras: impl Fn(&mut Ventana, String) + 'static) {
    ensena(v, titulo, mensaje, inicial, ok, peligro, true, Box::new(tras));
}
pub fn informa(v: &mut Ventana, titulo: &str, mensaje: &str) {
    ensena(v, titulo, mensaje, None, "Cerrar", false, false, Box::new(|_, _| {}));
}
#[allow(clippy::too_many_arguments)]
fn ensena(v: &mut Ventana, titulo: &str, mensaje: &str, inicial: Option<&str>, ok: &str, peligro: bool, cancelar: bool, tras: Tras) {
    let Some(host) = id(v, "DialogHost") else { return };
    let ve = |x: bool| t(if x { "Visible" } else { "Collapsed" });
    v.cierra_menus();
    for (n, p, x) in [
        ("TitleText", "Text", t(titulo)), ("MessageText", "Text", t(mensaje)), ("MessageText", "Visibility", ve(!mensaje.is_empty())), ("InputLabel", "Visibility", ve(false)), ("Input", "Visibility", ve(inicial.is_some())),
        ("Input2Label", "Visibility", ve(false)), ("Input2", "Visibility", ve(false)), ("CancelButton", "Visibility", ve(cancelar)), ("OkButton", "Content", t(ok)),
    ] {
        if let Some(i) = v.a.con_nombre(host, n) {
            pon(v, i, p, x);
        }
    }
    if let Some(i) = v.a.con_nombre(host, "OkButton") {
        if peligro {
            pon(v, i, "Background", t("#E03E3E"));
        } else {
            let n = v.a.nombres.de("Background");
            v.a.quita_puesto(i, n);
        }
    }
    pon(v, host, "Visibility", t("Visible"));
    if let (Some(x), Some(i)) = (inicial, v.a.con_nombre(host, "Input")) {
        v.escribe(i, "Text", t(x));
        v.enfoca(Some(i));
        v.selecciona_todo(i);
    } else {
        v.enfoca(None);
    }
    DIALOGO.with(|d| *d.borrow_mut() = Some(tras));
    if let Some(c) = v.a.con_nombre(host, "DialogCard") {
        v.abre_tarjeta(c);
    }
    v.a.cambia();
}
pub fn hay_dialogo() -> bool {
    DIALOGO.with(|d| d.borrow().is_some())
}
pub fn responde(v: &mut Ventana, si: bool) {
    let Some(host) = id(v, "DialogHost") else { return };
    let mut texto = String::new();
    if let Some(i) = v.a.con_nombre(host, "Input") {
        let (ve, tx) = (v.a.nombres.de("Visibility"), v.a.nombres.de("Text"));
        if &*v.a.valor(i, ve).texto() == "Visible" {
            texto = v.a.valor(i, tx).texto().trim().to_owned();
            if si && texto.is_empty() {
                return;
            }
        }
    }
    let Some(f) = DIALOGO.with(|d| d.borrow_mut().take()) else { return };
    v.enfoca(None);
    let fuera = v.a.con_nombre(host, "DialogCard").is_none_or(|c| !v.cierra_tarjeta(c, DIALOGO_FUERA));
    if fuera {
        quita_dialogo(v);
    }
    if si {
        f(v, texto);
    }
}
pub fn acabada(v: &mut Ventana, aviso: u32) {
    if aviso == DIALOGO_FUERA && !hay_dialogo() {
        quita_dialogo(v);
    }
}
fn quita_dialogo(v: &mut Ventana) {
    if let Some(h) = id(v, "DialogHost") {
        pon(v, h, "Visibility", t("Collapsed"));
        v.a.cambia();
    }
}

// ---------- ir de página en página ----------

fn rueda_de_pagina(v: &Ventana) -> Option<Id> {
    v.dentro(id(v, "PageHost")?, "ScrollViewer")
}
fn apunta_bajada(v: &Ventana) {
    if let (Some(p), Some(s)) = (app().pag(), rueda_de_pagina(v)) {
        p.bajada.set(v.bajado.get(&s).map_or(0.0, |b| b.1));
    }
}
fn pon_pagina(v: &mut Ventana, p: Rc<Pag>, anima: bool) {
    let a = app();
    let sitio = (id(v, "PageHost"), id(v, "TransitionShot"), id(v, "Shards"));
    if let (true, (Some(h), Some(f), Some(t))) = (anima, sitio) {
        v.sale_pagina(h, f, t);
    }
    let carpeta = match &p.cuerpo {
        Cuerpo::Canciones(c) if c.p.clase == Clase::Carpeta => c.p.carpeta.filter(|c| *c != TODA).map(|c| a.con_biblioteca(|b| b.ruta_carpeta(c))),
        _ => None,
    };
    // el buscador de arriba va con la página: lo que se busca en ella o, en otra, nada
    let q = if let Cuerpo::Buscar(s) = &p.cuerpo { t(&*s.texto.borrow()) } else { t("") };
    a.extra.borrow_mut().insert("TopSearch", q);
    arbol::marca(a, carpeta.as_deref());
    *a.pagina.borrow_mut() = Some(p);
    v.a.cambia();
    if let (true, Some(h)) = (anima, sitio.0) {
        v.entra_pagina(h);
    }
    v.dentro_de(0.0, hora::BAJA);
    v.dentro_de(300.0, hora::VISTA);
    crate::luces(v);
}
/// Tras colocarse la página: por donde iba.
pub fn baja(v: &mut Ventana) {
    if let (Some(p), Some(s)) = (app().pag(), rueda_de_pagina(v)) {
        v.baja_a(s, p.bajada.get());
        if matches!(p.cuerpo, Cuerpo::Buscar(_)) && let Some(c) = id(v, "PageHost").and_then(|h| v.dentro(h, "TextBox")) {
            v.enfoca(Some(c));
        }
    }
}
pub fn ve_a(v: &mut Ventana, d: Destino) {
    let a = app();
    if !a.cargada.get() {
        return;
    }
    if a.pag().is_some_and(|p| p.destino == d && !matches!(d, Destino::Buscar)) {
        return;
    }
    let Some(p) = Pag::hace(a, d) else { return };
    apunta_bajada(v);
    if let Some(antes) = a.pag() {
        a.atras.borrow_mut().push(antes);
        a.adelante.borrow_mut().clear();
    }
    let salud = p.destino == Destino::Salud;
    pon_pagina(v, p, true);
    if salud {
        revisa(v);
    }
}
pub fn abre(v: &mut Ventana, contexto: &str) {
    if let Some(id) = contexto.strip_prefix("playlist:") {
        app().nucleo.refrescar_lista(id, false);
    }
    if let Some(q) = contexto.strip_prefix("search:") {
        return ve_a(v, Destino::Encontradas(q.into()));
    }
    ve_a(v, Destino::Contexto(contexto.into()));
}
pub fn atras(v: &mut Ventana, adelante: bool) {
    let a = app();
    let (de, a_) = if adelante { (&a.adelante, &a.atras) } else { (&a.atras, &a.adelante) };
    let Some(mut p) = de.borrow_mut().pop() else { return };
    apunta_bajada(v);
    if let Some(x) = a.pag() {
        a_.borrow_mut().push(x);
    }
    if p.vuelta != a.vuelta.get() && let Some(n) = Pag::hace(a, p.destino.clone()) {
        n.como(&p);
        p = n;
    }
    pon_pagina(v, p, true);
}
/// Vuelve a hacer la página de ahora (han cambiado sus datos), sin moverse de donde está.
pub fn rehace(v: &mut Ventana) {
    let a = app();
    let Some(p) = a.pag() else { return };
    if matches!(p.cuerpo, Cuerpo::Salud(..)) {
        return;
    }
    apunta_bajada(v);
    match Pag::hace(a, p.destino.clone()) {
        Some(n) => { n.como(&p); pon_pagina(v, n, false) }
        None => ve_a(v, Destino::Inicio),
    }
}
/// Solo si enseña ese contexto.
pub fn rehace_si(v: &mut Ventana, c: &str) {
    if app().pag().is_some_and(|p| matches!(&p.destino, Destino::Contexto(x) if x == c) || matches!(p.cuerpo, Cuerpo::Inicio(_))) {
        rehace(v);
    }
}
pub fn al_album(v: &mut Ventana, n: u32) {
    let c = app().con_biblioteca(|b| format!("album:{}", datos::catalogo::clave_album_de(b, n)));
    abre(v, &c);
}
pub fn busca(v: &mut Ventana) {
    if app().arriba() && let Some(c) = id(v, "TopSearchBox") {
        if app().pag().is_none_or(|p| p.destino != Destino::Buscar) {
            ve_a(v, Destino::Buscar);
        }
        v.enfoca(Some(c));
        v.selecciona_todo(c);
        return;
    }
    if app().pag().is_some_and(|p| p.destino == Destino::Buscar) {
        if let Some(c) = id(v, "PageHost").and_then(|h| v.dentro(h, "TextBox")) {
            v.enfoca(Some(c));
            v.selecciona_todo(c);
        }
    } else {
        ve_a(v, Destino::Buscar);
    }
}
pub fn busca_arriba(v: &mut Ventana, q: &str) {
    if !app().pag().is_some_and(|p| p.destino == Destino::Buscar) {
        if q.trim().is_empty() {
            return;
        }
        // lo escrito se queda: abrir la página lo vaciaría, y ya puede haber más letras que en `q`
        let escrito = app().extra.borrow().get("TopSearch").cloned();
        ve_a(v, Destino::Buscar);
        app().extra.borrow_mut().insert("TopSearch", escrito.unwrap_or_else(|| t(q)));
    }
    if let Some(p) = app().pag() {
        p.busca(q);
        v.a.cambia();
    }
}
pub fn suena_buscada(p: &Pag, i: usize, n: u32) {
    let (a, Cuerpo::Buscar(s)) = (app(), &p.cuerpo) else { return app().suena_cancion(n) };
    if a.actual.get() == Some(n) {
        return a.rep.sonar_o_pausar();
    }
    let q = s.texto.borrow().trim().to_owned();
    let v = a.encuentra(&a.nucleo.biblioteca(), &q).canciones;
    let i = if v.get(i) == Some(&n) { Some(i) } else { v.iter().position(|x| *x == n) };
    a.casa(|c| c.sonar_canciones(&format!("search:{q}"), &format!("Búsqueda «{q}»"), &v, i));
}
fn revisa(_v: &mut Ventana) {
    let a = app();
    let (n, buzon) = (a.nucleo.clone(), a.buzon.clone());
    let _ = std::thread::Builder::new().name("salud".into()).spawn(move || {
        let b = n.biblioteca();
        let port = n.portadas();
        let r = datos::salud::revisar(&b, &port, &n.linea, &mut |x| {
            if let Some(x) = x {
                let x = x.to_owned();
                buzon.vuelve(move |v| if let Some(p) = app().pag() && let Cuerpo::Salud(_, e) = &p.cuerpo { *e.borrow_mut() = x; v.a.cambia() });
            }
            true
        });
        if let Some(r) = r {
            buzon.vuelve(|v| { crate::paginas::pon_informe(app(), r); v.a.cambia() });
        }
    });
}
pub fn problema(v: &mut Ventana, clave: &str) {
    if let Some(k) = app().pag().and_then(|p| clave_de_problema(&p, clave)) {
        ve_a(v, Destino::Problema(k));
    }
}

// ---------- panel derecho ----------

/// `si`: abrirlo aunque ya lo esté; si no, el mismo botón lo cierra.
pub fn pestana(v: &mut Ventana, cual: &str, si: bool) {
    app().cambia_ajustes(|x| {
        if !si && x.show_right_panel && x.right_panel_tab == cual {
            x.show_right_panel = false;
        } else {
            x.show_right_panel = true;
            x.right_panel_tab = cual.into();
        }
    });
    v.a.cambia();
    if cual == "lyrics" {
        crate::letras::coloca(v, 0.0);
    }
}

// ---------- cola, favoritas y radio ----------

pub fn encola(v: &mut Ventana, ns: &[u32], enseguida: bool) {
    if ns.is_empty() {
        return;
    }
    let a = app();
    let ids = a.nucleo.ids(ns);
    if enseguida { a.rep.encolar_en(ids, 0) } else { a.rep.encolar(ids) }
    toast(v, match (ns.len(), enseguida) {
        (1, true) => "Sonará a continuación".into(),
        (1, false) => "Añadida a la cola".into(),
        (n, true) => format!("{n} canciones sonarán a continuación"),
        (n, false) => format!("{n} canciones añadidas a la cola"),
    });
}
pub fn favoritas(v: &mut Ventana, ns: &[u32], si: bool) {
    let a = app();
    a.casa(|c| ns.iter().for_each(|n| { c.favorita(*n, si); }));
    toast(v, match (ns.len(), si) {
        (1, true) => "Añadida a Favoritas".into(),
        (1, false) => "Quitada de Favoritas".into(),
        (n, true) => format!("{n} añadidas a Favoritas"),
        (n, false) => format!("{n} quitadas de Favoritas"),
    });
    rehace_si(v, "favorites");
}
pub fn cambia_favorita(v: &mut Ventana, n: u32) {
    let si = app().con_biblioteca(|b| !b.cancion(n).es(datos::cancion::marca::FAVORITA));
    favoritas(v, &[n], si);
}
pub fn radio(v: &mut Ventana, n: u32) {
    let a = app();
    a.casa(|c| c.radio(n));
    let x = a.con_biblioteca(|b| b.titulo(n).to_owned());
    toast(v, format!("Radio de «{x}»"));
}

// ---------- playlists ----------

pub fn nueva_playlist(v: &mut Ventana, con: Option<Vec<u32>>) {
    let n = con.as_ref().map_or(0, Vec::len);
    let m = match n { 0 => String::new(), 1 => "Se añadirá 1 canción.".into(), n => format!("Se añadirán {n} canciones.") };
    let nombre = format!("Mi playlist n.º {}", app().con_usuario(|u| u.playlists().len()) + 1);
    pregunta(v, "Nueva playlist", &m, Some(&nombre), "Crear", false, move |v, x| {
        let a = app();
        let rutas: Vec<String> = a.con_biblioteca(|b| con.iter().flatten().map(|n| b.ruta(*n)).collect());
        let id = a.casa(|c| c.cambiar_usuario(|u, _| u.crear_playlist(&x, rutas.iter().map(String::as_str), None)));
        a.mira_playlists();
        toast(v, format!("Playlist «{x}» creada"));
        if con.is_none() {
            abre(v, &format!("playlist:{id}"));
        }
    });
}
fn nombre_de(id: &str) -> Option<(String, bool)> {
    app().con_usuario(|u| u.playlist(id).map(|p| (p.nombre.clone(), p.reglas.is_some())))
}
pub fn a_playlist(v: &mut Ventana, id: &str, ns: &[u32]) {
    let Some((nombre, lista)) = nombre_de(id) else { return };
    if lista {
        return toast_de(v, format!("«{nombre}» es inteligente: sus canciones las eligen sus reglas (clic derecho → Editar reglas)"), 5.0);
    }
    let a = app();
    let rutas: Vec<String> = a.con_biblioteca(|b| ns.iter().map(|n| b.ruta(*n)).collect());
    let n = a.casa(|c| c.cambiar_usuario(|u, _| u.anadir_a_playlist(id, rutas.iter().map(String::as_str))));
    toast(v, match n { 0 => format!("Ya estaba en «{nombre}»"), 1 => format!("Añadida a «{nombre}»"), n => format!("{n} canciones añadidas a «{nombre}»") });
    olvida_tapa(v, &format!("p:{id}"));
    rehace_si(v, &format!("playlist:{id}"));
}
pub fn quita_de_playlist(v: &mut Ventana, id: &str, ns: &[u32]) {
    let Some((nombre, lista)) = nombre_de(id) else { return };
    if lista {
        return toast_de(v, format!("«{nombre}» es inteligente: sus canciones las eligen sus reglas (clic derecho → Editar reglas)"), 5.0);
    }
    let a = app();
    let rutas: Vec<String> = a.con_biblioteca(|b| ns.iter().map(|n| b.ruta(*n)).collect());
    a.casa(|c| c.cambiar_usuario(|u, _| u.quitar_de_playlist(id, rutas.iter().map(String::as_str))));
    olvida_tapa(v, &format!("p:{id}"));
    rehace_si(v, &format!("playlist:{id}"));
}
pub fn mueve_en_playlist(v: &mut Ventana, id: &str, n: u32, cuanto: isize) {
    let a = app();
    let ruta = a.con_biblioteca(|b| b.ruta(n));
    a.casa(|c| c.cambiar_usuario(|u, _| u.mover_en_playlist(id, &ruta, cuanto)));
    rehace_si(v, &format!("playlist:{id}"));
}
pub fn renombra(v: &mut Ventana, id: &str) {
    let Some((nombre, _)) = nombre_de(id) else { return };
    let id = id.to_owned();
    pregunta(v, "Renombrar playlist", "", Some(&nombre), "Guardar", false, move |v, x| {
        app().casa(|c| c.cambiar_usuario(|u, _| u.renombrar_playlist(&id, &x)));
        app().mira_playlists();
        v.a.cambia();
        rehace_si(v, &format!("playlist:{id}"));
    });
}
pub fn elimina(v: &mut Ventana, id: &str) {
    let Some((nombre, _)) = nombre_de(id) else { return };
    let id = id.to_owned();
    pregunta(v, "Eliminar playlist", &format!("¿Eliminar «{nombre}»? Las canciones no se borran de tu disco."), None, "Eliminar", true, move |v, _| {
        let a = app();
        a.casa(|c| c.cambiar_usuario(|u, _| u.borrar_playlist(&id)));
        a.mira_playlists();
        toast(v, format!("Playlist «{nombre}» eliminada"));
        let c = Destino::Contexto(format!("playlist:{id}"));
        a.atras.borrow_mut().retain(|p| p.destino != c);
        a.adelante.borrow_mut().retain(|p| p.destino != c);
        if a.pag().is_some_and(|p| p.destino == c) {
            *a.pagina.borrow_mut() = None;
            ve_a(v, Destino::Inicio);
        } else {
            rehace_si(v, "");
        }
    });
}
pub fn importa(v: &mut Ventana) {
    elige(v, Elige::Abrir("Importar playlist", vec![("Playlists M3U (*.m3u;*.m3u8)", "*.m3u;*.m3u8"), ("Todos los archivos", "*.*")]), |v, f| {
        let a = app();
        let bytes = match std::fs::read(&f) { Ok(b) => b, Err(e) => return informa(v, "No se pudo importar", &e.to_string()) };
        let (ns, faltan) = a.con_biblioteca(|b| datos::listas::de_m3u(b, &f, &bytes, &a.nucleo.linea));
        if ns.is_empty() {
            return informa(v, "No se pudo importar", "Ninguna canción de esa playlist está en tu biblioteca.");
        }
        let nombre = datos::rutas::sin_extension(datos::rutas::nombre(&f)).to_owned();
        let rutas: Vec<String> = a.con_biblioteca(|b| ns.iter().map(|n| b.ruta(*n)).collect());
        let id = a.casa(|c| c.cambiar_usuario(|u, _| u.crear_playlist(&nombre, rutas.iter().map(String::as_str), None)));
        a.mira_playlists();
        toast_de(v, format!("Playlist «{nombre}» importada: {} canciones{}", ns.len(), if faltan > 0 { format!(" ({faltan} no están en tu biblioteca)") } else { String::new() }), 6.0);
        abre(v, &format!("playlist:{id}"));
    });
}
pub fn exporta(v: &mut Ventana, id: &str) {
    let Some((nombre, _)) = nombre_de(id) else { return };
    let id = id.to_owned();
    let archivo: String = nombre.chars().filter(|c| !c.is_control() && !"\"<>|:*?\\/".contains(*c)).collect::<String>() + ".m3u8";
    elige(v, Elige::Guardar("Exportar playlist", archivo, vec![("Playlist M3U (UTF-8) (*.m3u8)", "*.m3u8"), ("Playlist M3U (*.m3u)", "*.m3u")]), move |v, f| {
        let a = app();
        let b = a.nucleo.biblioteca();
        let ns = a.con_usuario(|u| u.playlist(&id).map(|p| b.resolver(u.canciones_de(p)))).unwrap_or_default();
        match std::fs::write(&f, datos::listas::a_m3u(&b, &ns, &a.nucleo.linea)) {
            Ok(()) => toast(v, format!("Playlist «{nombre}» exportada")),
            Err(e) => informa(v, "No se pudo exportar", &e.to_string()),
        }
    });
}

// ---------- carpetas ----------

fn nombre_de_carpeta(r: &str) -> String {
    if r == RUTA_TODA { "Toda tu música".into() } else { app().con_biblioteca(|b| b.buscar_carpeta(r).map(|c| b.nombre_visible(c))).unwrap_or_else(|| datos::rutas::nombre(r).into()) }
}
pub fn anade_raiz(v: &mut Ventana) {
    elige(v, Elige::Carpetas("Añade carpetas de música"), |v, f| {
        let a = app();
        let mut raices = a.ajustes.borrow().music_roots.clone();
        let mut hay = false;
        for f in f.split('\n').map(datos::rutas::normalizar) {
            if raices.iter().any(|r| iguales(r, &f) || datos::rutas::dentro(&f, r)) {
                continue;
            }
            raices.retain(|r| !datos::rutas::dentro(r, &f));
            raices.push(f);
            hay = true;
        }
        if !hay {
            return toast_de(v, "Esa carpeta ya está en tu biblioteca", 4.0);
        }
        a.falta_carpeta.set(false);
        a.escaneando.set(true);
        *a.estado.borrow_mut() = "Cargando tu biblioteca…".into();
        a.cambia_ajustes(|x| x.music_roots = raices);
        toast_de(v, "Leyendo la carpeta…", 4.0);
    });
}
pub fn quita_raiz(v: &mut Ventana, r: &str) {
    let a = app();
    let nombre = nombre_de_carpeta(r);
    if let Some(s) = a.nucleo.linea.0.source_of(r) {
        a.casa(|c| c.quitar_en_linea(&s.id));
    } else {
        a.cambia_ajustes(|x| x.music_roots.retain(|y| !iguales(y, r)));
    }
    toast_de(v, format!("Carpeta quitada de la biblioteca: {nombre}"), 4.0);
}
pub fn solo_locales(v: &mut Ventana, si: bool) {
    app().cambia_ajustes(|x| x.only_local_folders = si);
    renueva_arbol(app());
    v.a.cambia();
}
/// `None`: vuelve a seguir el ajuste general.
pub fn nombres(v: &mut Ventana, r: &str, si: Option<bool>) {
    app().cambia_ajustes(|x| x.poner_nombres(r, si));
    let n = nombre_de_carpeta(r);
    toast(v, match si { Some(true) => format!("{n}: nombres de fichero"), Some(false) => format!("{n}: metadatos"), None => format!("{n}: sigue el ajuste general") });
    rehace(v);
}
pub fn mantiene(v: &mut Ventana, ns: &[u32], carpeta: Option<String>, si: bool) {
    let a = app();
    let (rutas, nube) = a.con_biblioteca(|b| (ns.iter().map(|n| b.camino(*n)).collect::<Vec<_>>(), ns.iter().filter(|n| crate::app::es_nube(b, **n)).count()));
    let buzon = a.buzon.clone();
    std::thread::spawn(move || {
        if let Some(c) = carpeta {
            datos::onedrive::mantener(&datos::rutas::del_disco(&c), si);
        }
        for r in rutas {
            datos::onedrive::mantener(&r, si);
        }
        buzon.vuelve(|_| app().casa(|c| c.reescanear()));
    });
    toast(v, if si { format!("Descargando {nube} canciones de OneDrive…") } else { "Liberando espacio: quedarán solo en OneDrive".into() });
}

/// Esa carátula ha cambiado: que se vuelva a pedir.
pub fn olvida_tapa(v: &mut Ventana, clave: &str) {
    app().sin.lock().unwrap().claves.remove(clave);
    let c = clave.to_owned();
    v.olvida_fotos(|k| crate::tapas::sin_medida(k) == c);
    v.a.cambia();
}
/// Las de esa carpeta, sus canciones y las de encima (que hacen un mosaico con ellas).
pub fn olvida_carpeta(v: &mut Ventana, r: &str) {
    let toca = |k: &str| k.split_once(':').is_some_and(|(_, x)| iguales(x, r) || datos::rutas::dentro(x, r) || datos::rutas::dentro(r, x)) || k.starts_with('p');
    app().sin.lock().unwrap().claves.retain(|k| !toca(k));
    app().color.borrow_mut().clear();
    v.olvida_fotos(toca);
    rehace(v);
}
pub fn elige_caratula(v: &mut Ventana, r: String) {
    elige(v, Elige::Abrir("Elige la carátula", vec![("Imágenes", "*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.webp"), ("Todos los archivos", "*.*")]), move |v, f| {
        let a = app();
        let dir = datos::rutas::unir(&a.nucleo.dir, "covers");
        let clave = r.to_lowercase().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
        let ya = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let nombre = format!("{clave:016X}-{ya}.{}", datos::rutas::extension(&f).trim_start_matches('.').to_lowercase());
        if !datos::portadas::es_imagen(&f) {
            return toast_de(v, "No se pudo usar esa imagen: no es una imagen", 5.0);
        }
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::copy(&f, datos::rutas::unir(&dir, &nombre))) {
            return toast_de(v, format!("No se pudo usar esa imagen: {e}"), 5.0);
        }
        cambia_caratula(a, &dir, &r, Some(nombre));
        olvida_carpeta(v, &r);
        toast(v, format!("Carátula de «{}» cambiada", datos::rutas::nombre(&r)));
    });
}
fn cambia_caratula(a: &App, dir: &str, r: &str, nueva: Option<String>) {
    let mut vieja = None;
    a.cambia_ajustes(|x| vieja = datos::ajustes::poner_ruta(&mut x.custom_covers, r, nueva));
    if let Some(x) = vieja {
        let _ = std::fs::remove_file(datos::rutas::unir(dir, &x));
    }
}
pub fn quita_caratula(v: &mut Ventana, r: &str) {
    let a = app();
    cambia_caratula(a, &datos::rutas::unir(&a.nucleo.dir, "covers"), r, None);
    olvida_carpeta(v, r);
    toast(v, format!("«{}» vuelve a su carátula original", datos::rutas::nombre(r)));
}
pub fn menu_caratula(v: &mut Ventana) {
    let a = app();
    let Some(r) = a.pag().and_then(|p| match &p.cuerpo { Cuerpo::Canciones(c) => c.p.portada, _ => None }).map(|f| a.con_biblioteca(|b| b.ruta_carpeta(f))) else { return };
    let puesta = datos::ajustes::de_ruta(&a.ajustes.borrow().custom_covers, &r).is_some();
    let mut m = Menu::nuevo();
    let x = r.clone();
    m.pon(if puesta { "Cambiar carátula…" } else { "Poner carátula…" }, "\u{EB9F}", move |v| elige_caratula(v, x.clone()));
    if puesta {
        m.pon("Quitar carátula personalizada", "\u{E711}", move |v| quita_caratula(v, &r));
    }
    m.abre(v, Donde::Raton);
}

// ---------- Windows ----------

pub fn abre_web(url: &str) {
    if url.starts_with("https://") || url.starts_with("http://") {
        lanza(url, None);
    }
}
fn lanza(que: &str, con: Option<String>) {
    let (q, c) = (HSTRING::from(que), con.map(HSTRING::from));
    unsafe { ShellExecuteW(None, w!("open"), &q, c.as_ref().map_or(PCWSTR::null(), |c| PCWSTR(c.as_ptr())), None, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL) };
}
/// Un archivo o una carpeta, en el Explorador (o en el navegador si está en internet).
pub fn enlaza_archivo(_v: &mut Ventana, r: &str, marcado: bool) {
    let linea = &app().nucleo.linea.0;
    if linea.is_online(r) {
        if let Some(u) = linea.web_url(r) {
            abre_web(&u);
        }
    } else {
        lanza("explorer.exe", Some(if marcado { format!("/select,\"{r}\"") } else { format!("\"{r}\"") }));
    }
}
pub fn copia(v: &Ventana, x: &str) -> bool {
    use windows::Win32::System::{DataExchange::*, Memory::*};
    let u: Vec<u16> = x.encode_utf16().chain([0]).collect();
    unsafe {
        if OpenClipboard(Some(v.hwnd)).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let bien = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2).is_ok_and(|h| {
            let p = GlobalLock(h) as *mut u16;
            if p.is_null() {
                return false;
            }
            std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
            let _ = GlobalUnlock(h);
            SetClipboardData(13, Some(windows::Win32::Foundation::HANDLE(h.0))).is_ok()
        });
        let _ = CloseClipboard();
        bien
    }
}

type Filtros = Vec<(&'static str, &'static str)>;
enum Elige {
    /// Una o varias, cada una en su línea.
    Carpetas(&'static str),
    Abrir(&'static str, Filtros),
    Guardar(&'static str, String, Filtros),
}
/// El diálogo de archivos de Windows, en otro hilo: la ventana sigue pintándose detrás.
fn elige(v: &Ventana, que: Elige, tras: impl Fn(&mut Ventana, String) + 'static) {
    thread_local! { static ESPERA: RefCell<Option<Tras>> = const { RefCell::new(None) }; }
    ESPERA.with(|e| *e.borrow_mut() = Some(Box::new(tras)));
    let (h, buzon) = (v.hwnd.0 as isize, app().buzon.clone());
    std::thread::spawn(move || {
        let r = unsafe { pide(HWND(h as _), que) }.ok();
        buzon.vuelve(move |v| if let (Some(r), Some(f)) = (r, ESPERA.with(|e| e.borrow_mut().take())) { f(v, r) });
    });
}
unsafe fn pide(h: HWND, que: Elige) -> windows::core::Result<String> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let clase = if matches!(que, Elige::Guardar(..)) { &FileSaveDialog } else { &FileOpenDialog };
        let d: IFileDialog = CoCreateInstance(clase, None, CLSCTX_INPROC_SERVER)?;
        let (titulo, filtros) = match &que { Elige::Carpetas(x) => (x, &vec![]), Elige::Abrir(x, f) | Elige::Guardar(x, _, f) => (x, f) };
        d.SetTitle(&HSTRING::from(*titulo))?;
        let mut op = d.GetOptions()? | FOS_FORCEFILESYSTEM;
        if matches!(que, Elige::Carpetas(_)) {
            op |= FOS_PICKFOLDERS | FOS_ALLOWMULTISELECT;
        }
        d.SetOptions(op)?;
        let x: Vec<_> = filtros.iter().map(|(a, b)| (HSTRING::from(*a), HSTRING::from(*b))).collect();
        let f: Vec<_> = x.iter().map(|(a, b)| Common::COMDLG_FILTERSPEC { pszName: PCWSTR(a.as_ptr()), pszSpec: PCWSTR(b.as_ptr()) }).collect();
        if !f.is_empty() {
            d.SetFileTypes(&f)?;
        }
        if let Elige::Guardar(_, n, _) = &que {
            d.SetFileName(&HSTRING::from(n))?;
            d.SetDefaultExtension(w!("m3u8"))?;
        }
        d.Show(Some(h))?;
        let ruta = |x: IShellItem| {
            let p = x.GetDisplayName(SIGDN_FILESYSPATH)?;
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            windows::core::Result::Ok(s)
        };
        if matches!(que, Elige::Carpetas(_)) {
            let v = windows::core::Interface::cast::<IFileOpenDialog>(&d)?.GetResults()?;
            let v: Vec<String> = (0..v.GetCount()?).filter_map(|i| ruta(v.GetItemAt(i).ok()?).ok()).collect();
            return Ok(v.join("\n"));
        }
        ruta(d.GetResult()?)
    }
}

// ---------- aspecto ----------

/// El diccionario de colores del tema.
pub fn colores(a: &App) -> String {
    let c = datos::temas::tema(&a.ajustes.borrow().theme).colores();
    let mut s = String::from(r#"<ResourceDictionary xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml">"#);
    for (k, c) in datos::temas::CLAVES.iter().zip(c) {
        let c = if c > 0xffffff { format!("#{c:08X}") } else { format!("#{c:06X}") };
        s += &format!(r#"<SolidColorBrush x:Key="{k}" Color="{c}"/>"#);
    }
    s + "</ResourceDictionary>"
}
pub fn pon_tema(v: &mut Ventana, clave: &str) {
    let a = app();
    let x = datos::temas::tema(clave);
    a.cambia_ajustes(|s| {
        s.theme = x.clave.into();
        if x.oscuro { s.dark_theme = x.clave.into() } else { s.light_theme = x.clave.into() }
    });
    if let Ok(d) = motor::xaml::leer(&colores(a), &mut v.a.nombres) {
        v.a.carga_recursos(&d);
    }
    crate::marco(v);
    crate::luces(v);
    v.a.cambia();
}
pub fn cambia_tema(v: &mut Ventana) {
    let a = app();
    let c = { let s = a.ajustes.borrow(); if a.oscuro() { s.light_theme.clone() } else { s.dark_theme.clone() } };
    pon_tema(v, &c);
}
pub fn animaciones(v: &mut Ventana) {
    let si = !app().ajustes.borrow().animations;
    app().cambia_ajustes(|x| x.animations = si);
    v.a.animaciones = si;
    v.a.cambia();
    crate::luces(v);
    crate::completa::otra_vez(v);
    toast(v, if si { "Animaciones activadas" } else { "Animaciones desactivadas" });
}
pub fn zoom(v: &mut Ventana, z: f64, avisa: bool) {
    let z = (z.clamp(0.7, 2.0) * 10.0).round() / 10.0;
    if avisa {
        app().cambia_ajustes(|x| x.zoom = z);
        let m = if z >= 2.0 { " (máximo)" } else if z <= 0.7 { " (mínimo)" } else { "" };
        toast_de(v, format!("Zoom {:.0} %{m}", z * 100.0), 1.6);
    }
    v.pon_zoom(z as f32);
    crate::marco::cabe(v);
}
pub fn atajos(v: &mut Ventana) {
    informa(v, "Atajos de teclado", "Espacio\tReproducir / pausa\nCtrl+→ / Ctrl+←\tSiguiente / anterior\nCtrl+↑ / Ctrl+↓\tVolumen\nCtrl+S\tAleatorio\nCtrl+R\tRepetir (no / todo / una)\nCtrl+L\tFavorita la canción actual\nCtrl+K\tBuscar\nCtrl+F\tFiltrar la lista actual\nCtrl+Q\tCola\nCtrl+N\tNueva playlist\nCtrl+D\tTema claro / oscuro\nCtrl+E\tAnimaciones sí / no\nCtrl+,\tAjustes\nCtrl + / Ctrl −\tZoom (Ctrl+0: 100 %)\nAlt+← / Alt+→\tAtrás / adelante\nBotones laterales del ratón\tAtrás / adelante\nSupr\tQuitar de la playlist\nEnter\tReproducir la canción seleccionada");
}
pub fn ajustes(v: &mut Ventana) {
    crate::opciones::abre(v);
}
pub fn reescanea(v: &mut Ventana) {
    let a = app();
    if a.escaneando.replace(true) {
        return;
    }
    a.sin.lock().unwrap().claves.clear();
    a.casa(|c| c.reescanear());
    v.a.cambia();
}

// ---------- temporizador ----------

pub fn duerme(v: &mut Ventana, min: Option<u32>) {
    let a = app();
    v.ya_no(hora::SUENO);
    a.rep.poner_parar_al_acabar(min.is_none());
    match min {
        Some(n) => {
            a.sueno.set(Some(Sueno::A(v.ahora() + n as f64 * 60e3)));
            v.dentro_de(0.0, hora::SUENO);
            toast(v, format!("Se parará dentro de {n} min"));
        }
        None => {
            a.sueno.set(Some(Sueno::AlAcabar));
            a.extra.borrow_mut().insert("SleepText", t("Al acabar la canción"));
            toast(v, "Se parará al acabar la canción");
        }
    }
}
pub fn despierta(v: &mut Ventana) {
    v.ya_no(hora::SUENO);
    app().rep.poner_parar_al_acabar(false);
    app().sueno.set(None);
    app().extra.borrow_mut().remove("SleepText");
    toast(v, "Temporizador desactivado");
}
/// Ya se ha parado al acabar la canción: el temporizador se apaga.
pub fn sueno_cumplido() {
    if matches!(app().sueno.get(), Some(Sueno::AlAcabar)) {
        app().sueno.set(None);
        app().extra.borrow_mut().remove("SleepText");
    }
}
/// La salida bit a bit por ese dispositivo, o ninguna. Se recuerda.
pub fn bit_a_bit(v: &mut Ventana, cual: Option<String>) {
    let a = app();
    let si = cual.is_some();
    let cual = cual.or_else(|| a.ajustes.borrow().exclusive_device_id.clone());
    a.rep.poner_exclusivo(si, cual.clone());
    a.cambia_ajustes(|x| (x.exclusive_mode, x.exclusive_device_id) = (si, cual));
    if !si {
        toast(v, "Salida bit a bit desactivada");
    }
}
pub fn panel_de_sonido() {
    lanza("control.exe", Some("mmsys.cpl".into()));
}
pub fn tic_sueno(v: &mut Ventana) {
    let a = app();
    let Some(Sueno::A(fin)) = a.sueno.get() else { return };
    let quedan = (fin - v.ahora()) / 1e3;
    if quedan <= 0.0 {
        a.sueno.set(None);
        a.extra.borrow_mut().remove("SleepText");
        a.rep.pausar();
        return v.a.cambia();
    }
    let s = quedan as i64;
    let x = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
    a.extra.borrow_mut().insert("SleepText", t(x));
    v.a.cambia();
    v.dentro_de(1000.0, hora::SUENO);
}
pub fn biblioteca_leida(v: &mut Ventana, antes: usize) {
    let n = app().con_biblioteca(|b| b.len());
    toast_de(v, match n as i64 - antes as i64 {
        0 => "La biblioteca ya estaba al día".into(),
        d if d > 0 => format!("Biblioteca actualizada: {} canciones nuevas", miles(d)),
        d => format!("Biblioteca actualizada: {} canciones menos", miles(-d)),
    }, 4.0);
}
