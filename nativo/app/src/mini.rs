//! El mini reproductor: una ventana pequeña aparte, encima de todo, mientras la grande está escondida.
use crate::app::{app, hora};
use crate::completa;
use crate::mando::pon;
use motor::arbol::{Id, V};
use motor::ventana::Ventana;
use std::cell::Cell;
use std::rc::Rc;
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

const DISEÑO: &str = include_str!(concat!(env!("OUT_DIR"), "/mini.xaml"));
// el contenido a escala 1 y el margen de la sombra, que no escala
const ANCHO: f64 = 360.0;
const ALTO: f64 = 112.0;
const SOMBRA: f64 = 10.0;

#[derive(Clone, Copy)]
struct Mini {
    id: Id,
    escala: f64,
    /// Al empezar a tirar de una esquina: el ratón y la escala.
    tira: (POINT, f64),
}
thread_local! { static MINI: Cell<Option<Mini>> = const { Cell::new(None) }; }

pub fn abierto() -> bool {
    MINI.get().is_some()
}
fn libre() -> bool {
    let s = app().ajustes.borrow();
    s.neoplex && s.neo_mini_resize
}
fn toca() -> f64 {
    if libre() { app().ajustes.borrow().mini_scale.clamp(0.75, 2.0) } else { 1.0 }
}
/// Píxeles por punto, sin el zoom de la ventana grande.
fn ppp(v: &Ventana) -> f64 {
    let e = MINI.get().and_then(|m| v.ventanita(m.id)).map_or_else(|| v.escala_en((0, 0)), |g| g.escala);
    e as f64 / app().ajustes.borrow().zoom
}
fn mide(v: &Ventana, escala: f64) -> (i32, i32) {
    let p = |x: f64| ((x * escala + 2.0 * SOMBRA) * ppp(v)).ceil() as i32;
    (p(ANCHO), p(ALTO))
}

pub fn abre(v: &mut Ventana) {
    if let Some(m) = MINI.get() {
        return activa(v, m.id);
    }
    completa::cierra(v, false);
    let n = Rc::new(motor::xaml::leer(DISEÑO, &mut v.a.nombres).expect("el diseño no se puede leer"));
    let escala = toca();
    let (w, h) = mide(v, escala);
    let mut z = RECT::default();
    let _ = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut z as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    let hueco = (12.0 * ppp(v)).round() as i32;
    // en las pruebas, donde la ventana grande: fuera de las pantallas
    let en = if std::env::var_os("ECHOPLEX_VENTANA").is_some() { let mut r = RECT::default(); let _ = unsafe { GetWindowRect(v.hwnd, &mut r) }; (r.left, r.top) } else { (z.right - w - hueco, z.bottom - h - hueco) };
    let id = v.abre_ventanita(&n, app().yo.get().unwrap().clone(), "Echoplex — mini reproductor", en);
    MINI.set(Some(Mini { id, escala, tira: (POINT::default(), escala) }));
    escala_a(v, escala);
    v.dentro_de(0.0, hora::RELOJ);
    let _ = v.pinta();
    let _ = unsafe { ShowWindowAsync(v.hwnd, SW_HIDE) };
    activa(v, id);
}
fn activa(v: &Ventana, id: Id) {
    if let (Some(g), None) = (v.ventanita(id), std::env::var_os("ECHOPLEX_VENTANA")) {
        let _ = unsafe { SetForegroundWindow(g.hwnd) };
    }
}
/// Vuelve la ventana grande.
pub fn cierra(v: &mut Ventana) {
    if let Some(m) = MINI.take() {
        v.cierra_ventanita(m.id);
        crate::marco::ensena(v);
    }
}
/// La trae delante. Dice si estaba abierto.
pub fn trae(v: &Ventana) -> bool {
    MINI.get().inspect(|m| activa(v, m.id)).is_some()
}

