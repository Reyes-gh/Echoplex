//! Lo que comparten el hilo que decodifica y el de audio: un anillo con sonido ya listo y los recados entre los dos. El hilo
//! de audio no espera nunca, no reserva memoria y no pide ningún cerrojo: solo copia del anillo y, en la salida normal, pasa
//! el ecualizador (ahí y no antes, para que un ajuste se oiga al momento).

use crate::dispositivo::FormatoSalida;
use crate::ecualizador::{Cadena, Procesador};
use crate::evento::Evento;
use crate::formato::Formato;
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Arc, OnceLock};
use std::thread::Thread;

const NUNCA: u64 = u64::MAX;

pub(crate) struct Nucleo {
    /// Lo que trae el archivo y lo que se le da a la tarjeta.
    pub formato: Formato,
    pub salida: FormatoSalida,
    pub exclusivo: bool,
    /// Memoria del anillo, en trozos de 8 bytes para que las muestras queden alineadas.
    anillo: Box<[UnsafeCell<u64>]>,
    capacidad: u64,
    /// Bytes escritos y leídos desde el principio (el sitio en el anillo es el resto de dividir por su capacidad).
    escrito: AtomicU64,
    leido: AtomicU64,
    /// El hilo de audio no pasa de aquí (para poder retirar lo escrito detrás).
    tope: AtomicU64,
    /// Donde se acaba todo, si ya se sabe.
    fin: AtomicU64,
    terminado: AtomicBool,
    /// Donde empieza la canción siguiente, si ya está en el anillo, y con qué normalización entra.
    marca: AtomicU64,
    marca_ganancia: AtomicU64,
    marca_de_golpe: AtomicBool,
    marca_pos: AtomicU64,
    /// Canciones por las que ha pasado el sonido (0: la primera).
    pub cancion: AtomicU32,
    /// Por dónde va la que suena, en tramas.
    pos: AtomicU64,
    /// El hilo de audio está mirando o copiando ahora mismo.
    ocupado: AtomicBool,
    pub cerrado: AtomicBool,
    pub salto_pedido: AtomicU32,
    pub salto_hecho: AtomicU32,
    pub salto_a: AtomicU64,
    /// En qué canción se pidió: si entretanto empezó a sonar otra, no vale.
    pub salto_de: AtomicU32,
    reiniciar: AtomicBool,
    cadena: AtomicPtr<Cadena>,
    usada: AtomicPtr<Cadena>,
    ganancia: AtomicU64,
    ganancia_de: AtomicU32,
    ganancia_nueva: AtomicBool,
    lector: OnceLock<Thread>,
    lector_duerme: AtomicBool,
    control: Arc<Evento>,
}

// SAFETY: el anillo es de un solo escritor (el hilo lector) y un solo lector (el de audio), y cada uno toca solo su parte:
// lo escrito se publica en `escrito` y lo leído en `leido`
unsafe impl Send for Nucleo {}
unsafe impl Sync for Nucleo {}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Servido {
    Sonido,
    /// Salto en curso o cerrándose.
    Silencio,
    /// No hay bastante decodificado.
    Hambre,
    Fin,
}

