//! Los dos hilos que hacen sonar una canción: el lector (abre, decodifica y llena el anillo) y el de audio (lo entrega a la
//! tarjeta). Los manda el hilo de control ([`crate::reproductor`]), que nunca espera a ninguno.
//!
//! Cada carga tiene su lector propio: si la anterior se ha quedado esperando a la red o a un disco dormido, no estorba a la
//! nueva; se le avisa de que ya no hace falta y acaba cuando puede.

use crate::bpm::{Estimador, Tempo};
use crate::decodificar::{abrir, Error, Lector};
use crate::dispositivo::{prioridad_audio, Corriente, Equipo, FalloSalida, FormatoSalida, Sistema};
use crate::ecualizador::Procesador;
use crate::evento::Evento;
use crate::formato::{a_flotante, ensanchar, Formato};
use crate::nucleo::{Nucleo, Servido};
use crate::origen::{Freno, Origen};
use crate::reproductor::{Cancion, Id};
use crate::sonoridad::{Medida, Medidor};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

/// Un cerrojo que no se envenena: si un hilo murió con él tomado, lo de dentro sigue valiendo.
pub(crate) fn tomar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn lineal(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// Lo que llega al hilo de control. Quien avisa no espera.
pub(crate) struct Buzon<T> {
    cola: Mutex<VecDeque<T>>,
    pub evento: Arc<Evento>,
}

impl<T> Buzon<T> {
    pub fn nuevo() -> windows::core::Result<Self> {
        Ok(Self { cola: Mutex::new(VecDeque::new()), evento: Arc::new(Evento::nuevo()?) })
    }
    pub fn echar(&self, v: T) {
        tomar(&self.cola).push_back(v);
        self.evento.avisar();
    }
    pub fn sacar(&self) -> Option<T> {
        tomar(&self.cola).pop_front()
    }
}

// ---------- el lector ----------

pub(crate) enum OrdenLector {
    /// Empieza a decodificar (tras una carga espera a saber desde dónde).
    Arrancar,
    Siguiente(Box<Preparada>),
    QuitarSiguiente,
    /// Normalización nueva para esa canción de la sesión.
    Ganancia(u32, f64),
}

/// La canción siguiente, ya abierta.
pub(crate) struct Preparada {
    pub version: u32,
    pub cancion: Cancion,
    pub lector: Box<dyn Lector>,
    /// Segundos de fundido con la que acaba (0: enlazada sin pausa).
    pub fundido: f64,
}

/// Lo que se midió de una canción que ha sonado entera.
pub(crate) struct Medido {
    /// Cuál de la sesión: no se avisa hasta que haya acabado de sonar.
    pub cancion: u32,
    pub id: Id,
    pub medida: Option<Medida>,
    pub tempo: Option<Tempo>,
}

/// Lo que comparten el control y el lector de una carga.
pub(crate) struct Sesion {
    pub freno: Freno,
    ordenes: Mutex<Vec<OrdenLector>>,
    hay_ordenes: AtomicBool,
    /// La petición de siguiente que vale ahora (las anteriores se descartan).
    pub version: AtomicU32,
    /// El último salto que ha recogido el lector: si tarda, es que está esperando a la red y hay que cortarla.
    pub salto_recogido: AtomicU32,
    /// Las que ha enlazado: el control las recoge cuando empiezan a sonar.
    pub enlazadas: Mutex<VecDeque<(Cancion, f64)>>,
    pub medidas: Mutex<Vec<Medido>>,
    /// Hubo que soltar la siguiente (un salto la cortó): hay que volver a prepararla.
    pub siguiente_perdida: AtomicBool,
    /// Por qué se acabó el sonido, si no fue por llegar al final.
    pub fallo: Mutex<Option<Error>>,
}

impl Default for Sesion {
    fn default() -> Self {
        Self {
            freno: Freno::default(),
            ordenes: Mutex::default(),
            hay_ordenes: AtomicBool::new(false),
            version: AtomicU32::new(0),
            salto_recogido: AtomicU32::new(0),
            enlazadas: Mutex::default(),
            medidas: Mutex::default(),
            siguiente_perdida: AtomicBool::new(false),
            fallo: Mutex::new(None),
        }
    }
}

impl Sesion {
    pub fn mandar(&self, nucleo: &Nucleo, o: OrdenLector) {
        tomar(&self.ordenes).push(o);
        self.hay_ordenes.store(true, SeqCst);
        nucleo.despertar_lector();
    }
}

/// Una canción cargada, lista para sonar.
pub(crate) struct Cargada {
    pub nucleo: Arc<Nucleo>,
    pub equipo: Arc<dyn Equipo>,
    pub duracion: f64,
    pub texto: String,
    pub nombre: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FalloCarga {
    Salida(FalloSalida, String),
    Cancion(Error),
}

impl std::fmt::Display for FalloCarga {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FalloCarga::Salida(s, n) if n.is_empty() => write!(f, "{s}"),
            FalloCarga::Salida(s, n) => match s {
                FalloSalida::EnUso => write!(f, "otro programa está usando «{n}» en exclusivo"),
                FalloSalida::ExclusivoProhibido => write!(f, "el modo exclusivo está desactivado para «{n}» en Windows"),
                s => write!(f, "«{n}»: {s}"),
            },
            FalloCarga::Cancion(e) => write!(f, "no se pudo abrir el archivo ({e})"),
        }
    }
}

