//! Los menús: qué llevan y qué hace cada cosa.
use crate::app::{app, es_nube};
use crate::mando::{self, abre, enlaza_archivo, toast};
use crate::modelos::*;
use crate::paginas::{Cuerpo, Pag};
use datos::cancion::marca;
use motor::arbol::{Id, V};
use motor::globos::Donde;
use motor::ventana::Ventana;
use std::rc::Rc;

#[derive(Default)]
pub struct Menu(Vec<V>);
impl Menu {
    /// Empieza uno: las acciones del de antes ya no valen.
    pub fn nuevo() -> Self {
        app().acciones.borrow_mut().clear();
        Self(vec![])
    }
    pub fn pon(&mut self, texto: impl AsRef<str>, glifo: &str, hace: impl Fn(&mut Ventana) + 'static) {
        self.con(texto, glifo, "", true, hace);
    }
    pub fn con(&mut self, texto: impl AsRef<str>, glifo: &str, tecla: &str, activo: bool, hace: impl Fn(&mut Ventana) + 'static) {
        let mut a = app().acciones.borrow_mut();
        a.push(Box::new(hace));
        self.0.push(dato("Menu", vec![("Header", t(texto)), ("Tag", t(glifo)), ("InputGestureText", t(tecla)), ("IsEnabled", activo.into()), ("Accion", num(a.len() as u32 - 1))]));
    }
    pub fn titulo(&mut self, texto: impl AsRef<str>, glifo: &str) {
        self.con(texto, glifo, "", false, |_| {});
    }
    pub fn raya(&mut self) {
        self.0.push(raya());
    }
    pub fn dentro(&mut self, texto: &str, glifo: &str, m: Menu) {
        self.0.push(dato("Menu", vec![("Header", t(texto)), ("Tag", t(glifo)), ("IsEnabled", true.into()), ("Items", lista(m.0))]));
    }
    /// Sin la ventana delante (el de la bandeja).
    pub fn abre_solo(self, v: &mut Ventana) {
        v.abre_menu_solo(lista(self.0));
    }
    pub fn abre(self, v: &mut Ventana, donde: Donde) {
        v.abre_menu(lista(self.0), donde);
    }

    /// «Añadir a playlist», con todas menos la de la página.
    fn a_playlist(&mut self, v: Vec<u32>, menos: Option<String>) {
        let v = Rc::new(v);
        let mut m = Menu(vec![]);
        let w = v.clone();
        m.pon("Nueva playlist…", "\u{E710}", move |x| mando::nueva_playlist(x, Some(w.to_vec())));
        let otras: Vec<(String, String)> = app().con_usuario(|u| u.playlists().iter().filter(|p| Some(&p.id) != menos.as_ref()).map(|p| (p.id.clone(), p.nombre.clone())).collect());
        if !otras.is_empty() {
            m.raya();
        }
        for (id, nombre) in otras {
            let w = v.clone();
            m.pon(&nombre, "\u{E90B}", move |x| mando::a_playlist(x, &id, &w));
        }
        self.dentro("Añadir a playlist", "\u{E90B}", m);
    }
    /// OneDrive: tenerlas aquí o solo en la nube.
    fn sin_conexion(&mut self, v: &[u32], carpeta: Option<String>) {
        let (v, nube, bytes) = app().con_biblioteca(|b| {
            let v: Vec<u32> = v.iter().copied().filter(|n| !b.cancion(*n).es(marca::EN_LINEA)).collect();
            let nube = v.iter().filter(|n| es_nube(b, **n)).count();
            let bytes: u64 = v.iter().filter(|n| es_nube(b, **n)).map(|n| b.cancion(*n).tam).sum();
            (Rc::new(v), nube, bytes)
        });
        if v.is_empty() {
            return;
        }
        let gb = format!("{:.1} GB", bytes as f64 / 1073741824.0).replace('.', ",");
        let aqui = v.len() - nube;
        let (w, c, g) = (v.clone(), carpeta.clone(), gb.clone());
        self.pon(if nube > 0 { format!("Mantener en este dispositivo ({nube} · {gb})") } else { "Mantener en este dispositivo".into() }, "\u{E896}", move |x| {
            let (w, c) = (w.clone(), c.clone());
            if bytes > 2 << 30 {
                mando::pregunta(x, "Descargar de OneDrive", &format!("Se descargarán {g} y se mantendrán siempre en este dispositivo. ¿Continuar?"), None, "Descargar", false, move |x, _| mando::mantiene(x, &w, c.clone(), true));
            } else {
                mando::mantiene(x, &w, c, true);
            }
        });
        self.con(if aqui > 0 { format!("Liberar espacio ({aqui} en el dispositivo)") } else { "Liberar espacio".into() }, "\u{E753}", "", aqui > 0, move |x| {
            let (w, c) = (v.clone(), carpeta.clone());
            mando::pregunta(x, "Liberar espacio", "Las canciones seguirán en OneDrive y en Echoplex, pero se borrará la copia local. Se volverán a descargar al reproducirlas.", None, "Liberar espacio", false, move |x, _| mando::mantiene(x, &w, c.clone(), false));
        });
    }
}