impl Nucleo {
    pub fn nuevo(formato: Formato, salida: FormatoSalida, exclusivo: bool, control: Arc<Evento>) -> Self {
        // un segundo de sonido: en un disco lento o con el procesador a tope da margen, y el lector trabaja a ratos largos.
        // Con frecuencias y canales de sobra, menos, que ocuparía megas
        let trama = salida.trama() as u64;
        let un_segundo = salida.hz as u64 * trama;
        let bytes = un_segundo.min((1536 * 1024).max(un_segundo * 3 / 10));
        // múltiplo de la trama y de 8 a la vez
        let capacidad = (bytes / (trama * 8)).max(64) * trama * 8;
        Self {
            formato,
            salida,
            exclusivo,
            anillo: (0..capacidad / 8).map(|_| UnsafeCell::new(0)).collect(),
            capacidad,
            escrito: AtomicU64::new(0),
            leido: AtomicU64::new(0),
            tope: AtomicU64::new(NUNCA),
            fin: AtomicU64::new(NUNCA),
            terminado: AtomicBool::new(false),
            marca: AtomicU64::new(NUNCA),
            marca_ganancia: AtomicU64::new(0),
            marca_de_golpe: AtomicBool::new(false),
            marca_pos: AtomicU64::new(0),
            cancion: AtomicU32::new(0),
            pos: AtomicU64::new(0),
            ocupado: AtomicBool::new(false),
            cerrado: AtomicBool::new(false),
            salto_pedido: AtomicU32::new(0),
            salto_hecho: AtomicU32::new(0),
            salto_a: AtomicU64::new(0),
            salto_de: AtomicU32::new(0),
            reiniciar: AtomicBool::new(false),
            cadena: AtomicPtr::default(),
            usada: AtomicPtr::default(),
            ganancia: AtomicU64::new(0),
            ganancia_de: AtomicU32::new(0),
            ganancia_nueva: AtomicBool::new(false),
            lector: OnceLock::new(),
            lector_duerme: AtomicBool::new(false),
            control,
        }
    }

    fn base(&self) -> *mut u8 {
        self.anillo.as_ptr() as *mut u8
    }

    pub fn saltando(&self) -> bool {
        self.salto_pedido.load(SeqCst) != self.salto_hecho.load(SeqCst)
    }

    /// Por dónde va, en segundos (saltando, a dónde va).
    pub fn posicion(&self) -> f64 {
        let t = if self.saltando() { self.salto_a.load(SeqCst) } else { self.pos.load(SeqCst) };
        t as f64 / self.formato.hz as f64
    }

    // ---------- desde el hilo de audio ----------

    /// Llena `dst` con lo siguiente. Devuelve los bytes puestos; los demás quedan sin tocar.
    pub fn servir(&self, eq: &mut Option<Procesador>, dst: &mut [u8]) -> (usize, Servido) {
        self.ocupado.store(true, SeqCst);
        let r = self.servir_ocupado(eq, dst);
        self.ocupado.store(false, SeqCst);
        // con medio anillo libre ya merece la pena que el lector se despierte
        if self.lector_duerme.load(SeqCst) && self.libre() * 2 >= self.capacidad && self.lector_duerme.swap(false, SeqCst) {
            self.despertar_lector();
        }
        r
    }

    /// Tras quedarse sin sonido: ¿hay ya 200 ms, o todo lo que queda?
    pub fn repuesto(&self) -> bool {
        let hay = self.escrito.load(SeqCst) - self.leido.load(SeqCst);
        hay >= (self.salida.hz as u64 / 5 * self.salida.trama() as u64).min(self.capacidad / 2)
            || self.fin.load(SeqCst) != NUNCA
    }

    fn servir_ocupado(&self, eq: &mut Option<Procesador>, dst: &mut [u8]) -> (usize, Servido) {
        if self.cerrado.load(SeqCst) || self.saltando() {
            return (0, Servido::Silencio);
        }
        if let Some(eq) = eq {
            self.recados(eq);
        }
        let trama = self.salida.trama() as u64;
        let total = dst.len() as u64 / trama * trama;
        let mut hecho = 0;
        while hecho < total {
            let leido = self.leido.load(SeqCst);
            let tope = self.tope.load(SeqCst);
            let marca = self.marca.load(SeqCst);
            if leido == marca && leido < tope {
                self.pasar_marca(eq);
                continue;
            }
            let hasta = self.escrito.load(SeqCst).min(tope).min(marca);
            let en = leido % self.capacidad;
            let n = hasta.saturating_sub(leido).min(total - hecho).min(self.capacidad - en);
            if n == 0 {
                if self.fin.load(SeqCst) == leido && tope == NUNCA {
                    self.terminado.store(true, SeqCst);
                    return (hecho as usize, Servido::Fin);
                }
                return (hecho as usize, Servido::Hambre);
            }
            let trozo = &mut dst[hecho as usize..(hecho + n) as usize];
            // SAFETY: entre `leido` y `escrito` el lector no escribe
            unsafe { std::ptr::copy_nonoverlapping(self.base().add(en as usize), trozo.as_mut_ptr(), n as usize) };
            if let Some(eq) = eq {
                // SAFETY: cualquier patrón de bits vale como f32
                let (antes, muestras, _) = unsafe { trozo.align_to_mut::<f32>() };
                debug_assert!(antes.is_empty());
                eq.procesar(muestras);
            }
            self.leido.store(leido + n, SeqCst);
            self.pos.fetch_add(n / trama, SeqCst);
            hecho += n;
        }
        (hecho as usize, Servido::Sonido)
    }