fn escala_a(v: &mut Ventana, escala: f64) {
    let Some(m) = MINI.get() else { return };
    let z = app().ajustes.borrow().zoom;
    if let Some(r) = v.a.con_nombre(m.id, "Root") {
        let x = format!(r#"<ScaleTransform xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" ScaleX="{0}" ScaleY="{0}"/>"#, escala / z);
        if let Ok(n) = motor::xaml::leer(&x, &mut v.a.nombres) {
            pon(v, r, "LayoutTransform", V::Nodo(Rc::new(n)));
        }
        pon(v, r, "Margin", crate::modelos::t(format!("{}", SOMBRA / z)));
    }
    v.a.cambia();
    MINI.set(Some(Mini { escala, ..m }));
}
/// Cambia de tamaño sin mover el lado contrario.
fn cambia(v: &mut Ventana, escala: f64, derecha: bool, abajo: bool) {
    let Some(m) = MINI.get() else { return };
    let escala = (escala.clamp(0.75, 2.0) * 100.0).round() / 100.0;
    if escala == m.escala {
        return;
    }
    let Some((en, tam)) = v.ventanita(m.id).map(|g| (g.en, g.tam)) else { return };
    let (w, h) = mide(v, escala);
    v.mueve_ventanita(m.id, (if derecha { en.0 + tam.0 - w } else { en.0 }, if abajo { en.1 + tam.1 - h } else { en.1 }));
    escala_a(v, escala);
}
fn guarda() {
    if let (Some(m), true) = (MINI.get(), libre()) {
        app().cambia_ajustes(|s| s.mini_scale = m.escala);
    }
}
/// Al cambiar Neoplex: el tamaño que toque.
pub fn al_dia(v: &mut Ventana) {
    cambia(v, toca(), true, true);
}

pub fn evento(v: &mut Ventana, i: Id, maneja: &str) {
    let Some(m) = MINI.get() else { return };
    let raton = || { let mut p = POINT::default(); let _ = unsafe { GetCursorPos(&mut p) }; p };
    match maneja {
        "Mini_Closed" => cierra(v),
        "Mini_Wheel" => if libre() && v.dedo.ctrl {
            cambia(v, m.escala + if v.dedo.rueda > 0.0 { 0.1 } else { -0.1 }, true, true);
            guarda();
            v.atendido = true;
        },
        "MiniGrip_DragStarted" => MINI.set(Some(Mini { tira: (raton(), m.escala), ..m })),
        "MiniGrip_DragDelta" => {
            let (k, p, (de, e)) = (v.a.nombres.de("Tag"), raton(), m.tira);
            let lado = v.a.valor(i, k).texto();
            let (der, aba) = (lado.contains('r'), lado.contains('b'));
            let d = |a: i32, b: i32, s: bool| (a - b) as f64 / ppp(v) * if s { 1.0 } else { -1.0 };
            let crece = (d(p.x, de.x, der) / (ANCHO * e)).max(d(p.y, de.y, aba) / (ALTO * e));
            cambia(v, e * (1.0 + crece), !der, !aba);
        }
        "MiniGrip_DragCompleted" => guarda(),
        "MiniGrip_DoubleClick" => { cambia(v, 1.0, true, true); guarda(); v.atendido = true }
        _ => {}
    }
}

/// La barra de por dónde va. Devuelve cada cuánto hace falta mirarla: lo que tarda en moverse medio píxel.
pub fn posicion(v: &mut Ventana, p: f64, dura: f64) -> f64 {
    let Some((m, s)) = MINI.get().and_then(|m| Some((m, v.a.con_nombre(m.id, "Seek")?))) else { return 0.0 };
    pon(v, s, "Maximum", V::Num(dura.max(0.001)));
    v.pon_valor(s, p);
    let ancho = v.cajas.get(&s).map_or(200.0, |c| c.sitio.w as f64) * m.escala * ppp(v);
    (dura * 500.0 / ancho.max(1.0)).clamp(250.0, 5000.0)
}