pub(crate) struct Carga {
    pub cancion: Cancion,
    pub sistema: Arc<dyn Sistema>,
    /// Bit a bit, por este dispositivo (o el predeterminado).
    pub exclusivo: Option<Option<String>>,
    pub sesion: Arc<Sesion>,
    /// Los hilos de audio anteriores, que en exclusivo tienen que haber soltado la tarjeta antes de preguntarle nada.
    pub anteriores: Vec<JoinHandle<()>>,
    pub control: Arc<Evento>,
}

const PILA: usize = 512 * 1024;

/// Abre la canción en un hilo nuevo, avisa y se queda decodificando.
pub(crate) fn lanzar_lector(c: Carga, avisar: impl FnOnce(Result<Cargada, FalloCarga>) + Send + 'static) -> std::io::Result<()> {
    std::thread::Builder::new().name("lector de audio".into()).stack_size(PILA).spawn(move || {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
        crate::com::asegurar();
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        }
        let sesion = c.sesion.clone();
        let cancion = c.cancion.clone();
        match cargar(c) {
            Ok((cargada, lector)) => {
                let nucleo = cargada.nucleo.clone();
                nucleo.soy_el_lector();
                avisar(Ok(cargada));
                Lectura::nueva(nucleo, sesion, cancion, lector).bucle();
            }
            Err(e) => avisar(Err(e)),
        }
    })?;
    Ok(())
}

fn cargar(c: Carga) -> Result<(Cargada, Box<dyn Lector>), FalloCarga> {
    let exclusivo = c.exclusivo.is_some();
    if exclusivo {
        c.anteriores.into_iter().for_each(|h| drop(h.join()));
    }
    let id = c.exclusivo.as_ref().and_then(|d| d.as_deref());
    let equipo: Arc<dyn Equipo> = c.sistema.equipo(id).map_err(|e| FalloCarga::Salida(e, String::new()))?.into();
    let lector = abrir(&c.cancion.origen, &c.sesion.freno).map_err(FalloCarga::Cancion)?;
    let formato = lector.formato();
    let nombre = equipo.nombre();
    let mut texto = formato.texto();
    let salida = if exclusivo {
        let mut elegida = None;
        for f in FormatoSalida::exclusivos(&formato) {
            if equipo.admite_exclusivo(&f).map_err(|e| FalloCarga::Salida(e, nombre.clone()))? {
                elegida = Some(f);
                break;
            }
        }
        let f = elegida.ok_or_else(|| {
            FalloCarga::Salida(FalloSalida::Otro(format!("«{nombre}» no admite {texto} en exclusivo")), String::new())
        })?;
        if f.bits != formato.bits {
            texto += &format!(" en contenedor de {} bits", f.bits);
        }
        f
    } else {
        FormatoSalida::compartido(&formato)
    };
    let duracion = lector.duracion() as f64 / 1e7;
    let nucleo = Arc::new(Nucleo::nuevo(formato, salida, exclusivo, c.control));
    Ok((Cargada { nucleo, equipo, duracion, texto, nombre }, lector))
}

