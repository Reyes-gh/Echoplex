//! Las actualizaciones: el aviso de la barra lateral y lo de Ajustes. Nada se instala sin que se pulse.
use crate::app::app;
use crate::mando::toast_de;
use crate::modelos::t;
use motor::arbol::V;
use motor::ventana::Ventana;
use red::{Cancel, ReleaseInfo, UpdateService, UpdateState};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

#[derive(Default)]
struct Estado {
    texto: Option<String>,
    buscando: bool,
    instalando: bool,
    /// La que se ofrece (con el aviso a la vista).
    disponible: Option<String>,
    publicada: Option<ReleaseInfo>,
}
thread_local! {
    static E: RefCell<Estado> = RefCell::default();
}
/// Al acabar de cerrarse hay que abrir la recién instalada.
static REINICIA: AtomicBool = AtomicBool::new(false);

fn texto((a, b, c): (u32, u32, u32)) -> String {
    format!("{a}.{b}.{c}")
}
fn di(x: String) {
    E.with(|e| e.borrow_mut().texto = Some(x));
}

/// Al abrir: borra lo que dejó la actualización anterior y, si está activado, mira si hay una versión nueva (con un respiro:
/// que la biblioteca cargue antes).
pub fn al_abrir() {
    let buzon = app().buzon.clone();
    let mira = app().ajustes.borrow().auto_update;
    std::thread::spawn(move || {
        // también da tiempo a que termine de cerrarse la versión de la que se viene: sus archivos están en uso
        std::thread::sleep(Duration::from_secs(4));
        UpdateService::cleanup_old_files(None);
        if mira {
            buzon.vuelve(|v| busca(v, false));
        }
    });
}

/// `a_mano`, desde «Buscar ahora»: también ofrece una versión omitida y dice que ya está al día.
pub fn busca(v: &mut Ventana, a_mano: bool) {
    let ocupado = E.with(|e| {
        let mut e = e.borrow_mut();
        e.instalando || std::mem::replace(&mut e.buscando, true)
    });
    if ocupado {
        return;
    }
    di("Buscando actualizaciones…".into());
    let a = app();
    let (red, buzon) = (a.nucleo.red.clone(), a.buzon.clone());
    std::thread::spawn(move || {
        let r = UpdateService::new(red, None).check(&Cancel::new());
        buzon.vuelve(move |v| {
            E.with(|e| e.borrow_mut().buscando = false);
            if let Ok(r) = r {
                encontrada(v, r, a_mano);
            }
            v.a.cambia();
        });
    });
    v.a.cambia();
}

fn encontrada(v: &mut Ventana, r: red::UpdateResult, a_mano: bool) {
    di(r.message.clone());
    match (r.state, r.release) {
        (UpdateState::Available, Some(p)) => {
            let x = texto(p.version);
            if !a_mano && app().ajustes.borrow().skipped_version.as_deref() == Some(&*x) {
                return di(format!("Echoplex {x} disponible (omitida)"));
            }
            E.with(|e| {
                let mut e = e.borrow_mut();
                (e.disponible, e.publicada) = (Some(x), Some(p));
            });
        }
        // sin conexión al abrir no se avisa
        (UpdateState::Failed, _) if a_mano => toast_de(v, r.message, 8.0),
        (UpdateState::UpToDate, _) if a_mano => toast_de(v, r.message, 4.0),
        _ => {}
    }
}

/// Descarga, comprueba, instala y reinicia, guardándolo todo como al cerrar.
fn instala(v: &mut Ventana) {
    let Some(p) = E.with(|e| {
        let mut e = e.borrow_mut();
        let p = e.publicada.clone().filter(|_| !e.instalando)?;
        e.instalando = true;
        Some(p)
    }) else {
        return;
    };
    let m = format!("Descargando Echoplex {}…", texto(p.version));
    di(m.clone());
    toast_de(v, m, 4.0);
    let a = app();
    let (red, buzon) = (a.nucleo.red.clone(), a.buzon.clone());
    std::thread::spawn(move || {
        let r = UpdateService::new(red, None).install(&p, &Cancel::new());
        buzon.vuelve(move |v| {
            E.with(|e| e.borrow_mut().instalando = false);
            if let Ok(r) = r {
                di(r.message.clone());
                if r.state == UpdateState::Installed {
                    app().cambia_ajustes(|s| s.skipped_version = None);
                    REINICIA.store(true, Relaxed);
                    crate::marco::sal(v);
                } else {
                    toast_de(v, r.message, 8.0);
                }
            }
            v.a.cambia();
        });
    });
    v.a.cambia();
}

pub fn evento(v: &mut Ventana, m: &str) {
    match m {
        "CheckUpdates_Click" => busca(v, true),
        "InstallUpdate_Click" => instala(v),
        "SkipUpdate_Click" => {
            let x = E.with(|e| {
                let mut e = e.borrow_mut();
                e.publicada = None;
                e.disponible.take()
            });
            if let Some(x) = x {
                let m = format!("Echoplex {x} omitida: no volverá a avisar de esta versión");
                app().cambia_ajustes(|s| s.skipped_version = Some(x));
                di(m.clone());
                toast_de(v, m, 4.0);
            }
        }
        // hasta la próxima vez que se abra
        "DismissUpdate_Click" => E.with(|e| e.borrow_mut().disponible = None),
        _ => return,
    }
    v.a.cambia();
}

pub fn dame(p: &str) -> Option<V> {
    let o = |x: &Option<String>| x.as_deref().map_or(V::Nada, |x| t(x));
    E.with(|e| {
        let e = e.borrow();
        Some(match p {
            "UpdateAvailable" => o(&e.disponible),
            "UpdateStatus" => o(&e.texto),
            "IsInstallingUpdate" => V::Si(e.instalando),
            "IsCheckingUpdates" => V::Si(e.buscando),
            _ => return None,
        })
    })
}

/// Ya cerrada y con todo guardado: si se ha instalado otra versión, se abre. `suelta`: la marca de «ya está abierto».
pub fn reinicia_si_toca(suelta: impl FnOnce()) {
    if REINICIA.load(Relaxed) {
        let _ = UpdateService::restart(suelta);
    }
}
