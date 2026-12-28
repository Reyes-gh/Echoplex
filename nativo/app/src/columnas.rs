//! Las columnas de la tabla de canciones: orden, ancho y cuáles se ven, iguales en la cabecera y en todas las filas.
use crate::app::app;
use datos::ajustes::Ajustes;
use motor::arbol::{Id, V};
use motor::listas::Columnas;
use motor::ventana::Ventana;

/// Las que se pueden esconder (la de «hace cuánto» depende de la página).
pub const CLAVES: [&str; 8] = ["number", "title", "artist", "album", "format", "bpm", "fav", "duration"];

pub fn guardadas(s: &Ajustes) -> Columnas {
    let mut c = Columnas::default();
    if let Some(orden) = s.column_order.as_ref().filter(|o| !o.is_empty()) {
        let serie = c.cols.clone();
        let mut v: Vec<_> = vec![];
        for k in orden {
            if let Some(x) = serie.iter().find(|x| *x.clave == **k && !v.iter().any(|y: &motor::listas::Columna| y.clave == x.clave)) { v.push(x.clone()) }
        }
        // una que no conociera va detrás de la que la precede de serie; si esa no está, al final
        for (i, x) in serie.iter().enumerate().filter(|(_, x)| !orden.iter().any(|k| **k == *x.clave)) {
            let tras = i.checked_sub(1).and_then(|j| v.iter().position(|y| y.clave == serie[j].clave));
            v.insert(tras.map_or(v.len(), |p| p + 1), x.clone());
        }
        c.cols = v;
    }
    for x in &mut c.cols {
        if let Some(a) = s.column_sizes.as_ref().and_then(|m| m.get(&*x.clave)).filter(|a| **a > 0.0 && a.is_finite()) {
            x.ancho = if x.parte { *a } else { a.max(x.min) };
        }
    }
    if let Some(o) = &s.hidden_columns {
        c.numero = !o.iter().any(|k| k == "number");
        for x in &mut c.cols {
            x.ve = &*x.clave == "extra" || !o.iter().any(|k| **k == *x.clave);
        }
    }
    c
}
fn guarda(v: &Ventana) {
    let c = &v.a.columnas;
    let redondo = |x: f64| (x * 1000.0).round() / 1000.0;
    app().cambia_ajustes(|s| {
        s.column_order = Some(c.cols.iter().map(|x| x.clave.to_string()).collect());
        s.column_sizes = Some(c.cols.iter().map(|x| (x.clave.to_string(), redondo(x.ancho))).collect());
        s.hidden_columns = Some(CLAVES.iter().filter(|k| !ve(c, k)).map(|k| k.to_string()).collect());
    });
}
pub fn ve(c: &Columnas, k: &str) -> bool {
    if k == "number" { c.numero } else { c.cols.iter().any(|x| &*x.clave == k && x.ve) }
}
/// La enseña o la esconde, pero no la última que quede.
pub fn ensena(v: &mut Ventana, k: &str, si: bool) -> bool {
    if si == ve(&v.a.columnas, k) {
        return true;
    }
    if !si && CLAVES.iter().filter(|k| ve(&v.a.columnas, k)).count() <= 1 {
        return false;
    }
    if k == "number" { v.a.columnas.numero = si } else if let Some(x) = v.a.columnas.cols.iter_mut().find(|x| &*x.clave == k) { x.ve = si }
    guarda(v);
    v.a.cambia();
    true
}
pub fn de_serie(v: &mut Ventana) {
    v.a.columnas = Columnas::default();
    guarda(v);
    v.a.cambia();
}

/// Dónde empieza y cuánto mide cada una en esa cabecera, en puntos y desde su borde.
fn anchos(v: &Ventana, cabecera: Id) -> Vec<(f64, f64)> {
    let c = &v.a.columnas;
    let total = v.cajas.get(&cabecera).map_or(0.0, |x| x.sitio.w as f64);
    // la de «hace cuánto» solo está en algunas páginas
    let extra = v.a.e(cabecera).hijos.iter().any(|h| clave(v, *h).as_deref() == Some("extra") && v.a.visible(*h));
    let ve = |x: &motor::listas::Columna| x.ve && (&*x.clave != "extra" || extra);
    let primero = if c.numero { 44.0 } else { 0.0 };
    let fijo: f64 = primero + c.cols.iter().filter(|x| ve(x) && !x.parte).map(|x| x.ancho).sum::<f64>();
    let partes: f64 = c.cols.iter().filter(|x| ve(x) && x.parte).map(|x| x.ancho).sum();
    let mut en = primero;
    c.cols.iter().map(|x| {
        let w = if !ve(x) { 0.0 } else if x.parte { (total - fijo).max(0.0) * x.ancho / partes } else { x.ancho };
        en += w;
        (en - w, w)
    }).collect()
}
pub fn clave(v: &Ventana, i: Id) -> Option<String> {
    match v.a.nombres.busca("SongColumns.Key").map(|k| v.a.valor(i, k)) { Some(V::Txt(k)) => Some(k.to_string()), _ => None }
}

/// Mueve el borde derecho de una: gana ella y pierde la siguiente que se vea, o al revés.
pub fn estira(v: &mut Ventana, cabecera: Id, k: &str, cuanto: f64) {
    let w = anchos(v, cabecera);
    let c = &mut v.a.columnas.cols;
    let Some(i) = c.iter().position(|x| &*x.clave == k) else { return };
    let Some(j) = (i + 1..c.len()).find(|j| w[*j].1 > 0.5) else { return };
    let (wi, wj) = (w[i].1, w[j].1);
    let (menos, mas) = (c[i].min - wi, wj - c[j].min);
    if wi <= 0.0 || menos > mas {
        return;
    }
    let d = cuanto.clamp(menos, mas);
    if d.abs() < 0.1 {
        return;
    }
    let (ni, nj) = (wi + d, wj - d);
    if c[i].parte && c[j].parte {
        let suma = c[i].ancho + c[j].ancho;
        c[i].ancho = suma * ni / (ni + nj);
        c[j].ancho = suma - c[i].ancho;
    } else {
        c[i].ancho = if c[i].parte { c[i].ancho * ni / wi } else { ni };
        c[j].ancho = if c[j].parte { c[j].ancho * nj / wj } else { nj };
    }
    v.a.cambia();
}
pub fn estirada(v: &Ventana) {
    guarda(v);
}
/// En qué puesto caería lo que se suelte ahí, y dónde va la raya que lo marca.
pub fn destino(v: &Ventana, cabecera: Id, x: f64) -> (usize, f64) {
    let w = anchos(v, cabecera);
    let mut r = (0, w.first().map_or(0.0, |p| p.0));
    for (i, (en, ancho)) in w.iter().enumerate().filter(|(_, p)| p.1 > 0.5) {
        if x < en + ancho / 2.0 {
            return (i, *en);
        }
        r = (i + 1, en + ancho);
    }
    r
}
pub fn mueve(v: &mut Ventana, k: &str, a: usize) {
    let c = &mut v.a.columnas.cols;
    let Some(de) = c.iter().position(|x| &*x.clave == k) else { return };
    let x = c.remove(de);
    let a = if a > de { a - 1 } else { a }.min(c.len());
    c.insert(a, x);
    if a != de {
        guarda(v);
        v.a.cambia();
    }
}