/// Abre la siguiente en un hilo aparte (puede tardar: la red, un disco dormido) y se la da al lector si vale para enlazarla:
/// el mismo formato, que la salida sigue abierta con el de la primera.
pub(crate) fn lanzar_preparar(nucleo: Arc<Nucleo>, sesion: Arc<Sesion>, freno: Arc<Freno>, cancion: Cancion, fundido: f64, version: u32) {
    let r = std::thread::Builder::new().name("preparar la siguiente".into()).stack_size(PILA).spawn(move || {
        crate::com::asegurar();
        let Ok(lector) = abrir(&cancion.origen, &freno) else { return };
        if lector.formato() != nucleo.formato || sesion.version.load(SeqCst) != version || nucleo.cerrado.load(SeqCst) {
            return;
        }
        // ya abierta, manda en ella la sesión: para cuando se prepare otra, esta puede ser la que suena
        sesion.freno.adoptar(&freno);
        let fundido = if nucleo.exclusivo { 0.0 } else { fundido };
        sesion.mandar(&nucleo, OrdenLector::Siguiente(Box::new(Preparada { version, cancion, lector, fundido })));
    });
    drop(r); // sin hilo, se cambiará de canción como siempre
}

/// Lo que se mide de una canción mientras suena entera.
struct Medidores {
    sonoridad: Medidor,
    tempo: Option<Estimador>,
}

impl Medidores {
    fn nuevos(f: &Formato, c: &Cancion) -> Self {
        Self { sonoridad: Medidor::nuevo(f.hz, f.canales), tempo: c.medir_tempo.then(|| Estimador::nuevo(f.hz, f.canales)) }
    }
    fn anadir(&mut self, m: &[f32]) {
        self.sonoridad.anadir(m);
        if let Some(t) = &mut self.tempo {
            t.anadir(m);
        }
    }
}

struct Fundido {
    largo: u64,
    pos: u64,
    escala: f32,
}

/// Tramas que se decodifican de una vez.
const TROZO: u64 = 4096;

struct Lectura {
    nucleo: Arc<Nucleo>,
    sesion: Arc<Sesion>,
    formato: Formato,
    /// La que se está decodificando, y su número en la sesión.
    cancion: Cancion,
    numero: u32,
    ganancia_db: f64,
    lector: Option<Box<dyn Lector>>,
    /// La anterior, mientras aún suena lo que quedó de ella en el anillo.
    previa: Option<(Cancion, f64)>,
    siguiente: Option<Box<Preparada>>,
    fundido: Option<Fundido>,
    medidores: Option<Medidores>,
    arrancado: bool,
    /// Se ha decodificado todo y no hay siguiente.
    agotado: bool,
    mezcla: Vec<f32>,
}

impl Lectura {
    fn nueva(nucleo: Arc<Nucleo>, sesion: Arc<Sesion>, cancion: Cancion, lector: Box<dyn Lector>) -> Self {
        let formato = nucleo.formato;
        let medidores = (!nucleo.exclusivo).then(|| Medidores::nuevos(&formato, &cancion));
        cancion.origen.enfocar();
        Self {
            nucleo,
            sesion,
            formato,
            ganancia_db: cancion.ganancia_db,
            cancion,
            numero: 0,
            lector: Some(lector),
            previa: None,
            siguiente: None,
            fundido: None,
            medidores,
            arrancado: false,
            agotado: false,
            mezcla: Vec::new(),
        }
    }

