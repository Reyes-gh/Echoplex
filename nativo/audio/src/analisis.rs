//! Medir una canción entera en segundo plano: sonoridad, tempo y forma de onda en una sola pasada (decodificarla es lo caro).

use crate::bpm::{Estimador, Tempo};
use crate::decodificar::{abrir, Error};
use crate::formato::a_flotante;
use crate::onda::Onda;
use crate::origen::{Freno, Origen};
use crate::sonoridad::{Medida, Medidor};
use std::sync::atomic::{AtomicBool, Ordering};

/// Qué medir.
#[derive(Clone, Copy, Default, Debug)]
pub struct Que {
    pub sonoridad: bool,
    pub tempo: bool,
    pub onda: bool,
}

#[derive(Clone, Default, Debug)]
pub struct Analisis {
    pub medida: Option<Medida>,
    pub tempo: Option<Tempo>,
    /// 800 bytes ([`crate::onda`]).
    pub onda: Option<Vec<u8>>,
}

/// Decodifica la canción entera y la mide. Bloquea: en un hilo de fondo propio (ver [`ceder`]).
///
/// `seguir` se llama antes de cada medio segundo de audio: ahí se cede el paso, se espera a tener bajado lo siguiente de una
/// canción en línea o se cancela devolviendo false (también con `freno.cancelar()`, que corta la red).
pub fn analizar(origen: &Origen, que: Que, freno: &Freno, mut seguir: impl FnMut() -> bool) -> Result<Analisis, Error> {
    if !seguir() {
        return Err(Error::Cortado);
    }
    let mut lector = abrir(origen, freno)?;
    let f = lector.formato();
    let mut sonoridad = que.sonoridad.then(|| Medidor::nuevo(f.hz, f.canales));
    let mut tempo = que.tempo.then(|| Estimador::nuevo(f.hz, f.canales));
    let mut onda = que.onda.then(|| Onda::nueva(f.hz, f.canales, lector.duracion()));
    let canales = f.canales as usize;
    let ancho = f.bits as usize / 8;
    let mut buf = vec![0f32; 4096 / canales * canales];
    let mut hasta_seguir = 0i64;
    loop {
        if hasta_seguir <= 0 {
            if freno.cancelado() || !seguir() {
                return Err(Error::Cortado);
            }
            hasta_seguir = f.hz as i64 / 2;
        }
        let n = a_flotante(&f, lector.rellenar()?, &mut buf) / canales * canales;
        if n == 0 {
            break;
        }
        lector.consumir(n * ancho);
        hasta_seguir -= (n / canales) as i64;
        let trozo = &buf[..n];
        if let Some(m) = &mut sonoridad {
            m.anadir(trozo);
        }
        if let Some(t) = &mut tempo {
            t.anadir(trozo);
        }
        if let Some(o) = &mut onda {
            o.anadir(trozo);
        }
    }
    if lector.cortado() || freno.cancelado() {
        return Err(Error::Cortado);
    }
    Ok(Analisis {
        medida: sonoridad.and_then(|m| Some(Medida { lufs: m.integrada()?, pico: m.pico(), segundos: m.segundos() })),
        tempo: tempo.and_then(|t| t.estimar()),
        onda: onda.map(|o| o.acabar()),
    })
}

/// Pone el hilo actual (propio, no uno compartido) con la prioridad mínima y, con `fondo`, en el modo de fondo de Windows
/// (procesador, disco y memoria por detrás de todo). Se puede llamar las veces que haga falta: solo hace algo si cambia.
pub fn ceder(fondo: bool) {
    use std::cell::Cell;
    use windows::Win32::System::Threading::*;
    thread_local!(static AHORA: Cell<Option<bool>> = const { Cell::new(None) });
    let antes = AHORA.get();
    if antes == Some(fondo) {
        return;
    }
    AHORA.set(Some(fondo));
    unsafe {
        let hilo = GetCurrentThread();
        if antes.is_none() {
            let _ = SetThreadPriority(hilo, THREAD_PRIORITY_LOWEST);
        }
        if fondo {
            let _ = SetThreadPriority(hilo, THREAD_MODE_BACKGROUND_BEGIN);
        } else if antes.is_some() {
            let _ = SetThreadPriority(hilo, THREAD_MODE_BACKGROUND_END);
        }
    }
}

/// «Medir la biblioteca»: mide canciones una a una, en un hilo de prioridad mínima y con pausas. Se para al soltarlo.
pub struct MedirBiblioteca {
    parar: std::sync::Arc<(AtomicBool, Freno)>,
}

impl MedirBiblioteca {
    /// `siguiente` da la próxima (None: no hay más); `hecha` recibe lo medido de cada una (None si es ilegible), y
    /// `acabado`, cuántas se hicieron. Todo desde el hilo de fondo. `fondo`: ¿va ahora en el modo de fondo de Windows?
    pub fn empezar<T: Send + 'static>(
        mut siguiente: impl FnMut() -> Option<(T, Origen)> + Send + 'static,
        mut hecha: impl FnMut(T, Option<Medida>) + Send + 'static,
        acabado: impl FnOnce(u32) + Send + 'static,
        fondo: impl Fn() -> bool + Send + 'static,
    ) -> std::io::Result<Self> {
        let parar = std::sync::Arc::new((AtomicBool::new(false), Freno::default()));
        let p = parar.clone();
        std::thread::Builder::new().name("medir volumen".into()).stack_size(256 * 1024).spawn(move || {
            let mut hechas = 0;
            while !p.0.load(Ordering::Relaxed) {
                let Some((quien, origen)) = siguiente() else { break };
                let que = Que { sonoridad: true, ..Default::default() };
                let r = analizar(&origen, que, &p.1, || {
                    ceder(fondo());
                    !p.0.load(Ordering::Relaxed)
                });
                if matches!(r, Err(Error::Cortado)) {
                    break;
                }
                hecha(quien, r.ok().and_then(|a| a.medida));
                hechas += 1;
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            acabado(hechas);
        })?;
        Ok(Self { parar })
    }

    pub fn parar(&self) {
        self.parar.0.store(true, Ordering::Relaxed);
        self.parar.1.cancelar();
    }
}

impl Drop for MedirBiblioteca {
    fn drop(&mut self) {
        self.parar();
    }
}