    fn pasar_marca(&self, eq: &mut Option<Procesador>) {
        if let Some(eq) = eq {
            eq.poner_ganancia(f64::from_bits(self.marca_ganancia.load(SeqCst)), self.marca_de_golpe.load(SeqCst));
        }
        self.pos.store(self.marca_pos.load(SeqCst), SeqCst);
        self.marca.store(NUNCA, SeqCst);
        self.cancion.fetch_add(1, SeqCst);
        self.control.avisar();
    }

    /// Lo que se haya pedido desde la última vez: otro ecualizador, otra normalización, empezar de cero tras un salto.
    fn recados(&self, eq: &mut Procesador) {
        if self.reiniciar.swap(false, SeqCst) {
            eq.reiniciar();
        }
        if self.usada.load(SeqCst).is_null() {
            // las que ya no hacen falta las suelta el lector: aquí no se toca la memoria del programa
            if let Some(c) = eq.sobrante() {
                self.usada.store(Box::into_raw(c), SeqCst);
            }
        }
        if eq.admite_cadena() {
            let p = self.cadena.swap(std::ptr::null_mut(), SeqCst);
            if !p.is_null() {
                // SAFETY: viene de Box::into_raw y el intercambio la deja en un solo sitio
                eq.poner_cadena(unsafe { Box::from_raw(p) });
            }
        }
        if self.ganancia_nueva.swap(false, SeqCst) && self.ganancia_de.load(SeqCst) == self.cancion.load(SeqCst) {
            eq.poner_ganancia(f64::from_bits(self.ganancia.load(SeqCst)), false);
        }
    }

    // ---------- desde el hilo lector ----------

    pub fn soy_el_lector(&self) {
        let _ = self.lector.set(std::thread::current());
    }

    pub fn despertar_lector(&self) {
        if let Some(h) = self.lector.get() {
            h.unpark();
        }
    }

    /// Duerme al lector hasta que haya sitio de sobra o le llegue un recado. Puede despertar sin motivo.
    pub fn dormir_lector(&self, lleno: bool, nada_pendiente: impl Fn() -> bool) {
        self.recoger();
        self.lector_duerme.store(lleno, SeqCst);
        if nada_pendiente() && (!lleno || self.libre() * 2 < self.capacidad) {
            std::thread::park();
        }
        self.lector_duerme.store(false, SeqCst);
    }

    /// Espera a que el hilo de audio termine lo que esté haciendo: lo que se haya cambiado antes de llamar ya lo ve.
    pub fn esperar_audio(&self) {
        while self.ocupado.load(SeqCst) {
            std::thread::yield_now();
        }
    }

    pub fn libre(&self) -> u64 {
        self.capacidad - (self.escrito.load(SeqCst) - self.leido.load(SeqCst))
    }

    /// Sitio seguido para escribir (en bytes, tramas enteras).
    #[allow(clippy::mut_from_ref)]
    pub fn sitio(&self, max: usize) -> &mut [u8] {
        let en = self.escrito.load(SeqCst) % self.capacidad;
        let n = self.libre().min(self.capacidad - en).min(max as u64);
        // SAFETY: lo que hay de `escrito` a `leido + capacidad` es solo del lector
        unsafe { std::slice::from_raw_parts_mut(self.base().add(en as usize), n as usize) }
    }

    pub fn publicar(&self, bytes: usize) {
        self.escrito.fetch_add(bytes as u64, SeqCst);
    }