    fn bucle(mut self) {
        loop {
            if self.nucleo.cerrado.load(SeqCst) || self.sesion.freno.cancelado() {
                return;
            }
            self.ordenes();
            if self.nucleo.saltando() {
                self.saltar();
                continue;
            }
            if self.previa.is_some() && self.nucleo.cancion.load(SeqCst) == self.numero {
                self.previa = None; // ya no se puede volver a ella
            }
            let trama = self.nucleo.salida.trama() as u64;
            let lleno = self.nucleo.libre() < TROZO.min(self.formato.hz as u64 / 20) * trama;
            if !self.arrancado || self.agotado || lleno {
                let (n, s) = (self.nucleo.clone(), self.sesion.clone());
                self.nucleo.dormir_lector(lleno, || !s.hay_ordenes.load(SeqCst) && !n.saltando() && !n.cerrado.load(SeqCst));
                continue;
            }
            if let Err(e) = self.producir() {
                if self.nucleo.saltando() || self.nucleo.cerrado.load(SeqCst) {
                    continue; // la cortó un salto, o se está cerrando
                }
                *tomar(&self.sesion.fallo) = Some(e);
                self.medidores = None;
                self.acabar();
            }
        }
    }

    fn acabar(&mut self) {
        self.agotado = true;
        self.lector = None;
        self.nucleo.poner_fin();
    }

    fn ordenes(&mut self) {
        if !self.sesion.hay_ordenes.swap(false, SeqCst) {
            return;
        }
        let lista = std::mem::take(&mut *tomar(&self.sesion.ordenes));
        for o in lista {
            match o {
                OrdenLector::Arrancar => self.arrancado = true,
                OrdenLector::Ganancia(de, db) => {
                    if de == self.numero {
                        self.ganancia_db = db;
                    }
                    self.nucleo.poner_ganancia(de, lineal(db));
                }
                OrdenLector::Siguiente(p) => {
                    if p.version != self.sesion.version.load(SeqCst) {
                        continue;
                    }
                    self.quitar_siguiente();
                    // si la que suena ya está decodificada entera, aún se llega a enlazarla mientras quede algo en el anillo
                    let fallo = tomar(&self.sesion.fallo).is_some();
                    if self.agotado && !fallo && self.nucleo.quitar_fin() {
                        self.siguiente = Some(p);
                        self.agotado = false;
                        self.enlazar(false);
                    } else if !self.agotado {
                        self.siguiente = Some(p);
                    }
                }
                OrdenLector::QuitarSiguiente => self.quitar_siguiente(),
            }
        }
    }

    /// Descarta la siguiente. Si ya se estaba decodificando pero aún no suena, la retira del anillo.
    fn quitar_siguiente(&mut self) {
        self.siguiente = None;
        self.fundido = None;
        if self.volver_a_la_previa() {
            self.agotado = true;
            self.lector = None;
            self.nucleo.poner_fin();
        }
    }

    fn volver_a_la_previa(&mut self) -> bool {
        if self.previa.is_none() || !self.nucleo.retirar_marca() {
            return false;
        }
        if let Some((cancion, db)) = self.previa.take() {
            self.cancion = cancion;
            self.ganancia_db = db;
            self.numero -= 1;
        }
        tomar(&self.sesion.enlazadas).pop_back();
        self.medidores = None;
        true
    }

    /// Pasa a decodificar la siguiente. `fundida`: entró con fundido y ya suena igualada, así que su normalización va de golpe.
    fn enlazar(&mut self, fundida: bool) {
        let Some(p) = self.siguiente.take() else { return };
        let Preparada { cancion, lector, .. } = *p;
        let trama = self.formato.trama() as u64;
        // antes de que pueda empezar a sonar, que el control ya la tenga apuntada
        tomar(&self.sesion.enlazadas).push_back((cancion.clone(), lector.duracion() as f64 / 1e7));
        self.nucleo.marcar(lineal(cancion.ganancia_db), fundida, lector.posicion() / trama);
        cancion.origen.enfocar();
        // la que entró con fundido no ha sonado entera: no vale como medida
        self.medidores = (!self.nucleo.exclusivo && !fundida).then(|| Medidores::nuevos(&self.formato, &cancion));
        self.previa = Some((std::mem::replace(&mut self.cancion, cancion), self.ganancia_db));
        self.ganancia_db = self.cancion.ganancia_db;
        self.lector = Some(lector);
        self.numero += 1;
        self.fundido = None;
    }

