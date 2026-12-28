//! Cancelar algo que está esperando (a la red, a otro hilo) desde cualquier hilo.
//!
//! Como el `CancellationToken` de .NET: una señal de un solo uso que se puede encadenar (la de una lectura cuelga de la de
//! su archivo) y a la que se le pueden colgar avisos. Quien espera duerme de verdad; nadie sondea.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

/// Un hilo que falló con el cerrojo cogido no debe tumbar a los demás: los datos siguen siendo válidos.
pub(crate) fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Espera en la condición hasta el plazo (`None` = lo que haga falta). `false` si el plazo ya pasó.
pub(crate) fn wait_until<'a, T>(cv: &Condvar, g: MutexGuard<'a, T>, until: Option<Instant>) -> (MutexGuard<'a, T>, bool) {
    match until {
        None => (cv.wait(g).unwrap_or_else(|e| e.into_inner()), true),
        Some(t) => {
            let left = t.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return (g, false);
            }
            (cv.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0, true)
        }
    }
}

type Callback = Arc<dyn Fn() + Send + Sync>;

struct State {
    next: u64,
    subs: Vec<(u64, Callback)>,
    /// Lo que la une a las señales de las que cuelga (al soltarla, se descuelga sola).
    parents: Vec<CancelReg>,
}

struct Inner {
    on: AtomicBool,
    st: Mutex<State>,
    cv: Condvar,
}

/// Señal de cancelación. Copiarla no crea otra: todas las copias son la misma.
#[derive(Clone)]
pub struct Cancel(Arc<Inner>);

/// Un aviso colgado de una señal; al soltarlo se descuelga.
pub struct CancelReg {
    owner: Weak<Inner>,
    id: u64,
}

impl Default for Cancel {
    fn default() -> Self {
        Self::new()
    }
}

impl Cancel {
    pub fn new() -> Self {
        Cancel(Arc::new(Inner {
            on: AtomicBool::new(false),
            st: Mutex::new(State { next: 0, subs: Vec::new(), parents: Vec::new() }),
            cv: Condvar::new(),
        }))
    }

    /// Una señal que también salta cuando salta cualquiera de estas.
    pub fn linked(parents: &[&Cancel]) -> Self {
        let c = Cancel::new();
        for p in parents {
            let weak = Arc::downgrade(&c.0);
            let reg = p.on_cancel(move || {
                if let Some(inner) = weak.upgrade() {
                    Cancel(inner).cancel();
                }
            });
            lock(&c.0.st).parents.push(reg);
        }
        c
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.on.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        let subs = {
            let mut st = lock(&self.0.st);
            if self.0.on.swap(true, Ordering::AcqRel) {
                return;
            }
            std::mem::take(&mut st.subs)
        };
        self.0.cv.notify_all();
        // fuera del cerrojo: un aviso puede descolgarse o cancelar otras
        for (_, f) in subs {
            f();
        }
    }

    /// Llama a `f` cuando se cancele (ahora mismo si ya lo está). El aviso puede llegar un instante después de soltar el
    /// registro, así que `f` solo debe despertar a alguien.
    pub fn on_cancel(&self, f: impl Fn() + Send + Sync + 'static) -> CancelReg {
        let mut st = lock(&self.0.st);
        if self.is_cancelled() {
            drop(st);
            f();
            return CancelReg { owner: Weak::new(), id: 0 };
        }
        st.next += 1;
        let id = st.next;
        st.subs.push((id, Arc::new(f)));
        CancelReg { owner: Arc::downgrade(&self.0), id }
    }

    /// Duerme ese tiempo o hasta que se cancele. Devuelve si se canceló.
    pub fn sleep(&self, time: Duration) -> bool {
        let until = Instant::now() + time;
        let mut st = lock(&self.0.st);
        while !self.is_cancelled() {
            let (g, waiting) = wait_until(&self.0.cv, st, Some(until));
            st = g;
            if !waiting {
                break;
            }
        }
        self.is_cancelled()
    }
}

impl Drop for CancelReg {
    fn drop(&mut self) {
        let Some(owner) = self.owner.upgrade() else { return };
        // el aviso se suelta fuera del cerrojo (puede ser el último dueño de otra señal)
        let removed = {
            let mut st = lock(&owner.st);
            st.subs.iter().position(|(id, _)| *id == self.id).map(|i| st.subs.swap_remove(i))
        };
        drop(removed);
    }
}

/// Paso con un número de plazas (como `SemaphoreSlim`): la espera se puede cancelar.
pub(crate) struct Gate {
    free: Arc<(Mutex<usize>, Condvar)>,
}

pub(crate) struct Pass(Arc<(Mutex<usize>, Condvar)>);

impl Gate {
    pub fn new(places: usize) -> Self {
        Gate { free: Arc::new((Mutex::new(places), Condvar::new())) }
    }

    /// Espera su turno; `Err` si se cancela o se pasa el plazo antes.
    pub fn enter(&self, ct: &Cancel, until: Option<Instant>) -> Result<Pass, crate::NetError> {
        let shared = self.free.clone();
        let _wake = ct.on_cancel(move || {
            let _g = lock(&shared.0);
            shared.1.notify_all();
        });
        let mut free = lock(&self.free.0);
        loop {
            if ct.is_cancelled() {
                return Err(crate::NetError::Cancelled);
            }
            if *free > 0 {
                *free -= 1;
                return Ok(Pass(self.free.clone()));
            }
            let (g, waiting) = wait_until(&self.free.1, free, until);
            free = g;
            if !waiting {
                return Err(crate::NetError::Timeout);
            }
        }
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        *lock(&self.0.0) += 1;
        self.0.1.notify_one();
    }
}

/// Un hilo con poca pila (los de aquí solo esperan y copian). `false` si Windows no puede crearlo.
pub(crate) fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> bool {
    std::thread::Builder::new().name(name.into()).stack_size(256 * 1024).spawn(f).is_ok()
}
