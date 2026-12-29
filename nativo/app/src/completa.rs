//! La vista completa: lo que suena a la izquierda y la letra a la derecha, sobre la portada difuminada con luces de sus colores.
//! Ocupa la ventana o, además, toda la pantalla (F11).
use crate::app::{app, hora};
use crate::mando::{id, pon};
use crate::marco;
use crate::modelos::t;
use motor::anima::{Canal, Curva, Guion, Modo, Mov};
use motor::arbol::V;
use motor::ventana::Ventana;
use std::cell::{Cell, RefCell};

#[derive(Default)]
pub struct Completa {
    pub pantalla: Cell<bool>,
    abierta: Cell<bool>,
    /// Cuál de las dos capas del fondo enseña la portada de ahora.
    capa_a: Cell<bool>,
    fondo: RefCell<Option<V>>,
    luces: RefCell<Option<V>>,
    raton: Cell<Option<(f32, f32)>>,
    mandos: Cell<bool>,
}
pub const CERRADA: u32 = 901; // el 900 es de los diálogos
const SALE: Curva = Curva::Cubica(Modo::Sale);

pub fn abierta() -> bool {
    app().completa.abierta.get()
}
fn se_mueve(v: &Ventana) -> bool {
    v.a.animaciones && v.a_la_vista_ya()
}
fn funde(v: &mut Ventana, i: motor::arbol::Id, desde: Option<f64>, hasta: f64, ms: f64, aviso: u32) {
    let o = Canal::Prop(v.a.nombres.de("Opacity"));
    if ms <= 0.0 {
        return v.a.fija(i, o, Some(hasta));
    }
    let mut g = Guion::nuevo(i, o, desde, hasta, ms, Curva::Lineal);
    g.aviso = aviso;
    v.a.anima(g);
}

pub fn abre(v: &mut Ventana, pantalla: bool) {
    let (a, Some(f)) = (app(), id(v, "FullView")) else { return };
    if !a.completa.abierta.replace(true) {
        for p in ["VolumePopup", "ExtrasPopup"] {
            if let Some(i) = id(v, p) { pon(v, i, "IsOpen", false.into()) }
        }
        let o = Canal::Prop(v.a.nombres.de("Opacity"));
        v.a.fija(f, o, None);
        pon(v, f, "Visibility", t("Visible"));
        botones(v);
        coloca(v);
        arte(v);
        a.completa.mandos.set(false);
        mandos(v, true);
        v.dentro_de(3000.0, hora::QUIETO);
        if se_mueve(v) {
            funde(v, f, Some(0.0), 1.0, 240.0, 0);
            if let Some(c) = id(v, "FullContent") {
                for m in [Mov::EscalaX, Mov::EscalaY] {
                    v.a.anima(Guion::nuevo(c, Canal::Mov(m), Some(0.96), 1.0, 320.0, SALE));
                }
            }
        }
        v.a.cambia();
        v.dentro_de(0.0, hora::RELOJ);
        crate::letras::coloca(v, 30.0);
    }
    toda(v, pantalla);
}

pub fn cierra(v: &mut Ventana, anima: bool) {
    toda(v, false);
    let (a, Some(f)) = (app(), id(v, "FullView")) else { return };
    if !a.completa.abierta.replace(false) {
        return;
    }
    v.ya_no(hora::QUIETO);
    pon(v, f, "Cursor", t(""));
    // la letra del panel, que estaba detrás, en su sitio antes de que se vea
    crate::letras::coloca(v, 0.0);
    if anima && se_mueve(v) { funde(v, f, None, 0.0, 200.0, CERRADA) } else { esconde(v) }
}
/// Al acabar de irse (si no se ha vuelto a abrir mientras).
pub fn esconde(v: &mut Ventana) {
    if !abierta() && let Some(f) = id(v, "FullView") {
        pon(v, f, "Visibility", t("Collapsed"));
        botones(v);
    }
}

/// A toda la pantalla, sin marco, o de vuelta a la ventana.
pub fn toda(v: &mut Ventana, si: bool) {
    if app().completa.pantalla.replace(si) == si {
        return;
    }
    marco::pantalla(v, si);
    botones(v);
    if let Some(b) = id(v, "FullScreenButton") {
        pon(v, b, "Content", t(if si { "\u{E73F}" } else { "\u{E740}" }));
        pon(v, b, "ToolTip", t(if si { "Volver a la ventana (F11)" } else { "Toda la pantalla (F11)" }));
    }
    v.a.cambia();
}
/// Con la barra de Neoplex, los botones de la ventana van en blanco sobre esta vista y su «salir» se aparta a su izquierda.
pub fn botones(v: &mut Ventana) {
    let (Some(b), Some(c)) = (id(v, "CaptionButtons"), id(v, "FullChrome")) else { return };
    let barra = v.a.visible(b);
    let blanco = barra && abierta();
    pon(v, c, "Margin", t(if barra { "0,6,154,0" } else { "0,14,16,0" }));
    if let Some(s) = v.dentro(c, "Button") {
        pon(v, s, "Content", t(if barra { "\u{E73F}" } else { "\u{E711}" }));
    }
    let l = v.a.e(b).hijos.clone();
    for i in l {
        if blanco { pon(v, i, "Foreground", t("#FFFFFF")) } else { let n = v.a.nombres.de("Foreground"); v.a.quita_puesto(i, n) }
    }
    v.a.cambia();
}
pub fn cambia_pantalla(v: &mut Ventana) {
    if abierta() { toda(v, !app().completa.pantalla.get()) } else { abre(v, true) }
}