    /// Lo que se escriba desde ahora es ya de la canción siguiente.
    pub fn marcar(&self, ganancia: f64, de_golpe: bool, pos: u64) {
        self.marca_ganancia.store(ganancia.to_bits(), SeqCst);
        self.marca_de_golpe.store(de_golpe, SeqCst);
        self.marca_pos.store(pos, SeqCst);
        self.marca.store(self.escrito.load(SeqCst), SeqCst);
    }

    /// Retira del anillo lo ya escrito de la canción siguiente. False: tarde, ya ha empezado a sonar.
    pub fn retirar_marca(&self) -> bool {
        let en = self.marca.load(SeqCst);
        if en == NUNCA {
            return false;
        }
        self.tope.store(en, SeqCst);
        self.esperar_audio();
        // con el tope puesto, el hilo de audio ya no puede pasar la marca: o la pasó antes, o ya no la pasa
        let a_tiempo = self.marca.load(SeqCst) == en;
        if a_tiempo {
            self.escrito.store(en, SeqCst);
            self.fin.store(NUNCA, SeqCst);
            self.marca.store(NUNCA, SeqCst);
        }
        self.tope.store(NUNCA, SeqCst);
        a_tiempo
    }

    /// Ya no se escribirá más.
    pub fn poner_fin(&self) {
        self.fin.store(self.escrito.load(SeqCst), SeqCst);
    }

    /// Sí se va a escribir más. False: tarde, la salida ya se ha dado por acabada.
    pub fn quitar_fin(&self) -> bool {
        self.fin.store(NUNCA, SeqCst);
        self.esperar_audio();
        !self.terminado.load(SeqCst)
    }

    /// Al empezar un salto (el hilo de audio da silencio y no toca nada): avanza dentro de lo que ya hay en el anillo si
    /// llega; si no, lo vacía.
    pub fn colocar(&self, trama: u64, dentro: bool) -> bool {
        self.esperar_audio();
        self.terminado.store(false, SeqCst);
        self.reiniciar.store(true, SeqCst);
        let (leido, escrito) = (self.leido.load(SeqCst), self.escrito.load(SeqCst));
        let avance = trama.checked_sub(self.pos.load(SeqCst)).map(|t| t.saturating_mul(self.salida.trama() as u64));
        if let (true, Some(a)) = (dentro, avance) {
            if a <= escrito - leido {
                self.leido.store(leido + a, SeqCst);
                self.pos.store(trama, SeqCst);
                return true;
            }
        }
        self.leido.store(escrito, SeqCst);
        self.fin.store(NUNCA, SeqCst);
        false
    }

    pub fn poner_posicion(&self, trama: u64) {
        self.pos.store(trama, SeqCst);
    }

    pub fn poner_ganancia(&self, cancion: u32, lineal: f64) {
        self.ganancia.store(lineal.to_bits(), SeqCst);
        self.ganancia_de.store(cancion, SeqCst);
        self.ganancia_nueva.store(true, SeqCst);
    }

    pub fn avisar_control(&self) {
        self.control.avisar();
    }

    /// Suelta la cadena de filtros que el hilo de audio ya no usa.
    fn recoger(&self) {
        soltar(&self.usada);
    }

    // ---------- desde el hilo de control ----------

    pub fn poner_cadena(&self, c: Box<Cadena>) {
        let antes = self.cadena.swap(Box::into_raw(c), SeqCst);
        if !antes.is_null() {
            // SAFETY: nadie la había cogido todavía
            drop(unsafe { Box::from_raw(antes) });
        }
        self.recoger();
    }
}

fn soltar(p: &AtomicPtr<Cadena>) {
    let p = p.swap(std::ptr::null_mut(), SeqCst);
    if !p.is_null() {
        // SAFETY: solo se guardan punteros de Box::into_raw, y el intercambio lo deja en un solo sitio
        drop(unsafe { Box::from_raw(p) });
    }
}

impl Drop for Nucleo {
    fn drop(&mut self) {
        soltar(&self.cadena);
        soltar(&self.usada);
    }
}