fn playlist_de(p: Option<&Pag>) -> Option<String> {
    match &p?.destino {
        crate::paginas::Destino::Contexto(c) => c.strip_prefix("playlist:").map(Into::into),
        _ => None,
    }
}
fn en_linea(ruta: &str) -> bool {
    app().nucleo.linea.0.is_online(ruta)
}
fn explorador(ruta: &str, si_no: &'static str) -> &'static str {
    if en_linea(ruta) { "Abrir en el navegador" } else { si_no }
}

/// El de una o varias canciones. `indice`: su sitio en la página.
pub fn canciones(v: &mut Ventana, ns: Vec<u32>, indice: Option<usize>, en_tabla: bool) {
    let a = app();
    let Some(&n) = ns.first() else { return };
    let una = ns.len() == 1;
    let pag = a.pag();
    let suya = playlist_de(pag.as_deref());
    let ns = Rc::new(ns);
    let mut m = Menu::nuevo();
    if una {
        m.con("Reproducir", "\u{F5B0}", "Enter", true, move |_| {
            let a = app();
            match (a.pag(), indice) {
                (Some(p), Some(i)) if en_tabla => a.suena_fila(&p, i, n),
                (Some(p), Some(i)) => mando::suena_buscada(&p, i, n),
                _ => a.suena_cancion(n),
            }
        });
    }
    let w = ns.clone();
    m.pon("Reproducir a continuación", "\u{E8A0}", move |x| mando::encola(x, &w, true));
    let w = ns.clone();
    m.pon(if una { "Añadir a la cola".into() } else { format!("Añadir {} canciones a la cola", ns.len()) }, "\u{E8FD}", move |x| mando::encola(x, &w, false));
    m.a_playlist(ns.to_vec(), suya.clone());
    m.raya();
    let todas = a.con_biblioteca(|b| ns.iter().all(|n| b.cancion(*n).es(marca::FAVORITA)));
    let w = ns.clone();
    m.pon(if todas { "Quitar de Favoritas" } else { "Añadir a Favoritas" }, if todas { "\u{EB52}" } else { "\u{EB51}" }, move |x| mando::favoritas(x, &w, !todas));
    if una {
        m.pon("Iniciar radio", "\u{E895}", move |x| mando::radio(x, n));
        m.pon("Ir al artista", "\u{E77B}", move |x| { let c = app().con_biblioteca(|b| format!("artist:{}", datos::cancion::principal(b.artista(n)))); abre(x, &c) });
        m.pon("Ir al álbum", "\u{E93C}", move |x| mando::al_album(x, n));
        m.pon("Ir a la carpeta", "\u{E8B7}", move |x| { let c = app().con_biblioteca(|b| format!("folder:{}", b.ruta_carpeta(b.cancion(n).carpeta))); abre(x, &c) });
    }
    m.raya();
    m.sin_conexion(&ns, None);
    if una {
        let ruta = a.con_biblioteca(|b| b.ruta(n));
        let r = ruta.clone();
        m.pon(explorador(&ruta, "Mostrar en el Explorador"), "\u{EC50}", move |x| enlaza_archivo(x, &r, true));
        m.pon("Copiar ruta", "\u{E8C8}", move |x| {
            let r = if en_linea(&ruta) { app().nucleo.linea.0.web_url(&ruta).unwrap_or_else(|| ruta.clone()) } else { ruta.clone() };
            if mando::copia(x, &r) { toast(x, "Ruta copiada") }
        });
        m.pon("Letra…", "\u{E8BD}", move |x| crate::origen::abre(x, n));
        m.pon("Detalles", "\u{E946}", move |x| {
            if app().actual.get() != Some(n) { app().suena_cancion(n); }
            mando::pestana(x, "info", true);
        });
    }
    if let (Some(id), true) = (suya, en_tabla) {
        m.raya();
        let (w, i) = (ns.clone(), id.clone());
        m.con("Quitar de esta playlist", "\u{E74D}", "Supr", true, move |x| mando::quita_de_playlist(x, &i, &w));
        let quieta = pag.as_deref().is_some_and(|p| matches!(&p.cuerpo, Cuerpo::Canciones(c) if c.orden.get().is_none()) && p.filtro.borrow().is_empty());
        if una && quieta {
            let i = id.clone();
            m.pon("Subir", "\u{E70E}", move |x| mando::mueve_en_playlist(x, &i, n, -1));
            m.pon("Bajar", "\u{E70D}", move |x| mando::mueve_en_playlist(x, &id, n, 1));
        }
    }
    m.abre(v, Donde::Raton);
}

pub fn carpeta(v: &mut Ventana, ruta: String, raiz: bool) {
    let a = app();
    let ctx = format!("folder:{ruta}");
    let suyas = a.con_biblioteca(|b| b.buscar_carpeta(&ruta).map_or(vec![], |c| b.canciones_bajo(c)));
    let w = Rc::new(suyas.clone());
    let mut m = Menu::nuevo();
    let c = ctx.clone();
    m.pon("Reproducir", "\u{F5B0}", move |_| app().suena_contexto(&c, false));
    m.pon("Reproducir en aleatorio", "\u{E8B1}", move |_| app().suena_contexto(&ctx, true));
    m.pon("Añadir a la cola", "\u{E8FD}", move |x| mando::encola(x, &w, false));
    m.a_playlist(suyas.clone(), None);
    m.raya();
    m.sin_conexion(&suyas, Some(ruta.clone()));
    m.raya();
    let puesta = a.ajustes.borrow().custom_covers.as_ref().is_some_and(|c| datos::ajustes::de_ruta(&Some(c.clone()), &ruta).is_some());
    let r = ruta.clone();
    m.pon(if puesta { "Cambiar carátula…" } else { "Poner carátula…" }, "\u{EB9F}", move |x| mando::elige_caratula(x, r.clone()));
    if puesta {
        let r = ruta.clone();
        m.pon("Quitar carátula personalizada", "\u{E711}", move |x| mando::quita_caratula(x, &r));
    }
    m.raya();
    let nombres = a.ajustes.borrow().usa_nombres(&ruta);
    let r = ruta.clone();
    m.pon(if nombres { "Nombres de fichero: activado" } else { "Nombres de fichero: desactivado" }, if nombres { "\u{E73E}" } else { "\u{E8AC}" }, move |x| mando::nombres(x, &r, Some(!nombres)));
    if a.ajustes.borrow().excepciones().keys().any(|k| datos::texto::iguales(k, &ruta)) {
        let r = ruta.clone();
        m.pon("Títulos: seguir el ajuste general", "\u{E72C}", move |x| mando::nombres(x, &r, None));
    }
    if raiz {
        let r = ruta.clone();
        m.pon("Quitar de la biblioteca", "\u{E738}", move |x| mando::quita_raiz(x, &r));
    }
    m.pon(explorador(&ruta, "Abrir en el Explorador"), "\u{EC50}", move |x| enlaza_archivo(x, &ruta, false));
    m.abre(v, Donde::Raton);
}

pub fn playlist(v: &mut Ventana, id: String) {
    let a = app();
    let b = a.nucleo.biblioteca();
    let Some((suyas, lista)) = a.con_usuario(|u| u.playlist(&id).map(|p| (b.resolver(u.canciones_de(p)), p.reglas.is_some()))) else { return };
    let (ctx, w) = (format!("playlist:{id}"), Rc::new(suyas.clone()));
    let mut m = Menu::nuevo();
    let c = ctx.clone();
    m.pon("Reproducir", "\u{F5B0}", move |_| app().suena_contexto(&c, false));
    m.pon("Reproducir en aleatorio", "\u{E8B1}", move |_| app().suena_contexto(&ctx, true));
    m.pon("Añadir a la cola", "\u{E8FD}", move |x| mando::encola(x, &w, false));
    m.raya();
    m.sin_conexion(&suyas, None);
    m.raya();
    if lista {
        let i = id.clone();
        m.pon("Editar reglas…", "\u{E945}", move |x| crate::inteligente::abre(x, Some(i.clone())));
    }
    let i = id.clone();
    m.pon("Exportar a M3U…", "\u{EDE1}", move |x| mando::exporta(x, &i));
    let i = id.clone();
    m.pon("Renombrar", "\u{E8AC}", move |x| mando::renombra(x, &i));
    m.pon("Eliminar", "\u{E74D}", move |x| mando::elimina(x, &id));
    m.abre(v, Donde::Raton);
}

pub fn tarjeta(v: &mut Ventana, d: V) {
    let V::Modelo(f) = d else { return };
    let (n, ctx) = (f.dame("N").num().map(|n| n as u32), f.dame("Contexto").texto());
    let mut m = Menu::nuevo();
    let c = ctx.clone();
    m.pon("Reproducir", "\u{F5B0}", move |_| match n { Some(n) => app().suena_cancion(n), None => app().suena_contexto(&c, false) });
    let c = ctx.clone();
    if n.is_none() {
        m.pon("Reproducir en aleatorio", "\u{E8B1}", move |_| app().suena_contexto(&c, true));
    }
    m.pon("Abrir", "\u{E8A7}", move |x| match n { Some(n) => mando::al_album(x, n), None => abre(x, &ctx) });
    m.abre(v, Donde::Raton);
}

/// Los tres puntos de la cabecera de una lista.
pub fn mas(v: &mut Ventana, boton: Id, p: &Rc<Pag>) {
    let Cuerpo::Canciones(c) = &p.cuerpo else { return };
    let ns = c.visibles.borrow().clone();
    let w = ns.clone();
    let mut m = Menu::nuevo();
    m.pon("Añadir todo a la cola", "\u{E8FD}", move |x| mando::encola(x, &w, false));
    let suya = playlist_de(Some(p));
    m.a_playlist(ns, suya.clone());
    if let Some(id) = suya {
        m.raya();
        let i = id.clone();
        m.pon("Renombrar playlist", "\u{E8AC}", move |x| mando::renombra(x, &i));
        m.pon("Eliminar playlist", "\u{E74D}", move |x| mando::elimina(x, &id));
    }
    if let Some(r) = c.p.carpeta.filter(|c| *c != datos::biblioteca::TODA).map(|c| app().con_biblioteca(|b| b.ruta_carpeta(c))) {
        m.raya();
        m.pon(explorador(&r, "Abrir en el Explorador"), "\u{EC50}", move |x| enlaza_archivo(x, &r, false));
    }
    m.abre(v, Donde::Debajo(boton));
}
pub fn descarga(v: &mut Ventana, boton: Id, p: &Rc<Pag>) {
    let Cuerpo::Canciones(c) = &p.cuerpo else { return };
    let mut m = Menu::nuevo();
    m.sin_conexion(&c.p.canciones, c.p.carpeta.filter(|c| *c != datos::biblioteca::TODA).map(|c| app().con_biblioteca(|b| b.ruta_carpeta(c))));
    m.abre(v, Donde::Debajo(boton));
}

pub fn logo(v: &mut Ventana, boton: Id) {
    let mut m = Menu::nuevo();
    let o = app().oscuro();
    m.con(if o { "Tema claro" } else { "Tema oscuro" }, if o { "\u{E706}" } else { "\u{E708}" }, "Ctrl+D", true, mando::cambia_tema);
    m.con("Atajos de teclado", "\u{E765}", "F1", true, mando::atajos);
    m.con("Ajustes", "\u{E713}", "Ctrl+,", true, mando::ajustes);
    m.abre(v, Donde::Debajo(boton));
}
pub fn nueva(v: &mut Ventana, boton: Id) {
    let mut m = Menu::nuevo();
    m.pon("Nueva playlist", "\u{E710}", |x| mando::nueva_playlist(x, None));
    m.pon("Nueva playlist inteligente…", "\u{E945}", |x| crate::inteligente::abre(x, None));
    m.pon("Importar playlist (M3U)…", "\u{E8B5}", mando::importa);
    m.abre(v, Donde::Encima(boton));
}
/// Clic derecho en la carátula del reproductor (abajo a la izquierda).
pub fn portada_que_suena(v: &mut Ventana, portada: Id) {
    let Some(n) = app().actual.get() else { return };
    let mut m = Menu::nuevo();
    m.pon("Ir al álbum", "\u{E93C}", move |x| mando::al_album(x, n));
    m.abre(v, Donde::Encima(portada));
}
pub fn bit_a_bit(v: &mut Ventana, boton: Id) {
    let (si, cual, salida) = { let e = app().est.borrow(); (e.exclusivo, e.dispositivo_exclusivo.clone(), e.salida.clone()) };
    let marca = |x: bool| if x { "\u{E73E}" } else { "" };
    let mut m = Menu::nuevo();
    m.titulo("Salida bit a bit (WASAPI exclusivo)", "\u{E9D9}");
    m.raya();
    m.pon("Desactivada (salida normal de Windows)", marca(!si), |x| mando::bit_a_bit(x, None));
    for d in audio::dispositivo::dispositivos() {
        let texto = if d.predeterminado { format!("{}  (predeterminado)", d.nombre) } else { d.nombre };
        m.pon(texto, marca(si && cual.as_ref() == Some(&d.id)), move |x| mando::bit_a_bit(x, Some(d.id.clone())));
    }
    m.raya();
    m.titulo(&*salida, "\u{E946}");
    m.pon("Abrir el panel de Sonido de Windows…", "\u{E713}", |_| mando::panel_de_sonido());
    m.abre(v, Donde::Encima(boton));
}
pub fn sueno(v: &mut Ventana, boton: Id) {
    let mut m = Menu::nuevo();
    m.titulo("Temporizador de apagado", "\u{E708}");
    m.raya();
    for min in [5u32, 15, 30, 45, 60, 90] {
        m.pon(format!("{min} minutos"), "\u{E823}", move |x| mando::duerme(x, Some(min)));
    }
    m.pon("Al acabar la canción", "\u{E8ED}", |x| mando::duerme(x, None));
    if app().sueno.get().is_some() {
        m.raya();
        m.pon("Desactivar", "\u{E711}", mando::despierta);
    }
    m.abre(v, Donde::Encima(boton));
}