/// Con letra: portada y controles, hueco y letra. Sin ella, solo la portada, centrada. Todo sale del tamaño de la vista.
pub fn coloca(v: &mut Ventana) {
    let a = app();
    if !abierta() {
        return;
    }
    let quiere = a.ajustes.borrow().full_view_lyrics;
    let hay = a.letras.dame("HasLyrics").is_some_and(|x| x.si());
    let letra = quiere && hay;
    let ve = |si: bool| t(if si { "Visible" } else { "Collapsed" });
    let ids = ["FullView", "FullContent", "FullLyricsHost", "FullNoLyrics", "FullLyricsButton", "FullCoverHost", "FullLeft", "FullLyricsPad"].map(|n| id(v, n));
    let [Some(vista), Some(dentro), Some(host), Some(sin), Some(boton), Some(tapa), Some(iz), Some(hueco)] = ids else { return };
    pon(v, host, "Visibility", ve(letra));
    v.pon_pista(dentro, true, 1, "Width", if letra { 80.0 } else { 0.0 });
    pon(v, sin, "Visibility", ve(quiere && !hay));
    pon(v, boton, "Tag", quiere.into());
    pon(v, boton, "ToolTip", t(if quiere { "Quitar la letra" } else { "Poner la letra" }));
    // aún sin medir: ocupa toda la ventana
    let (w, h) = v.cajas.get(&vista).map(|c| (c.sitio.w as f64, c.sitio.h as f64)).filter(|c| c.0 > 0.0).unwrap_or((v.tam.0 as f64 / v.escala as f64, v.tam.1 as f64 / v.escala as f64));
    // el fondo llena la vista y se recorta a ella; al «respirar», ese recorte se mueve con él. Con la vista más del doble de ancha
    // que de alta (o al revés), el centro de la portada queda fuera, y el recorte se apartaría del borde: ahí crece desde dentro
    for n in ["FullBackdropA", "FullBackdropB"] {
        let Some(i) = id(v, n) else { continue };
        let k = v.cajas.get(&i).map(|c| c.sitio).filter(|s| s.w > 0.0 && s.h > 0.0).map_or(1.0, |s| s.w as f64 / s.h as f64);
        let (x, y) = origen(w, h, k);
        pon(v, i, "RenderTransformOrigin", t(format!("{x},{y}")));
    }
    let (w, h) = (w - 96.0 - if letra { 80.0 } else { 0.0 }, h - 120.0);
    if w > 0.0 && h > 0.0 {
        let debajo = 330.0 + if quiere && !hay { 56.0 } else { 0.0 };
        let lado = if letra { (w * 0.42).min(h - debajo).clamp(400.0, 560.0) } else { (h - debajo).clamp(400.0, 620.0) };
        for (i, p, x) in [(tapa, "Width", lado), (tapa, "Height", lado), (iz, "Width", lado), (host, "Width", (w - lado).clamp(280.0, 680.0))] {
            pon(v, i, p, V::Num(x));
        }
        pon(v, hueco, "Margin", t(format!("0,{},24,{}", (h * 0.36).max(40.0), (h * 0.6).max(120.0))));
    }
    v.a.cambia();
}
/// Desde dónde crece el fondo en una vista de ese tamaño. `k`: ancho entre alto de la portada.
fn origen(w: f64, h: f64, k: f64) -> (f64, f64) {
    let (ancho, alto) = (w.max(h * k), h.max(w / k));
    ((w / ancho - 0.01).min(0.5), (h / alto - 0.01).min(0.5))
}
pub fn letra(v: &mut Ventana) {
    let x = !app().ajustes.borrow().full_view_lyrics;
    app().cambia_ajustes(|s| s.full_view_lyrics = x);
    coloca(v);
    crate::letras::coloca(v, 30.0);
}