    /// La canción ha llegado al final: si sonó entera desde el principio, se apunta lo medido.
    fn fin_de_cancion(&mut self) {
        let cortada = self.lector.as_ref().is_some_and(|l| l.cortado());
        if let Some(m) = self.medidores.take().filter(|m| !cortada && m.sonoridad.segundos() >= 5.0) {
            let s = &m.sonoridad;
            let medida = s.integrada().map(|lufs| Medida { lufs, pico: s.pico(), segundos: s.segundos() });
            let tempo = m.tempo.and_then(|t| t.estimar());
            tomar(&self.sesion.medidas).push(Medido { cancion: self.numero, id: self.cancion.id, medida, tempo });
        }
    }

    /// Decodifica un trozo y lo deja en el anillo.
    fn producir(&mut self) -> Result<(), Error> {
        if self.nucleo.exclusivo {
            return self.producir_exacto();
        }
        let Some(lector) = self.lector.as_mut() else {
            self.acabar();
            return Ok(());
        };
        let canales = self.formato.canales as usize;
        let trama = canales * 4;
        let mut tramas = TROZO;
        if let (None, Some(s)) = (&self.fundido, &self.siguiente) {
            let quedan = lector.largo().saturating_sub(lector.posicion()) / self.formato.trama() as u64;
            let fundido = (s.fundido * self.formato.hz as f64) as u64;
            if fundido > 0 && quedan > 0 {
                if quedan <= fundido {
                    let escala = lineal(s.cancion.ganancia_db - self.ganancia_db) as f32;
                    self.fundido = Some(Fundido { largo: quedan, pos: 0, escala });
                } else {
                    tramas = tramas.min(quedan - fundido); // que empiece justo donde toca
                }
            }
        }
        if let Some(f) = &self.fundido {
            tramas = tramas.min((f.largo - f.pos).max(1));
        }
        let sitio = self.nucleo.sitio(tramas as usize * trama);
        // SAFETY: el anillo está alineado y cualquier patrón de bits vale como f32
        let (_, muestras, _) = unsafe { sitio.align_to_mut::<f32>() };
        let n = leer(lector.as_mut(), &self.formato, muestras)?;
        if let Some(m) = &mut self.medidores {
            m.anadir(&muestras[..n]);
        }

        if let (Some(f), Some(s)) = (&mut self.fundido, &mut self.siguiente) {
            self.mezcla.resize(muestras.len(), 0.0);
            let entra = leer(s.lector.as_mut(), &self.formato, &mut self.mezcla);
            // Windows a veces da un corte de la red por el final del archivo, sin error
            let Ok(m) = entra.and_then(|m| if s.lector.cortado() { Err(Error::Cortado) } else { Ok(m) }) else {
                // no se puede leer: se descarta, y la que suena sigue sin fundido
                self.siguiente = None;
                self.fundido = None;
                self.nucleo.publicar(n * 4);
                return Ok(());
            };
            // la que acaba baja y la siguiente sube, con curvas de igual potencia: el volumen no se hunde a la mitad
            let total = n.max(m);
            muestras[n..total].fill(0.0);
            self.mezcla[m..total].fill(0.0);
            for (i, (a, b)) in muestras[..total].chunks_exact_mut(canales).zip(self.mezcla.chunks_exact(canales)).enumerate() {
                let t = ((f.pos + i as u64) as f64 / f.largo as f64).min(1.0) * std::f64::consts::FRAC_PI_2;
                let (sube, baja) = t.sin_cos();
                for (a, b) in a.iter_mut().zip(b) {
                    *a = (*a as f64 * baja + (*b * f.escala) as f64 * sube) as f32;
                }
            }
            f.pos += (total / canales) as u64;
            let acabado = n < muestras.len() || f.pos >= f.largo;
            self.nucleo.publicar(total * 4);
            if acabado {
                self.fin_de_cancion();
                self.enlazar(true);
            }
            return Ok(());
        }

        self.nucleo.publicar(n * 4);
        if n == 0 {
            self.pasar_a_la_siguiente();
        }
        Ok(())
    }

