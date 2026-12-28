//! Qué etiquetas toca leer ahora: primero las de la página que se ve, luego el resto. Nunca las de archivos que están solo en
//! la nube (leerlos los descargaría). Los hilos los pone quien la usa: esto solo lleva la cuenta.

use crate::biblioteca::{Biblioteca, NINGUNA};
use crate::cancion::marca;
use crate::meta::Meta;
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// Lo que se espera antes de volver a intentar una que no se pudo leer (el programa que la edita aún la tiene cogida).
const OTRA_VEZ: Duration = Duration::from_secs(15);
const INTENTOS: u32 = 3;

#[derive(Default)]
pub struct Cola {
    urgentes: VecDeque<u32>,
    siguiente: u32,
    /// Las que fallaron: cuándo toca otra vez, y cuántas van de cada una.
    luego: VecDeque<(Instant, u32)>,
    fallos: HashMap<u32, u32>,
    /// Las que se están leyendo.
    en_ello: Vec<u32>,
}

/// Qué hacer ahora.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Toca {
    Leer(u32),
    /// Nada hasta entonces.
    Esperar(Duration),
    /// Nada hasta que se cargue otra biblioteca o se pidan otras.
    Nada,
}

impl Cola {
    /// Las de la página que se acaba de abrir, por delante (y fuera las de la anterior).
    pub fn primero(&mut self, ids: impl IntoIterator<Item = u32>) {
        self.urgentes = ids.into_iter().collect();
    }

    /// Hay una biblioteca nueva: `ahora` es lo que da [`crate::biblioteca::Carga::Nueva`].
    pub fn cambiar(&mut self, ahora: &[u32]) {
        let donde = |id: &u32| ahora.get(*id as usize).copied().filter(|i| *i != NINGUNA);
        self.urgentes.clear();
        self.siguiente = 0;
        self.luego = self.luego.iter().filter_map(|(t, i)| Some((*t, donde(i)?))).collect();
        self.fallos = self.fallos.iter().filter_map(|(i, n)| Some((donde(i)?, *n))).collect();
        self.en_ello = self.en_ello.iter().filter_map(donde).collect();
    }

    pub fn siguiente(&mut self, b: &Biblioteca) -> Toca {
        while let Some((t, id)) = self.luego.front().copied() {
            if t > Instant::now() {
                break;
            }
            self.luego.pop_front();
            self.urgentes.push_back(id);
        }
        loop {
            let id = match self.urgentes.pop_front() {
                Some(id) => id,
                None if (self.siguiente as usize) < b.len() => {
                    self.siguiente += 1;
                    self.siguiente - 1
                }
                None => break,
            };
            if b.canciones.get(id as usize).is_some_and(|c| c.por_leer()) && !self.en_ello.contains(&id) {
                self.en_ello.push(id);
                return Toca::Leer(id);
            }
        }
        self.luego.front().map_or(Toca::Nada, |(t, _)| Toca::Esperar(t.saturating_duration_since(Instant::now())))
    }

    /// Se acabó de leer: lo pone en la canción o, si no se pudo, la apunta para dentro de un rato (tres veces como mucho).
    pub fn leida(&mut self, b: &mut Biblioteca, id: u32, meta: Option<&Meta>) {
        self.en_ello.retain(|x| *x != id);
        match meta {
            Some(m) => b.aplicar(id, m),
            None => {
                let n = self.fallos.entry(id).or_default();
                if *n < INTENTOS {
                    *n += 1;
                    self.luego.push_back((Instant::now() + OTRA_VEZ, id));
                }
            }
        }
    }
}

/// Una que se acaba de releer porque suena (estaba en la nube, o sin leer): si no se pudo, lo que ya se sabía de ella se queda.
pub fn releida(b: &mut Biblioteca, id: u32, meta: Option<&Meta>, nube: bool) {
    if let Some(m) = meta {
        b.aplicar(id, m);
    }
    if let Some(c) = b.canciones.get_mut(id as usize) {
        c.poner(marca::NUBE, nube);
    }
}
