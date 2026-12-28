//! La forma de onda en la barra de progreso (Ajustes > Apariencia): se pinta detrás de la barra, que se vuelve transparente.
use crate::app::app;
use crate::mando::{id, pon};
use crate::modelos::lista;
use motor::arbol::V;
use motor::ventana::Ventana;

/// La de la que suena; si no la lleva, la barra de siempre.
pub fn carga(v: &mut Ventana) {
    let a = app();
    pon_onda(v, V::Nada);
    let Some(n) = a.actual.get().filter(|_| a.ajustes.borrow().waveform_seek) else { return a.nucleo.sin_onda() };
    let (ruta, buzon) = (a.con_biblioteca(|b| b.ruta(n)), a.buzon.clone());
    a.nucleo.onda(n, move |o| {
        buzon.vuelve(move |v| {
            let a = app();
            if a.ajustes.borrow().waveform_seek && a.actual.get().is_some_and(|n| a.con_biblioteca(|b| b.ruta(n) == ruta)) {
                pon_onda(v, lista(o.iter().map(|x| V::Num(*x as f64 / 255.0)).collect()));
            }
        });
    });
}
fn pon_onda(v: &mut Ventana, o: V) {
    let hay = !o.vacio();
    if *app().onda.borrow() == V::Nada && !hay {
        return;
    }
    *app().onda.borrow_mut() = o;
    if let Some(s) = id(v, "SeekSlider") {
        let e = v.a.recurso(s, if hay { "WaveSlider" } else { "ThinSlider" });
        pon(v, s, "Style", e);
    }
    va(v);
    v.a.cambia();
}
/// Por dónde va: lo que marque la barra, también mientras se arrastra.
pub fn va(v: &mut Ventana) {
    if *app().onda.borrow() == V::Nada {
        return;
    }
    let (Some(s), Some(o)) = (id(v, "SeekSlider"), id(v, "Waveform")) else { return };
    let (x, max) = (v.a.nombres.de("Value"), v.a.nombres.de("Maximum"));
    let (x, max) = (v.a.valor(s, x).num().unwrap_or(0.0), v.a.valor(s, max).num().unwrap_or(0.0));
    pon(v, o, "Progress", V::Num(if max > 0.0 { x / max } else { 0.0 }));
}