    fn pasar_a_la_siguiente(&mut self) {
        self.fin_de_cancion();
        // una siguiente con la conexión ya cortada no vale
        if self.siguiente.as_ref().is_some_and(|s| !s.lector.cortado()) {
            self.enlazar(false);
        } else {
            self.siguiente = None;
            self.acabar();
        }
    }

    /// Bit a bit: las muestras tal cual, alineadas al contenedor de la tarjeta. Solo se convierten las flotantes (de WAV).
    fn producir_exacto(&mut self) -> Result<(), Error> {
        let Some(lector) = self.lector.as_mut() else {
            self.acabar();
            return Ok(());
        };
        let salida = self.nucleo.salida;
        let (ancho, ancho_salida) = (self.formato.bits as usize / 8, salida.bits as usize / 8);
        let sitio = self.nucleo.sitio(TROZO as usize * salida.trama());
        let bloque = lector.rellenar()?;
        // tramas enteras: lo que sobre de una a medias (archivo dañado) se tira
        let bloque = &bloque[..bloque.len() / self.formato.trama() * self.formato.trama()];
        let n = match (self.formato.flotante, salida.flotante) {
            (false, false) => ensanchar(ancho, ancho_salida, bloque, sitio),
            (_, true) => {
                // SAFETY: el anillo está alineado y cualquier patrón de bits vale como f32
                let (_, muestras, _) = unsafe { sitio.align_to_mut::<f32>() };
                a_flotante(&self.formato, bloque, muestras)
            }
            (true, false) => a_24_bits(bloque, ancho_salida, sitio),
        };
        lector.consumir(n * ancho);
        self.nucleo.publicar(n * ancho_salida);
        if n == 0 {
            self.pasar_a_la_siguiente();
        }
        Ok(())
    }

    // ---------- saltos ----------

    /// Salto exacto a la muestra. El de Media Foundation no es de fiar (en FLAC cae lejos o vuelve al principio sin avisar):
    /// con él se decodifica y se tira hasta el punto pedido, hacia atrás reabriendo el archivo.
    fn saltar(&mut self) {
        let version = self.nucleo.salto_pedido.load(SeqCst);
        self.sesion.salto_recogido.store(version, SeqCst);
        let destino = self.nucleo.salto_a.load(SeqCst);
        self.nucleo.esperar_audio();
        if self.nucleo.cancion.load(SeqCst) != self.nucleo.salto_de.load(SeqCst) {
            self.nucleo.salto_hecho.store(version, SeqCst);
            return;
        }
        self.medidores = None; // con saltos no ha sonado entera: no vale como medida
        // el salto es en la que suena: si ya se iba por la siguiente, se vuelve
        let vuelta = self.volver_a_la_previa();
        if vuelta {
            self.lector = None;
        }
        // la siguiente en línea, si se cortó al esperar a la red, tampoco vale ya
        if vuelta || self.fundido.is_some() || self.siguiente.as_ref().is_some_and(|s| s.lector.cortado()) {
            self.siguiente = None;
            self.sesion.siguiente_perdida.store(true, SeqCst);
        }
        let numero = self.numero;
        tomar(&self.sesion.medidas).retain(|m| m.cancion != numero);

        // lo ya mezclado con la siguiente no vale para avanzar dentro del anillo
        let dentro = self.fundido.take().is_none() && !vuelta;
        if !self.nucleo.colocar(destino, dentro) {
            let r = self.colocar_lector(destino, version);
            if r.is_ok() {
                *tomar(&self.sesion.fallo) = None;
            }
            self.agotado = false;
            // si no se pudo reabrir, sigue desde donde estuviera; y si no hay ni eso, se acabó
            match (&self.lector, r) {
                (Some(l), _) => self.nucleo.poner_posicion(l.posicion() / self.formato.trama() as u64),
                (None, Err(e)) => {
                    let cerrando = self.nucleo.cerrado.load(SeqCst) || self.nucleo.salto_pedido.load(SeqCst) != version;
                    if !cerrando {
                        *tomar(&self.sesion.fallo) = Some(e);
                    }
                    self.acabar();
                }
                _ => self.acabar(),
            }
        }
        self.nucleo.salto_hecho.store(version, SeqCst);
        if self.sesion.siguiente_perdida.load(SeqCst) {
            self.nucleo.avisar_control(); // para que la prepare otra vez ya
        }
    }

