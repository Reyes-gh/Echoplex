//! Arrastrar y soltar: canciones y carpetas a la cola o a una playlist, la cola para reordenarla y las cabeceras de la tabla.
use crate::app::app;
use crate::mando::{self, pon};
use crate::menus::Menu;
use crate::modelos::t;
use crate::{Mando, columnas, dato_de};
use motor::arbol::Id;
use motor::globos::Donde;
use motor::ventana::Ventana;
use std::cell::{Cell, RefCell};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG, SM_CYDRAG};

#[derive(Clone)]
enum Lleva {
    Canciones(Vec<u32>),
    /// Su puesto en la cola.
    DeCola(usize),
    Columna(String),
}
thread_local! {
    static DE: Cell<Option<(Id, f32, f32)>> = const { Cell::new(None) };
    /// Se ha pulsado una de varias elegidas: las demás se sueltan al levantar el botón, por si se van a arrastrar todas.
    static LUEGO: Cell<bool> = const { Cell::new(false) };
    static LLEVA: RefCell<Option<Lleva>> = const { RefCell::new(None) };
    static SOBRE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// La playlist en la que caería lo que se lleva.
pub fn sobre(id: &str) -> bool {
    SOBRE.with_borrow(|s| s.as_deref() == Some(id))
}
fn apunta(v: &Ventana, i: Id) {
    DE.set(Some((i, v.dedo.x, v.dedo.y)));
}
/// Lo cogido, si ya se ha movido lo bastante. Con un tirón rápido, el ratón puede estar ya sobre otra fila.
fn cogido(v: &Ventana, tipo: &str) -> Option<Id> {
    DE.get().map(|d| d.0).filter(|d| v.a.vale(*d) && v.a.es(*d, tipo) && se_mueve(v, *d))
}
fn se_mueve(v: &Ventana, i: Id) -> bool {
    let k = v.escala;
    let (w, h) = unsafe { (GetSystemMetrics(SM_CXDRAG) as f32 / k, GetSystemMetrics(SM_CYDRAG) as f32 / k) };
    v.dedo.abajo && !v.llevando() && DE.get().is_some_and(|(de, x, y)| de == i && ((v.dedo.x - x).abs() >= w || (v.dedo.y - y).abs() >= h))
}
fn empieza(v: &mut Ventana, que: Lleva) {
    DE.set(None);
    LUEGO.set(false);
    let copia = matches!(que, Lleva::Canciones(_));
    LLEVA.set(Some(que));
    v.lleva(copia);
}
fn raya(v: &mut Ventana, cabecera: Id, x: Option<f64>) {
    if let Some(r) = v.a.con_nombre(cabecera, "ColumnDropLine") {
        if let Some(x) = x {
            pon(v, r, "Margin", t(format!("{},2,0,2", x - 1.0)));
        }
        pon(v, r, "Visibility", t(if x.is_some() { "Visible" } else { "Collapsed" }));
        v.a.toca(r);
    }
}
fn borde(v: &mut Ventana, i: Id, si: bool) {
    if si {
        let c = v.a.recurso(i, "AccentBrush");
        pon(v, i, "BorderBrush", c);
    }
    pon(v, i, "BorderThickness", t(if si { "0,2,0,0" } else { "0" }));
    v.a.toca(i);
}
/// Al final de la cola.
fn encola(v: &mut Ventana, ns: Vec<u32>) {
    if !ns.is_empty() {
        let n = ns.len();
        app().rep.encolar(app().nucleo.ids(&ns));
        mando::toast_de(v, if n == 1 { "Añadida a la cola".to_owned() } else { format!("{n} canciones añadidas a la cola") }, 3.0);
    }
}

/// Dice si era suyo.
pub fn evento(mando: &Mando, v: &mut Ventana, i: Id, maneja: &str) -> bool {
    let lleva = LLEVA.with_borrow(|l| l.clone()).filter(|_| maneja.ends_with("_DragOver") || maneja.ends_with("_Drop"));
    match maneja {
        // ---------- lo que se coge ----------
        "Row_DragDown" => {
            apunta(v, i);
            let varias = v.a.e(i).padre.and_then(|p| v.a.virtual_de(p)).is_some_and(|x| x.elegidas.len() > 1);
            let k = v.a.nombres.de("IsSelected");
            let luego = v.dedo.clics == 1 && varias && v.a.valor(i, k).si() && !v.dedo.mayus && !v.dedo.ctrl && !v.dedo.alt && v.bajo_el_raton("Button").is_none();
            LUEGO.set(luego);
            v.atendido = luego;
        }
        "Row_DragUp" => {
            DE.set(None);
            if LUEGO.replace(false) {
                v.elige_solo(i);
            }
        }
        "Row_DragMove" => if let Some(i) = cogido(v, "ListViewItem") {
            let (ns, ..) = mando.elegidas(v, i);
            if !ns.is_empty() { empieza(v, Lleva::Canciones(ns)) }
        },
        // pasa por todas las carpetas de encima: vale la de debajo del ratón
        "Node_DragDown" => if v.bajo_el_raton("TreeViewItem") == Some(i) { apunta(v, i) },
        "Node_DragMove" => if let Some(i) = cogido(v, "TreeViewItem") {
            let ns = dato_de(v, i).map(|m| m.dame("Path").texto()).map_or(vec![], |r| app().con_biblioteca(|b| b.buscar_carpeta(&r).map_or(vec![], |c| b.canciones_bajo(c))));
            if ns.is_empty() { DE.set(None) } else { empieza(v, Lleva::Canciones(ns)) }
            v.atendido = true;
        },
        "QueueItem_DragDown" => if v.bajo_el_raton("Button").is_none() { apunta(v, i) },
        "QueueItem_DragMove" => if let Some(i) = cogido(v, "Border") && let Some(n) = dato_de(v, i).and_then(|m| m.dame("Puesto").num()) { empieza(v, Lleva::DeCola(n as usize)) },
        "ColumnHeader_MouseDown" => apunta(v, i),
        "ColumnHeader_MouseMove" => if v.dedo.abajo && !v.llevando() && let Some((de, x, _)) = DE.get() && (v.dedo.x - x).abs() >= 8.0 && let Some(k) = columnas::clave(v, de).filter(|_| v.a.vale(de)) { empieza(v, Lleva::Columna(k)) },

        // ---------- donde se suelta ----------
        "QueueItem_DragOver" => if matches!(lleva, Some(Lleva::Canciones(_) | Lleva::DeCola(_))) { borde(v, i, true); v.atendido = true },
        "QueueItem_DragLeave" => borde(v, i, false),
        "QueueItem_Drop" => {
            let Some(en) = dato_de(v, i).and_then(|m| m.dame("Puesto").num()).map(|n| n as usize) else { return true };
            match lleva {
                Some(Lleva::DeCola(de)) => app().rep.mover_en_cola(de, en),
                Some(Lleva::Canciones(ns)) => app().rep.encolar_en(app().nucleo.ids(&ns), en),
                _ => return true,
            }
            v.atendido = true;
        }
        "QueuePanel_DragOver" => v.atendido = matches!(lleva, Some(Lleva::Canciones(_) | Lleva::DeCola(_))),
        "QueuePanel_Drop" => {
            match lleva { Some(Lleva::DeCola(de)) => app().rep.mover_en_cola(de, usize::MAX), Some(Lleva::Canciones(ns)) => encola(v, ns), _ => {} }
            v.atendido = true;
        }
        "Playlist_DragOver" => if matches!(lleva, Some(Lleva::Canciones(_))) && let Some(m) = dato_de(v, i) {
            let id = m.dame("Id").texto().to_string();
            if SOBRE.replace(Some(id.clone())) != Some(id) { v.a.cambia() }
            v.atendido = true;
        },
        "Playlist_DragLeave" => if SOBRE.take().is_some() { v.a.cambia() },
        "Playlist_Drop" => if let (Some(Lleva::Canciones(ns)), Some(m)) = (lleva, dato_de(v, i)) {
            mando::a_playlist(v, &m.dame("Id").texto(), &ns);
            v.atendido = true;
        },
        "ColumnHeader_DragOver" => if let Some(Lleva::Columna(_)) = lleva {
            let x = v.cajas.get(&i).map_or(0.0, |c| (v.dedo.x - c.sitio.x) as f64);
            let (_, x) = columnas::destino(v, i, x);
            raya(v, i, Some(x));
            v.atendido = true;
        },
        "ColumnHeader_DragLeave" => raya(v, i, None),
        "ColumnHeader_Drop" => if let Some(Lleva::Columna(k)) = lleva {
            let x = v.cajas.get(&i).map_or(0.0, |c| (v.dedo.x - c.sitio.x) as f64);
            let (n, _) = columnas::destino(v, i, x);
            columnas::mueve(v, &k, n);
            v.atendido = true;
        },

        // ---------- la cabecera de la tabla ----------
        "ColumnGrip_DragDelta" => if let (Some(c), Some(k)) = (v.a.e(i).padre, columnas::clave(v, i)) {
            let d = v.dedo.dx as f64;
            columnas::estira(v, c, &k, d);
        },
        "ColumnGrip_DragCompleted" => columnas::estirada(v),
        "ColumnHeader_RightClick" => {
            let mut m = Menu::nuevo();
            m.pon("Restablecer columnas", "\u{E72C}", columnas::de_serie);
            m.abre(v, Donde::Raton);
            v.atendido = true;
        }
        _ => return false,
    }
    true
}
