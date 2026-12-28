//! El volumen exacto (clic derecho en el botón o la barra del volumen): la barra recorre solo el tramo elegido, para afinar en volúmenes bajos.
use crate::app::app;
use crate::mando::{id, pon};
use crate::modelos::{num, t};
use motor::arbol::{Id, Modelo, V};
use motor::ventana::Ventana;
use std::cell::{Cell, RefCell};
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const TRAMOS: [f64; 5] = [0.05, 0.10, 0.25, 0.50, 1.0];
/// Lo que recorre el tirador: el ancho del panel menos él.
const LARGO: f64 = 300.0;
const TIRADOR: f64 = 20.0;

thread_local! {
    static TRAMO: Cell<usize> = const { Cell::new(4) };
    static ESCRITO: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn volumen() -> f64 {
    // se guarda en f32: sin redondear, 0,35 % sería 0,3499…
    (app().est.borrow().volumen as f64 * 1e5).round() / 1e5
}
fn cambia(v: &mut Ventana, x: f64) {
    app().volumen((x.clamp(0.0, 1.0) * 1e5).round() / 1e5);
    v.a.cambia();
}
/// El tramo elegido o, si el volumen ya no cabe en él, el primero en el que sí.
fn tramo() -> usize {
    let (i, x) = (TRAMO.get(), volumen());
    if x > TRAMOS[i] + 1e-9 {
        TRAMO.set(TRAMOS.iter().position(|r| x <= *r).unwrap_or(4));
    }
    TRAMO.get()
}
fn rango() -> f64 {
    TRAMOS[tramo()]
}
/// Con los decimales justos: 0,35 · 4,2 · 37.
fn tanto(x: f64) -> String {
    let p = x * 100.0;
    let s = if p < 10.0 { format!("{p:.2}") } else if p < 100.0 { format!("{p:.1}") } else { format!("{p:.0}") };
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    s.replace('.', ",")
}

pub struct Volumen;
impl Modelo for Volumen {
    fn dame(&self, p: &str) -> V {
        let (x, r) = (volumen(), rango());
        if let Some(i) = p.strip_prefix("Es") {
            return (tramo().to_string() == i).into();
        }
        for (pre, tip) in [("Cabe", false), ("Tip", true)] {
            if let Some(q) = p.strip_prefix(pre).and_then(|i| TRAMOS.get(i.parse::<usize>().ok()?)) {
                let cabe = x <= q + 1e-9;
                return if !tip { cabe.into() } else if cabe { t(format!("La barra va de 0 a {} %", tanto(*q))) } else { t(format!("El volumen ({} %) está por encima de este tramo", tanto(x))) };
            }
        }
        let sitio = (x / r).clamp(0.0, 1.0) * LARGO;
        match p {
            "Player" => app().jugador.get().unwrap().clone(),
            "Mudo" => app().est.borrow().mudo.into(),
            "Tanto" => t(tanto(x)),
            "Db" => t(if x <= 0.0 { "−∞ dB".into() } else { format!("{:.1} dB", 20.0 * x.log10()).replace('-', "−").replace('.', ",") }),
            "Lleno" => num(sitio + TIRADOR / 2.0),
            "Sitio" => t(format!("{sitio:.2},0,0,0")),
            "Medio" => t(format!("{} %", tanto(r / 2.0))),
            "Fin" => t(format!("{} %", tanto(r))),
            "Exacto" => t(ESCRITO.with_borrow(|e| e.clone()).unwrap_or_else(|| tanto(x))),
            "Pista" => t(format!("Rueda o ← →: ±{} {} · con Mayús: ±{}", tanto(r / 100.0), if r == 1.0 { "punto" } else { "puntos" }, tanto(r / 500.0))),
            _ => V::Nada,
        }
    }
    fn pon(&self, p: &str, v: V) {
        if p == "Exacto" {
            ESCRITO.set(Some(v.texto().to_string()));
        }
    }
}

pub fn abierto(v: &Ventana) -> bool {
    id(v, "VolumePopup").is_some_and(|p| v.a.nombres.busca("IsOpen").is_some_and(|n| v.a.valor(p, n).si()))
}
pub fn abre(v: &mut Ventana) {
    let x = volumen();
    // el más pequeño en el que queda cómodo: hasta el 80 % de la barra
    TRAMO.set(TRAMOS.iter().position(|r| x <= r * 0.8).unwrap_or(4));
    ESCRITO.set(None);
    if let Some(p) = id(v, "VolumePopup") {
        pon(v, p, "IsOpen", true.into());
    }
    v.a.cambia();
}
fn cierra(v: &mut Ventana) {
    aplica(v);
    if let Some(p) = id(v, "VolumePopup") {
        pon(v, p, "IsOpen", false.into());
    }
    v.a.cambia();
}
/// Lo escrito en la caja, al pulsar Intro o en cualquier otra parte.
fn aplica(v: &mut Ventana) {
    if let Some(e) = ESCRITO.take() {
        if let Ok(x) = e.replace('%', " ").replace(',', ".").trim().parse::<f64>() && x.is_finite() {
            cambia(v, x / 100.0);
        }
        v.a.cambia();
    }
}
fn en_caja(v: &Ventana) -> bool {
    v.con_foco().is_some() && v.con_foco() == id(v, "VolExacto")
}
fn a_pasos(v: &mut Ventana, cuanto: f64, paso: f64) {
    cambia(v, ((volumen() + cuanto) / paso).round() * paso);
}

/// Dice si era suyo.
pub fn evento(v: &mut Ventana, i: Id, maneja: &str) -> bool {
    let k = v.a.nombres.de("Tag");
    match maneja {
        "Volume_RightClick" => abre(v),
        "Vol_Closed" => aplica(v),
        "Vol_Range" => {
            aplica(v);
            let n = v.a.valor(i, k).texto().parse().unwrap_or(4);
            if volumen() <= TRAMOS[n] + 1e-9 {
                TRAMO.set(n);
            }
            v.a.cambia();
        }
        "Vol_Step" => {
            aplica(v);
            let p: f64 = v.a.valor(i, k).texto().parse().unwrap_or(0.0);
            cambia(v, ((volumen() * 100.0 + p) * 100.0).round() / 1e4);
        }
        "Vol_Drag" => {
            aplica(v);
            let Some(x) = v.cajas.get(&i).map(|c| (v.dedo.x - c.sitio.x) as f64) else { return true };
            // redondeado a pasos limpios de la barra (0,01 puntos en 0–5 %)
            let (r, f) = (rango(), ((x - TIRADOR / 2.0) / LARGO).clamp(0.0, 1.0));
            cambia(v, (f * 500.0).round() * r / 500.0);
        }
        "Vol_Wheel" => {
            aplica(v);
            let p = rango() / if v.dedo.mayus { 500.0 } else { 100.0 };
            a_pasos(v, p * v.dedo.rueda.signum() as f64, p);
            v.atendido = true;
        }
        _ => return false,
    }
    true
}
/// Con él abierto, las teclas son suyas.
pub fn tecla(v: &mut Ventana, k: VIRTUAL_KEY) -> bool {
    if !abierto(v) {
        return false;
    }
    if k == VK_ESCAPE {
        ESCRITO.set(None);
        cierra(v);
        return true;
    }
    if en_caja(v) {
        if k == VK_RETURN {
            v.enfoca(None);
            aplica(v);
            return true;
        }
        return false;
    }
    let r = rango();
    let p = r / if v.dedo.mayus { 500.0 } else { 100.0 };
    match k {
        VK_LEFT | VK_DOWN => a_pasos(v, -p, p),
        VK_RIGHT | VK_UP => a_pasos(v, p, p),
        VK_NEXT => a_pasos(v, -p * 10.0, p),
        VK_PRIOR => a_pasos(v, p * 10.0, p),
        VK_HOME => cambia(v, 0.0),
        VK_END => cambia(v, r),
        _ => return false,
    }
    true
}