    fn colocar_lector(&mut self, trama: u64, version: u32) -> Result<(), Error> {
        let bytes = self.formato.trama() as u64;
        // solo en archivos: en línea, un salto directo pediría trozos sueltos en vez de usar lo ya bajado
        let directo = matches!(self.cancion.origen, Origen::Archivo(_));
        if let (true, Some(l)) = (directo, self.lector.as_mut()) {
            if matches!(l.saltar(trama), Ok(true)) {
                return Ok(());
            }
        }
        if self.lector.as_ref().is_none_or(|l| l.cortado() || l.posicion() > trama * bytes) {
            let mut nuevo = abrir(&self.cancion.origen, &self.sesion.freno)?;
            if nuevo.formato() != self.formato {
                return Err(Error::Ilegible("el archivo ha cambiado".into()));
            }
            let hecho = directo && matches!(nuevo.saltar(trama), Ok(true));
            self.lector = Some(nuevo);
            if hecho {
                return Ok(());
            }
        }
        let Some(l) = self.lector.as_mut() else { return Err(Error::Cortado) };
        while l.posicion() < trama * bytes {
            // con otro salto más nuevo, este se deja a medias
            if self.nucleo.salto_pedido.load(SeqCst) != version || self.nucleo.cerrado.load(SeqCst) {
                break;
            }
            let n = l.rellenar()?.len();
            if n == 0 {
                break;
            }
            l.consumir(n.min((trama * bytes - l.posicion()) as usize));
        }
        Ok(())
    }
}

/// Lee hasta llenar `dst` (tramas enteras) o acabarse la canción.
fn leer(lector: &mut dyn Lector, f: &Formato, dst: &mut [f32]) -> Result<usize, Error> {
    let (canales, ancho) = (f.canales as usize, f.bits as usize / 8);
    let dst_len = dst.len() / canales * canales;
    let mut n = 0;
    while n < dst_len {
        let bloque = match lector.rellenar() {
            Ok(b) => b,
            // lo ya leído suena; el error saldrá otra vez en la próxima
            Err(_) if n > 0 => break,
            Err(e) => return Err(e),
        };
        let k = a_flotante(f, bloque, &mut dst[n..dst_len]) / canales * canales;
        if k == 0 {
            break;
        }
        lector.consumir(k * ancho);
        n += k;
    }
    Ok(n)
}

/// Coma flotante a 24 bits (en 3 bytes, o en 4 alineados a la izquierda): un WAV flotante en una tarjeta que solo acepta
/// enteros. Lo grabado con 24 bits o menos sale exacto.
fn a_24_bits(src: &[u8], ancho: usize, dst: &mut [u8]) -> usize {
    let n = (src.len() / 4).min(dst.len() / ancho);
    for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(ancho)).take(n) {
        let v = f32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64 * 8388608.0;
        let v = (v.round_ties_even().clamp(-8388608.0, 8388607.0) as i32) << 8;
        d.copy_from_slice(&v.to_le_bytes()[4 - ancho..]);
    }
    n
}

// ---------- el hilo de audio ----------

#[derive(Debug, PartialEq)]
pub(crate) enum Acabado {
    /// Llegó al final (o al fallo que diga la sesión).
    Fin,
    /// Se le mandó parar.
    Parado,
    Fallo(FalloSalida),
}

/// Lo que el control le dice al hilo de audio.
pub(crate) struct Mando {
    pub orden: Evento,
    pub parar: AtomicBool,
    pub pausa: AtomicBool,
    /// Volumen (bits de f32) y si está mudo, en un solo número.
    volumen: AtomicU64,
}

const SIN_VOLUMEN: u64 = u64::MAX;