/// El fondo con la portada de la que suena, y las luces con sus colores.
pub fn arte(v: &mut Ventana) {
    let (a, c) = (app(), &app().completa);
    if !abierta() {
        return;
    }
    let tapa = a.tapa_actual(640);
    if c.fondo.borrow().as_ref() != Some(&tapa) {
        *c.fondo.borrow_mut() = Some(tapa.clone());
        let en_a = !c.capa_a.get();
        c.capa_a.set(en_a);
        let (sale, entra) = if en_a { ("FullBackdropB", "FullBackdropA") } else { ("FullBackdropA", "FullBackdropB") };
        let ms = if se_mueve(v) { 900.0 } else { 0.0 };
        if let (Some(e), Some(s)) = (id(v, entra), id(v, sale)) {
            let hay = !tapa.vacio();
            pon(v, e, "Source", if hay { t(format!("b{}", tapa.texto())) } else { V::Nada });
            funde(v, e, None, if hay { 0.8 } else { 0.0 }, ms, 0);
            funde(v, s, None, 0.0, ms, 0);
            // la portada de fondo «respira» muy despacio
            if v.a.animaciones {
                for i in [e, s] {
                    for m in [Mov::EscalaX, Mov::EscalaY] {
                        if v.a.animado(i, &Canal::Mov(m)).is_none() {
                            let mut g = Guion::nuevo(i, Canal::Mov(m), Some(1.12 / 1.15), 1.26 / 1.15, 29000.0, Curva::Seno(Modo::Ambos));
                            (g.siempre, g.vuelve, g.fps) = (true, true, 20);
                            v.a.anima(g);
                        }
                    }
                }
            }
        }
    }
    if c.luces.borrow().as_ref() == Some(&tapa) {
        return;
    }
    let k = match &tapa { V::Txt(k) => Some(k.to_string()), _ => None };
    let Some(col) = crate::colores_de(k.as_deref(), arte) else { return };
    let antes = c.luces.borrow_mut().replace(tapa);
    if let Some(i) = id(v, "FullLights") {
        let anima = se_mueve(v) && antes.is_some();
        v.aurora(i, true, &col, 150, anima);
    }
}
/// Sin animaciones o con ellas, las luces y el fondo se vuelven a hacer.
pub fn otra_vez(v: &mut Ventana) {
    let c = &app().completa;
    *c.luces.borrow_mut() = None;
    *c.fondo.borrow_mut() = None;
    // sin animaciones, el fondo deja de «respirar»
    if !v.a.animaciones {
        for n in ["FullBackdropA", "FullBackdropB"] {
            if let Some(i) = id(v, n) {
                v.quieto(i);
            }
        }
    }
    arte(v);
}

/// Los botones de arriba y el volumen se van si el ratón se queda quieto.
fn mandos(v: &mut Ventana, si: bool) {
    let c = &app().completa;
    if c.mandos.replace(si) == si {
        return;
    }
    let ms = if !se_mueve(v) { 0.0 } else if si { 160.0 } else { 600.0 };
    for n in ["FullChrome", "FullVolume"] {
        if let Some(i) = id(v, n) {
            funde(v, i, None, si as u8 as f64, ms, 0);
            pon(v, i, "IsHitTestVisible", si.into());
        }
    }
    if let Some(f) = id(v, "FullView") {
        pon(v, f, "Cursor", t(if si { "" } else { "None" }));
    }
    if !si {
        v.esconde_raton();
    }
}
pub fn raton(v: &mut Ventana) {
    let (c, p) = (&app().completa, (v.dedo.x, v.dedo.y));
    // la letra deslizándose debajo también lanza este aviso: solo cuenta si el ratón se mueve de verdad
    if c.raton.get().is_some_and(|q| (p.0 - q.0).abs() < 3.0 && (p.1 - q.1).abs() < 3.0) {
        return;
    }
    c.raton.set(Some(p));
    mandos(v, true);
    v.dentro_de(3000.0, hora::QUIETO);
}
pub fn quieto(v: &mut Ventana) {
    if !abierta() {
        return;
    }
    let encima = v.dedo.abajo || ["FullChrome", "FullVolume"].iter().any(|n| id(v, n).is_some_and(|i| v.encima(i)));
    if encima { v.dentro_de(3000.0, hora::QUIETO) } else { mandos(v, false) }
}

#[cfg(test)]
mod pruebas {
    #[test]
    fn el_fondo_llega_a_los_bordes() {
        for (w, h) in [(1920.0, 1080.0), (3440.0, 1440.0), (5120.0, 1440.0), (900.0, 2000.0), (2376.0, 1135.0)] {
            for k in [1.0, 1.78, 0.6] {
                let (x, y) = super::origen(w, h, k);
                let (cx, cy) = (x * f64::max(w, h * k), y * f64::max(h, w / k));
                for s in [1.12, 1.26] { assert!(cx + (w - cx) * s >= w && cy + (h - cy) * s >= h, "{w}x{h} {k}"); }
            }
        }
        // en las de siempre, desde el centro, como antes
        assert_eq!(super::origen(1920.0, 1080.0, 1.0), (0.5, 0.5));
    }
}