impl Mando {
    pub fn nuevo() -> windows::core::Result<Self> {
        Ok(Self {
            orden: Evento::nuevo()?,
            parar: AtomicBool::new(false),
            pausa: AtomicBool::new(false),
            volumen: AtomicU64::new(SIN_VOLUMEN),
        })
    }
    pub fn volumen(&self, v: f32, mudo: bool) {
        self.volumen.store((v.to_bits() as u64) << 1 | mudo as u64, SeqCst);
        self.orden.avisar();
    }
    pub fn parar(&self) {
        self.parar.store(true, SeqCst);
        self.orden.avisar();
    }
    pub fn pausar(&self, si: bool) {
        self.pausa.store(si, SeqCst);
        self.orden.avisar();
    }
}

/// Abre la tarjeta y hace sonar la sesión. `abierta` avisa de si se pudo abrir y `acabado`, de por qué paró (ya con la tarjeta
/// suelta).
pub(crate) fn lanzar_audio(
    nucleo: Arc<Nucleo>,
    equipo: Arc<dyn Equipo>,
    ganancia: f64,
    mando: Arc<Mando>,
    anteriores: Vec<JoinHandle<()>>,
    abierta: impl FnOnce(Result<(), FalloSalida>) + Send + 'static,
    acabado: impl FnOnce(Acabado) + Send + 'static,
) -> std::io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name("audio".into()).stack_size(PILA).spawn(move || {
        crate::com::asegurar();
        anteriores.into_iter().for_each(|h| drop(h.join())); // de uno en uno: que suelten antes la tarjeta
        if mando.parar.load(SeqCst) {
            return acabado(Acabado::Parado);
        }
        let mut corriente = match equipo.abrir(&nucleo.salida, nucleo.exclusivo) {
            Ok(c) => c,
            Err(e) => return abierta(Err(e)),
        };
        abierta(Ok(()));
        let prioridad = prioridad_audio();
        let mut eq = (!nucleo.exclusivo).then(|| {
            let mut p = Procesador::nuevo(nucleo.salida.hz, nucleo.salida.canales);
            p.poner_ganancia(ganancia, true);
            p
        });
        let r = sonar(&nucleo, corriente.as_mut(), &mut eq, &mando);
        corriente.parar();
        drop(corriente);
        drop(prioridad);
        acabado(r.unwrap_or_else(Acabado::Fallo));
    })
}

fn sonar(
    nucleo: &Nucleo,
    c: &mut dyn Corriente,
    eq: &mut Option<Procesador>,
    mando: &Mando,
) -> Result<Acabado, FalloSalida> {
    let mut fin = false;
    // para empezar, tras un salto o si se quedó sin nada, no suena hasta tener un poco (si no, sonaría a trompicones)
    let mut hambre = true;
    // al lector le bastan unos milisegundos: mejor esperarlos aquí que arrancar la tarjeta con un búfer de silencio
    for _ in 0..40 {
        if nucleo.repuesto() || mando.parar.load(SeqCst) || mando.pausa.load(SeqCst) {
            break;
        }
        mando.orden.esperar(Some(Duration::from_millis(3)));
    }
    loop {
        if mando.parar.load(SeqCst) {
            return Ok(Acabado::Parado);
        }
        let v = mando.volumen.swap(SIN_VOLUMEN, SeqCst);
        if v != SIN_VOLUMEN {
            c.volumen(f32::from_bits((v >> 1) as u32), v & 1 != 0);
        }
        if mando.pausa.load(SeqCst) {
            // en pausa la tarjeta queda parada y este hilo, dormido del todo hasta la próxima orden
            c.parar();
            mando.orden.esperar(None);
            continue;
        }
        if fin {
            // lo último entregado aún está sonando
            if c.vacia()? {
                return Ok(Acabado::Fin);
            }
        } else {
            c.servir(&mut |dst| {
                if hambre && !nucleo.repuesto() {
                    return 0;
                }
                let (n, r) = nucleo.servir(eq, dst);
                hambre = matches!(r, Servido::Hambre | Servido::Silencio);
                fin = r == Servido::Fin;
                n
            })?;
        }
        c.arrancar()?;
        c.esperar(&mando.orden)?;
    }
}
