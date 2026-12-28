//! El reproductor: cola propia, aleatorio, repetición y radio automática, por la salida normal o bit a bit.
//!
//! La app le da órdenes (ninguna espera) y recibe [`Aviso`]s. Todo lo decide un solo hilo, el de control, que en pausa y
//! parado duerme sin límite de tiempo. De las canciones solo guarda su [`Id`]: los datos se los pide a la [`Biblioteca`]
//! cuando le hacen falta.

use crate::controles::{Boton, Controles, EstadoControles};
use crate::dispositivo::{FalloSalida, Sistema, Wasapi};
use crate::ecualizador::{Ajustes, Cadena};
use crate::evento::Evento;
use crate::nucleo::Nucleo;
use crate::origen::{Freno, Origen};
use crate::salida::{
    lanzar_audio, lanzar_lector, lanzar_preparar, lineal, tomar, Acabado, Buzon, Carga, Cargada, FalloCarga, Mando, OrdenLector, Sesion,
};
use crate::sonoridad::Medida;
use std::collections::VecDeque;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Con lo que la app distingue sus canciones.
pub type Id = u64;

/// Lo que hace falta saber de una canción para que suene.
#[derive(Clone)]
pub struct Cancion {
    pub id: Id,
    pub origen: Origen,
    pub titulo: String,
    pub artista: String,
    pub album: String,
    /// Segundos, si se saben.
    pub duracion: Option<f64>,
    /// Normalización de volumen (solo en la salida normal).
    pub ganancia_db: f64,
    /// ¿Calcular su tempo mientras suena?
    pub medir_tempo: bool,
    /// Las del mismo disco llevan el mismo número (para no fundir dos pistas seguidas de un álbum en directo).
    pub clave_album: u64,
    pub disco: u32,
    pub pista: u32,
    /// Qué decir mientras se abre («Descargando de OneDrive…»); None: «Cargando…».
    pub texto_carga: Option<String>,
}

/// Lo que el reproductor le pide a la app. Se llama desde el hilo de control (la portada, desde uno de fondo): sin esperar a
/// la interfaz.
pub trait Biblioteca: Send + Sync + 'static {
    fn cancion(&self, id: Id) -> Option<Cancion>;
    /// Más canciones parecidas cuando la lista se acaba (radio automática).
    fn radio(&self, _actual: Id, _contexto: &[Id]) -> Vec<Id> {
        Vec::new()
    }
    /// La imagen de la portada para los controles multimedia de Windows.
    fn portada(&self, _id: Id) -> Option<Vec<u8>> {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Repetir {
    #[default]
    No,
    Todo,
    Una,
}

/// Lo que se enseña del reproductor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Estado {
    pub actual: Option<Id>,
    pub contexto: String,
    pub contexto_nombre: String,
    pub sonando: bool,
    /// Abriendo la canción: qué decir.
    pub cargando: Option<String>,
    pub duracion: f64,
    pub volumen: f32,
    pub mudo: bool,
    pub aleatorio: bool,
    pub repetir: Repetir,
    pub radio_automatica: bool,
    pub parar_al_acabar: bool,
    pub exclusivo: bool,
    pub dispositivo_exclusivo: Option<String>,
    /// Hay canciones puestas a mano en la cola.
    pub hay_cola: bool,
    /// Se quita solo a los 5 segundos.
    pub error: Option<String>,
    /// Por dónde y cómo está sonando.
    pub salida: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Aviso {
    /// Algo de [`Estado`] ha cambiado.
    Estado,
    /// Ha cambiado la cola o lo que viene después.
    Cola,
    /// Una canción se ha abierto (o ha entrado enlazada con la anterior).
    Abierta(Id),
    /// Empieza a sonar una lista.
    ContextoEmpezado(String),
    /// Lo que se ha escuchado desde el último aviso, en segundos.
    Escuchado(Id, f64),
    /// Se ha escuchado lo bastante (30 s o la mitad) para contarla.
    Contada(Id),
    /// La duración de verdad, al abrirla.
    Duracion(Id, f64),
    /// Para enseñárselo al usuario (p. ej. por qué no se pudo usar la salida bit a bit).
    Nota(String),
    /// No se pudo reproducir: el motivo completo, para el registro.
    Fallo(Option<Id>, String),
    /// Una canción ha sonado entera por la salida normal: lo medido.
    Medida(Id, Medida),
    Tempo(Id, crate::bpm::Tempo),
}

enum Orden {
    Contexto { id: String, nombre: String, canciones: Vec<Id>, inicio: Option<usize>, sonar: bool },
    Sonar,
    Pausar,
    SonarOPausar,
    Siguiente,
    Anterior,
    Saltar(f64),
    SonarDesde(f64),
    Encolar(Vec<Id>, Option<usize>),
    MoverEnCola(usize, usize),
    QuitarDeCola(usize),
    VaciarCola,
    SonarProxima(Id),
    Cambiar(Box<dyn Fn(Id) -> Id + Send>),
    Volumen(f32),
    Mudo(bool),
    Aleatorio(bool),
    Repetir(Repetir),
    RadioAutomatica(bool),
    PararAlAcabar(bool),
    Fundido(f64, bool),
    Exclusivo(bool, Option<String>),
    Ecualizador(Box<Ajustes>),
    RefrescarGanancia,
    RefrescarControles,
    Ventana,
    Cerrar(mpsc::Sender<Estado>),
    // de los otros hilos
    Cargada(u32, Box<Result<Cargada, FalloCarga>>),
    AudioAbierto(u32, Result<(), FalloSalida>),
    AudioAcabado(u32, Acabado),
    SalidaCambiada,
}

/// Lo que se lee desde cualquier hilo sin pasar por el de control.
#[derive(Default)]
struct Vista {
    estado: Estado,
    cola: Vec<Id>,
    proximas: Vec<Id>,
    siguiente: Option<Id>,
    nucleo: Option<Arc<Nucleo>>,
    /// Cargando o sin abrir: la posición es esta.
    fija: Option<f64>,
}

/// El reproductor. Al soltarlo se para y se cierra.
pub struct Reproductor {
    buzon: Arc<Buzon<Orden>>,
    vista: Arc<Mutex<Vista>>,
    controles: Arc<Mutex<Option<Controles>>>,
    cerrado: std::sync::atomic::AtomicBool,
}

impl Reproductor {
    pub fn nuevo(biblioteca: Arc<dyn Biblioteca>, avisar: impl Fn(Aviso) + Send + 'static) -> std::io::Result<Self> {
        Self::con_sistema(biblioteca, Arc::new(Wasapi), avisar)
    }

    /// Con otra salida de audio que la de Windows (pruebas).
    pub fn con_sistema(
        biblioteca: Arc<dyn Biblioteca>,
        sistema: Arc<dyn Sistema>,
        avisar: impl Fn(Aviso) + Send + 'static,
    ) -> std::io::Result<Self> {
        let buzon = Arc::new(Buzon::nuevo()?);
        let estado = Estado { volumen: 0.7, radio_automatica: true, salida: NORMAL.into(), ..Default::default() };
        let vista = Arc::new(Mutex::new(Vista { estado: estado.clone(), ..Default::default() }));
        let controles = Arc::new(Mutex::new(None));
        let (b, v, c) = (buzon.clone(), vista.clone(), controles.clone());
        std::thread::Builder::new().name("reproductor".into()).stack_size(512 * 1024).spawn(move || {
            crate::com::asegurar();
            Motor::nuevo(b, v, c, biblioteca, sistema, Box::new(avisar), estado).bucle();
        })?;
        Ok(Self { buzon, vista, controles, cerrado: Default::default() })
    }

    /// Suena una lista desde esa canción (None: la primera, o una al azar con el aleatorio puesto).
    pub fn sonar_lista(&self, id: &str, nombre: &str, canciones: Vec<Id>, inicio: Option<usize>) {
        self.buzon.echar(Orden::Contexto { id: id.into(), nombre: nombre.into(), canciones, inicio, sonar: true });
    }
    /// Deja una canción preparada, sin abrirla ni sonar, para retomar la sesión.
    pub fn preparar_lista(&self, id: &str, nombre: &str, canciones: Vec<Id>, inicio: Option<usize>) {
        self.buzon.echar(Orden::Contexto { id: id.into(), nombre: nombre.into(), canciones, inicio, sonar: false });
    }
    pub fn sonar(&self) {
        self.buzon.echar(Orden::Sonar);
    }
    pub fn pausar(&self) {
        self.buzon.echar(Orden::Pausar);
    }
    pub fn sonar_o_pausar(&self) {
        self.buzon.echar(Orden::SonarOPausar);
    }
    pub fn siguiente(&self) {
        self.buzon.echar(Orden::Siguiente);
    }
    /// La anterior, o al principio si ya van más de 3 segundos.
    pub fn anterior(&self) {
        self.buzon.echar(Orden::Anterior);
    }
    pub fn saltar(&self, segundos: f64) {
        self.buzon.echar(Orden::Saltar(segundos));
    }
    /// Salta a ese punto y suena, esté en pausa o sin abrir todavía.
    pub fn sonar_desde(&self, segundos: f64) {
        self.buzon.echar(Orden::SonarDesde(segundos));
    }
    /// Al final de la cola.
    pub fn encolar(&self, canciones: Vec<Id>) {
        self.buzon.echar(Orden::Encolar(canciones, None));
    }
    /// En la cola, justo antes de esa posición (0: sonarán a continuación).
    pub fn encolar_en(&self, canciones: Vec<Id>, posicion: usize) {
        self.buzon.echar(Orden::Encolar(canciones, Some(posicion)));
    }
    pub fn mover_en_cola(&self, de: usize, a: usize) {
        self.buzon.echar(Orden::MoverEnCola(de, a));
    }
    pub fn quitar_de_cola(&self, posicion: usize) {
        self.buzon.echar(Orden::QuitarDeCola(posicion));
    }
    pub fn vaciar_cola(&self) {
        self.buzon.echar(Orden::VaciarCola);
    }
    /// Pasa a una de la cola o de lo que viene después.
    pub fn sonar_proxima(&self, id: Id) {
        self.buzon.echar(Orden::SonarProxima(id));
    }
    /// Cambia los identificadores (tras recargar la biblioteca), sin que se note en lo que suena.
    pub fn cambiar_ids(&self, nuevo: impl Fn(Id) -> Id + Send + 'static) {
        self.buzon.echar(Orden::Cambiar(Box::new(nuevo)));
    }
    /// De 0 a 1. En la salida normal, el de esta sesión de Windows; en bit a bit, el de la tarjeta (no toca las muestras).
    pub fn poner_volumen(&self, v: f32) {
        self.buzon.echar(Orden::Volumen(v));
    }
    pub fn poner_mudo(&self, si: bool) {
        self.buzon.echar(Orden::Mudo(si));
    }
    pub fn poner_aleatorio(&self, si: bool) {
        self.buzon.echar(Orden::Aleatorio(si));
    }
    pub fn poner_repetir(&self, r: Repetir) {
        self.buzon.echar(Orden::Repetir(r));
    }
    pub fn poner_radio_automatica(&self, si: bool) {
        self.buzon.echar(Orden::RadioAutomatica(si));
    }
    pub fn poner_parar_al_acabar(&self, si: bool) {
        self.buzon.echar(Orden::PararAlAcabar(si));
    }
    /// Segundos de fundido entre canciones (0: enlazadas sin pausa), y si también entre pistas seguidas de un mismo disco.
    pub fn poner_fundido(&self, segundos: f64, en_albumes: bool) {
        self.buzon.echar(Orden::Fundido(segundos, en_albumes));
    }
    /// Salida bit a bit (WASAPI exclusivo), por ese dispositivo o el predeterminado.
    pub fn poner_exclusivo(&self, si: bool, dispositivo: Option<String>) {
        self.buzon.echar(Orden::Exclusivo(si, dispositivo));
    }
    pub fn poner_ecualizador(&self, a: &Ajustes) {
        self.buzon.echar(Orden::Ecualizador(Box::new(*a)));
    }
    /// La normalización cambió (se vuelve a pedir a la biblioteca): la que suena pasa a la nueva en unos milisegundos.
    pub fn refrescar_ganancia(&self) {
        self.buzon.echar(Orden::RefrescarGanancia);
    }
    /// Cambiaron los datos o la portada de la que suena.
    pub fn refrescar_controles(&self) {
        self.buzon.echar(Orden::RefrescarControles);
    }
    /// Engancha los controles multimedia de Windows a la ventana principal (su HWND). Desde el hilo de la interfaz.
    pub fn enganchar_ventana(&self, ventana: isize) -> bool {
        let b = self.buzon.clone();
        let c = Controles::nuevos(ventana, move |boton| {
            b.echar(match boton {
                Boton::Sonar => Orden::Sonar,
                Boton::Pausar | Boton::Parar => Orden::Pausar,
                Boton::Siguiente => Orden::Siguiente,
                Boton::Anterior => Orden::Anterior,
            })
        });
        let hay = c.is_some();
        *tomar(&self.controles) = c;
        self.buzon.echar(Orden::Ventana);
        hay
    }

    pub fn estado(&self) -> Estado {
        tomar(&self.vista).estado.clone()
    }
    /// Por dónde va, en segundos. Barato: para llamarlo al pintar.
    pub fn posicion(&self) -> f64 {
        let v = tomar(&self.vista);
        v.fija.or_else(|| v.nucleo.as_ref().map(|n| n.posicion())).unwrap_or(0.0)
    }
    /// Las puestas a mano en la cola.
    pub fn cola(&self) -> Vec<Id> {
        tomar(&self.vista).cola.clone()
    }
    /// Las que vienen después en la lista (50 como mucho).
    pub fn proximas(&self) -> Vec<Id> {
        tomar(&self.vista).proximas.clone()
    }
    /// La que sonará al acabar la actual, si ya se sabe.
    pub fn la_siguiente(&self) -> Option<Id> {
        tomar(&self.vista).siguiente
    }
}

impl Reproductor {
    /// Lo cierra y da cómo quedó, con todo lo que se le había pedido ya hecho (para guardarlo). Vale aunque alguien más lo tenga;
    /// desde entonces no hace caso a nada. Solo la primera vez da algo.
    pub fn cerrar(&self) -> Option<Estado> {
        self.apagar()
    }

    fn apagar(&self) -> Option<Estado> {
        if self.cerrado.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        self.buzon.echar(Orden::Cerrar(tx));
        // con límite: un controlador de audio atascado no puede impedir que se cierre el programa
        rx.recv_timeout(Duration::from_secs(3)).ok()
    }
}

impl Drop for Reproductor {
    fn drop(&mut self) {
        self.apagar();
    }
}

// ---------- el hilo de control ----------

const NORMAL: &str = "Salida normal de Windows";
const EXCLUSIVA: &str = "Bit a bit (se aplicará al reproducir)";
const CONTAR_TRAS: f64 = 30.0;
/// Segundos antes del final en los que se abre la siguiente (margen para la nube o discos lentos).
const PREPARAR_ANTES: f64 = 12.0;
const LATIDO: Duration = Duration::from_secs(1);

/// La carga en curso.
struct Cargando {
    numero: u32,
    sesion: Arc<Sesion>,
    exclusivo: bool,
    /// No se pudo en exclusivo: el motivo ya está dicho en [`Estado::salida`].
    de_respaldo: bool,
    /// Si debe empezar a sonar al terminar (play o pausa durante la carga).
    sonar: bool,
    en: Option<f64>,
}

/// La canción abierta.
struct Abierta {
    sesion: Arc<Sesion>,
    c: Cargada,
    /// Las canciones por las que ya se sabe que ha pasado el sonido.
    vista: u32,
}

struct Audio {
    numero: u32,
    mando: Arc<Mando>,
    hilo: JoinHandle<()>,
}

/// Lo que hay que hacer dentro de un rato.
#[derive(Default)]
struct Plazos {
    latido: Option<Instant>,
    error: Option<Instant>,
    dispositivo: Option<Instant>,
    pasar: Option<Instant>,
    salto: Option<Instant>,
}

impl Plazos {
    fn proximo(&self) -> Option<Instant> {
        [self.latido, self.error, self.dispositivo, self.pasar, self.salto].into_iter().flatten().min()
    }
}

fn vencido(p: &mut Option<Instant>, ahora: Instant) -> bool {
    let si = p.is_some_and(|t| t <= ahora);
    if si {
        *p = None;
    }
    si
}

fn dentro_de(ms: u64) -> Option<Instant> {
    Some(Instant::now() + Duration::from_millis(ms))
}

fn cerrar_nucleo(r: Result<Cargada, FalloCarga>) {
    if let Ok(c) = r {
        c.nucleo.cerrado.store(true, SeqCst);
        c.nucleo.despertar_lector();
    }
}

struct Motor {
    buzon: Arc<Buzon<Orden>>,
    vista: Arc<Mutex<Vista>>,
    controles: Arc<Mutex<Option<Controles>>>,
    biblioteca: Arc<dyn Biblioteca>,
    sistema: Arc<dyn Sistema>,
    avisar: Box<dyn Fn(Aviso) + Send>,
    vigilancia: Option<Box<dyn Send>>,
    plazos: Plazos,

    e: Estado,
    /// Lo último que se publicó.
    publicado: Estado,
    actual: Option<Cancion>,
    contexto: Vec<Id>,
    /// El orden en que suenan, si no es el de la lista.
    orden: Option<Vec<u32>>,
    pos: usize,
    cola: VecDeque<Id>,
    azar: u64,

    /// Cambia con cada carga y cada enlace.
    version: u32,
    cargando: Option<Cargando>,
    abierta: Option<Abierta>,
    audio: Option<Audio>,
    /// Hilos de audio que ya se mandaron parar.
    viejos: Vec<JoinHandle<()>>,
    numero_audio: u32,
    /// Lo último que se pidió: sonar o no (abrir el dispositivo tarda).
    quiere: bool,
    /// Hay una canción elegida, pero aún sin abrir (sesión retomada).
    sin_abrir: bool,
    posicion_fija: f64,
    ultima_nota: Option<String>,
    fallos: u32,
    preparada: Option<Id>,
    freno_siguiente: Arc<Freno>,

    fundido: f64,
    fundir_albumes: bool,
    eq: Ajustes,

    reloj: Instant,
    escuchado: f64,
    contada: bool,
}

impl Motor {
    fn nuevo(
        buzon: Arc<Buzon<Orden>>,
        vista: Arc<Mutex<Vista>>,
        controles: Arc<Mutex<Option<Controles>>>,
        biblioteca: Arc<dyn Biblioteca>,
        sistema: Arc<dyn Sistema>,
        avisar: Box<dyn Fn(Aviso) + Send>,
        estado: Estado,
    ) -> Self {
        let semilla = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
        Self {
            buzon,
            vista,
            controles,
            biblioteca,
            sistema,
            avisar,
            vigilancia: None,
            plazos: Plazos::default(),
            publicado: estado.clone(),
            e: estado,
            actual: None,
            contexto: Vec::new(),
            orden: None,
            pos: 0,
            cola: VecDeque::new(),
            azar: semilla | 1,
            version: 0,
            cargando: None,
            abierta: None,
            audio: None,
            viejos: Vec::new(),
            numero_audio: 0,
            quiere: false,
            sin_abrir: false,
            posicion_fija: 0.0,
            ultima_nota: None,
            fallos: 0,
            preparada: None,
            freno_siguiente: Arc::default(),
            fundido: 0.0,
            fundir_albumes: true,
            eq: Ajustes::default(),
            reloj: Instant::now(),
            escuchado: 0.0,
            contada: false,
        }
    }

    fn bucle(mut self) {
        let evento: Arc<Evento> = self.buzon.evento.clone();
        loop {
            while let Some(o) = self.buzon.sacar() {
                if let Orden::Cerrar(hecho) = o {
                    let estado = self.e.clone();
                    self.vigilancia = None;
                    self.cerrar_sesion();
                    if let Some(a) = self.audio.take() {
                        self.viejos.push(a.hilo);
                    }
                    self.viejos.drain(..).for_each(|h| drop(h.join()));
                    *tomar(&self.controles) = None;
                    // una carga que acabara justo ahora: que su lector no se quede esperando
                    while let Some(o) = self.buzon.sacar() {
                        self.descartar(o);
                    }
                    let _ = hecho.send(estado);
                    return;
                }
                self.hacer(o);
            }
            self.mirar_sesion();
            self.vencer();
            self.publicar();
            let limite = self.plazos.proximo().map(|t| t.saturating_duration_since(Instant::now()));
            evento.esperar(limite);
        }
    }

    fn descartar(&self, o: Orden) {
        if let Orden::Cargada(_, r) = o {
            cerrar_nucleo(*r);
        }
    }

    // ---------- avisos ----------

    fn aviso(&self, a: Aviso) {
        (self.avisar)(a);
    }

    fn publicar(&mut self) {
        if self.e == self.publicado {
            return;
        }
        self.publicado = self.e.clone();
        tomar(&self.vista).estado = self.e.clone();
        self.aviso(Aviso::Estado);
    }

    fn poner_fija(&mut self, p: Option<f64>) {
        self.posicion_fija = p.unwrap_or(0.0);
        tomar(&self.vista).fija = p;
    }

    fn posicion(&self) -> f64 {
        match &self.abierta {
            Some(a) if self.cargando.is_none() && !self.sin_abrir => a.c.nucleo.posicion(),
            _ => self.posicion_fija,
        }
    }

    fn nota(&mut self, texto: String) {
        if self.ultima_nota.as_ref() != Some(&texto) {
            self.ultima_nota = Some(texto.clone());
            self.aviso(Aviso::Nota(texto));
        }
    }

    fn sonando(&mut self, si: bool) {
        if self.e.sonando == si {
            return;
        }
        self.contar();
        self.e.sonando = si;
        self.reloj = Instant::now();
        self.plazos.latido = if si { dentro_de(0) } else { None };
        self.estado_controles(if si { EstadoControles::Sonando } else { EstadoControles::Pausa });
    }

    fn estado_controles(&self, e: EstadoControles) {
        if let Some(c) = &*tomar(&self.controles) {
            c.estado(e);
        }
    }

    /// Título y portada en el recuadro de Windows. La portada se lee aparte, que puede tardar.
    fn cancion_en_controles(&self) {
        let Some(c) = self.actual.clone() else { return };
        if tomar(&self.controles).is_none() {
            return;
        }
        let (biblioteca, controles, vista) = (self.biblioteca.clone(), self.controles.clone(), self.vista.clone());
        let r = std::thread::Builder::new().name("portada".into()).stack_size(512 * 1024).spawn(move || {
            crate::com::asegurar();
            let portada = biblioteca.portada(c.id);
            if tomar(&vista).estado.actual != Some(c.id) {
                return;
            }
            if let Some(k) = &*tomar(&controles) {
                k.cancion(&c.titulo, &c.artista, &c.album, portada.as_deref());
            }
        });
        drop(r);
    }

    // ---------- órdenes ----------

    fn hacer(&mut self, o: Orden) {
        match o {
            Orden::Contexto { id, nombre, canciones, inicio, sonar } => {
                if canciones.is_empty() {
                    return;
                }
                self.poner_contexto(id, nombre, canciones, inicio);
                if sonar {
                    self.cargar_de_la_lista(true);
                    self.aviso(Aviso::ContextoEmpezado(self.e.contexto.clone()));
                } else {
                    self.dejar_preparada();
                }
            }
            Orden::Sonar => self.sonar(),
            Orden::Pausar => self.pausar(),
            Orden::SonarOPausar => {
                if self.e.sonando {
                    self.pausar()
                } else {
                    self.sonar()
                }
            }
            Orden::Siguiente => self.avanzar(),
            Orden::Anterior => self.anterior(),
            Orden::Saltar(s) => self.saltar(s),
            Orden::SonarDesde(s) => self.sonar_desde(s),
            Orden::Encolar(ids, en) => self.encolar(ids, en),
            Orden::MoverEnCola(de, a) => {
                if let Some(id) = self.cola.remove(de) {
                    // lo de detrás se ha corrido un puesto
                    let a = if a > de { a - 1 } else { a };
                    self.cola.insert(a.min(self.cola.len()), id);
                    self.actualizar_proximas();
                }
            }
            Orden::QuitarDeCola(i) => {
                if self.cola.remove(i).is_some() {
                    self.actualizar_proximas();
                }
            }
            Orden::VaciarCola => {
                self.cola.clear();
                self.actualizar_proximas();
            }
            Orden::SonarProxima(id) => self.sonar_proxima(id),
            Orden::Cambiar(f) => self.cambiar_ids(f),
            Orden::Volumen(v) => {
                self.e.volumen = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
                self.aplicar_volumen();
            }
            Orden::Mudo(si) => {
                self.e.mudo = si;
                self.aplicar_volumen();
            }
            Orden::Aleatorio(si) => {
                if self.e.aleatorio != si {
                    self.e.aleatorio = si;
                    if !self.contexto.is_empty() {
                        let actual = self.indice(self.pos);
                        self.ordenar(actual);
                        self.actualizar_proximas();
                    }
                }
            }
            Orden::Repetir(r) => {
                self.e.repetir = r;
                self.actualizar_proximas();
            }
            Orden::RadioAutomatica(si) => self.e.radio_automatica = si,
            Orden::PararAlAcabar(si) => {
                self.e.parar_al_acabar = si;
                self.comprobar_preparada();
            }
            Orden::Fundido(s, albumes) => {
                self.fundido = if s.is_finite() { s.max(0.0) } else { 0.0 };
                self.fundir_albumes = albumes;
            }
            Orden::Exclusivo(si, dispositivo) => {
                let cambia = si != self.e.exclusivo || (si && dispositivo != self.e.dispositivo_exclusivo);
                self.e.exclusivo = si;
                self.e.dispositivo_exclusivo = dispositivo;
                if cambia {
                    self.cambiar_de_salida();
                }
            }
            Orden::Ecualizador(a) => {
                if self.eq != *a {
                    self.eq = *a;
                    self.aplicar_ecualizador();
                }
            }
            Orden::RefrescarGanancia => self.refrescar_ganancia(),
            Orden::RefrescarControles | Orden::Ventana => {
                if let Some(c) = self.e.actual.and_then(|id| self.biblioteca.cancion(id)) {
                    self.actual = Some(c);
                }
                self.cancion_en_controles();
                if self.e.sonando {
                    self.estado_controles(EstadoControles::Sonando);
                }
            }
            Orden::Cargada(n, r) => self.cargada(n, *r),
            Orden::AudioAbierto(n, r) => self.audio_abierto(n, r),
            Orden::AudioAcabado(n, r) => self.audio_acabado(n, r),
            // varios avisos seguidos al conectar unos cascos: se espera a que se asiente
            Orden::SalidaCambiada => self.plazos.dispositivo = dentro_de(600),
            Orden::Cerrar(_) => {}
        }
    }

    fn sonar(&mut self) {
        if self.actual.is_none() {
            return;
        }
        if let Some(c) = &mut self.cargando {
            c.sonar = true;
        } else if self.sin_abrir || self.abierta.is_none() {
            let en = if self.sin_abrir { None } else { Some(self.posicion()) };
            self.cargar_actual(true, en);
        } else {
            self.sonar_salida();
        }
    }

    fn pausar(&mut self) {
        if let Some(c) = &mut self.cargando {
            c.sonar = false;
        }
        self.plazos.pasar = None;
        self.quiere = false;
        let Some(a) = &self.audio else { return };
        let exclusiva = self.abierta.as_ref().is_some_and(|x| x.c.nucleo.exclusivo);
        if exclusiva {
            // suelta el dispositivo para que el resto de programas vuelvan a sonar
            self.soltar_audio();
        } else {
            a.mando.pausar(true);
        }
        self.sonando(false);
    }

    fn anterior(&mut self) {
        if self.posicion() > 3.0 || self.contexto.is_empty() {
            return self.saltar(0.0);
        }
        if self.pos > 0 {
            self.pos -= 1;
        } else if self.e.repetir == Repetir::Todo {
            self.pos = self.contexto.len() - 1;
        } else {
            return self.saltar(0.0);
        }
        self.cargar_de_la_lista(true);
    }

    fn sonar_desde(&mut self, s: f64) {
        if self.actual.is_none() {
            return;
        }
        let s = if s.is_finite() { s.max(0.0) } else { 0.0 };
        if self.cargando.is_some() || self.sin_abrir || self.abierta.is_none() {
            return self.cargar_actual(true, Some(s));
        }
        self.saltar(s);
        if !self.e.sonando {
            self.sonar_salida();
        }
    }

    fn saltar(&mut self, s: f64) {
        if self.sin_abrir {
            return;
        }
        let s = if s.is_finite() { s.max(0.0) } else { 0.0 };
        if let Some(c) = &mut self.cargando {
            c.en = Some(s);
            self.poner_fija(Some(s));
            return;
        }
        let Some(a) = &self.abierta else { return };
        let s = if a.c.duracion > 0.0 { s.min(a.c.duracion - 0.25).max(0.0) } else { s };
        let n = &a.c.nucleo;
        n.salto_de.store(a.vista, SeqCst);
        n.salto_a.store((s * n.formato.hz as f64) as u64, SeqCst);
        n.salto_pedido.fetch_add(1, SeqCst);
        n.despertar_lector();
        self.plazos.salto = dentro_de(50);
    }

    fn encolar(&mut self, ids: Vec<Id>, en: Option<usize>) {
        if ids.is_empty() {
            return;
        }
        if self.actual.is_none() {
            return self.hacer(Orden::Contexto { id: "queue".into(), nombre: "Cola".into(), canciones: ids, inicio: Some(0), sonar: true });
        }
        let en = en.unwrap_or(usize::MAX).min(self.cola.len());
        let detras = self.cola.split_off(en);
        self.cola.extend(ids);
        self.cola.extend(detras);
        self.actualizar_proximas();
    }

    fn sonar_proxima(&mut self, id: Id) {
        if let Some(i) = self.cola.iter().position(|&x| x == id) {
            self.cola.drain(..=i);
            return self.cargar(id, true, None);
        }
        // en el orden en que se enseñan: lo que queda y, con «repetir todo», también lo de antes
        let antes = if self.e.repetir == Repetir::Todo { self.pos } else { 0 };
        let mut sitios = (self.pos + 1..self.contexto.len()).chain(0..antes);
        if let Some(p) = sitios.find(|&p| self.contexto[self.indice(p)] == id) {
            self.pos = p;
            self.cargar(id, true, None);
        }
    }

    fn cambiar_ids(&mut self, f: Box<dyn Fn(Id) -> Id + Send>) {
        self.contexto.iter_mut().for_each(|id| *id = f(*id));
        self.cola.iter_mut().for_each(|id| *id = f(*id));
        if let Some(c) = &mut self.actual {
            c.id = f(c.id);
            self.e.actual = Some(c.id);
        }
        if let Some(a) = &self.abierta {
            tomar(&a.sesion.enlazadas).iter_mut().for_each(|(c, _)| c.id = f(c.id));
            tomar(&a.sesion.medidas).iter_mut().for_each(|m| m.id = f(m.id));
        }
        if self.preparada.is_some() {
            // la que está abierta lleva el identificador de antes: se vuelve a preparar
            self.descartar_preparada();
        }
        self.actualizar_proximas();
    }

    // ---------- la lista ----------

    fn al_azar(&mut self, n: usize) -> usize {
        // xorshift: de sobra para barajar canciones
        self.azar ^= self.azar << 13;
        self.azar ^= self.azar >> 7;
        self.azar ^= self.azar << 17;
        ((self.azar >> 32) * n.max(1) as u64 >> 32) as usize
    }

    /// Qué canción de la lista suena en el puesto `p`.
    fn indice(&self, p: usize) -> usize {
        self.orden.as_ref().map_or(p, |o| o.get(p).map_or(0, |&i| i as usize)).min(self.contexto.len().saturating_sub(1))
    }

    fn poner_contexto(&mut self, id: String, nombre: String, canciones: Vec<Id>, inicio: Option<usize>) {
        self.e.contexto = id;
        self.e.contexto_nombre = nombre;
        self.contexto = canciones;
        let n = self.contexto.len();
        let inicio = match inicio.filter(|&i| i < n) {
            Some(i) => i,
            None if self.e.aleatorio => self.al_azar(n),
            None => 0,
        };
        self.ordenar(inicio);
    }

    fn ordenar(&mut self, actual: usize) {
        if !self.e.aleatorio {
            self.orden = None;
            self.pos = actual;
            return;
        }
        let mut o: Vec<u32> = (0..self.contexto.len() as u32).collect();
        o.swap(0, actual);
        for i in (2..o.len()).rev() {
            let j = 1 + self.al_azar(i);
            o.swap(i, j);
        }
        self.orden = Some(o);
        self.pos = 0;
    }

    fn avanzar(&mut self) {
        if let Some(id) = self.cola.pop_front() {
            return self.cargar(id, true, None);
        }
        if self.contexto.is_empty() {
            return;
        }
        if self.pos + 1 < self.contexto.len() {
            self.pos += 1;
            return self.cargar_de_la_lista(true);
        }
        // fin de la lista
        if let (Repetir::No, true, Some(actual)) = (self.e.repetir, self.e.radio_automatica, self.e.actual) {
            let mas = self.biblioteca.radio(actual, &self.contexto);
            if !mas.is_empty() {
                let desde = self.contexto.len() as u32;
                if let Some(o) = &mut self.orden {
                    o.extend(desde..desde + mas.len() as u32);
                }
                self.contexto.extend(mas);
                if !self.e.contexto_nombre.starts_with("Radio") {
                    self.e.contexto_nombre = format!("Radio · {}", self.e.contexto_nombre);
                }
                self.pos += 1;
                return self.cargar_de_la_lista(true);
            }
        }
        // vuelve al principio; solo sigue sonando con «repetir todo»
        if self.e.aleatorio {
            let i = self.al_azar(self.contexto.len());
            self.ordenar(i);
        } else {
            self.pos = 0;
        }
        self.cargar_de_la_lista(self.e.repetir == Repetir::Todo);
    }

    /// La que sonaría al acabar la actual, sin tocar nada; None si no se sabe de antemano.
    fn mirar_siguiente(&self) -> Option<Id> {
        let actual = self.e.actual?;
        if self.e.parar_al_acabar {
            return None;
        }
        if self.e.repetir == Repetir::Una {
            return Some(actual);
        }
        if let Some(&id) = self.cola.front() {
            return Some(id);
        }
        if self.pos + 1 < self.contexto.len() {
            return Some(self.contexto[self.indice(self.pos + 1)]);
        }
        (self.e.repetir == Repetir::Todo && !self.e.aleatorio).then(|| self.contexto.first().copied()).flatten()
    }

    fn actualizar_proximas(&mut self) {
        self.e.hay_cola = !self.cola.is_empty();
        let antes = if self.e.repetir == Repetir::Todo && !self.e.aleatorio { self.pos } else { 0 };
        let proximas: Vec<Id> =
            (self.pos + 1..self.contexto.len()).chain(0..antes).take(50).map(|p| self.contexto[self.indice(p)]).collect();
        let siguiente = self.mirar_siguiente();
        let cambia = {
            let mut v = tomar(&self.vista);
            let cambia = v.proximas != proximas || v.siguiente != siguiente || !v.cola.iter().eq(self.cola.iter());
            if cambia {
                v.proximas = proximas;
                v.siguiente = siguiente;
                v.cola = self.cola.iter().copied().collect();
            }
            cambia
        };
        if cambia {
            self.aviso(Aviso::Cola);
        }
        self.comprobar_preparada();
    }

    // ---------- cargar ----------

    fn cargar_de_la_lista(&mut self, sonar: bool) {
        let id = self.contexto[self.indice(self.pos)];
        self.cargar(id, sonar, None);
    }

    fn cargar_actual(&mut self, sonar: bool, en: Option<f64>) {
        if let Some(id) = self.e.actual {
            self.cargar(id, sonar, en);
        }
    }

    fn poner_actual(&mut self, c: Cancion) {
        self.contar(); // lo escuchado hasta aquí es de la anterior
        self.e.actual = Some(c.id);
        self.e.duracion = c.duracion.unwrap_or(0.0);
        self.actual = Some(c);
        self.escuchado = 0.0;
        self.contada = false;
    }

    fn dejar_preparada(&mut self) {
        let id = self.contexto[self.indice(self.pos)];
        self.contar();
        self.cerrar_sesion();
        self.version += 1;
        self.e.cargando = None;
        self.poner_fija(Some(0.0));
        let Some(c) = self.biblioteca.cancion(id) else {
            (self.actual, self.e.actual, self.sin_abrir) = (None, None, false);
            return self.actualizar_proximas();
        };
        self.poner_actual(c);
        self.sin_abrir = true;
        self.e.salida = if self.e.exclusivo { EXCLUSIVA } else { NORMAL }.into();
        self.actualizar_proximas();
        self.publicar();
        self.cancion_en_controles();
    }

    fn cargar(&mut self, id: Id, sonar: bool, en: Option<f64>) {
        self.cargar_por(id, sonar, en, self.e.exclusivo);
    }

    fn cargar_por(&mut self, id: Id, sonar: bool, en: Option<f64>, exclusivo: bool) {
        self.contar();
        self.version += 1;
        self.plazos.pasar = None;
        self.sin_abrir = false;
        self.e.error = None;
        self.plazos.error = None;
        self.cerrar_sesion();
        self.poner_fija(Some(en.unwrap_or(0.0)));
        let Some(c) = self.biblioteca.cancion(id) else {
            self.e.actual = Some(id);
            self.actual = None;
            self.actualizar_proximas();
            return self.fallo("ya no está en la biblioteca".into(), sonar);
        };
        self.e.cargando = Some(c.texto_carga.clone().unwrap_or_else(|| "Cargando…".into()));
        self.poner_actual(c);
        self.actualizar_proximas();
        self.lanzar_carga(sonar, en, exclusivo, false);
    }

    fn lanzar_carga(&mut self, sonar: bool, en: Option<f64>, exclusivo: bool, de_respaldo: bool) {
        let Some(cancion) = self.actual.clone() else { return };
        if self.vigilancia.is_none() {
            // a partir de aquí interesa saber si cambia la salida de Windows
            let b = self.buzon.clone();
            self.vigilancia = self.sistema.vigilar(Box::new(move || b.echar(Orden::SalidaCambiada)));
        }
        let sesion = Arc::new(Sesion::default());
        let numero = self.version;
        self.cargando = Some(Cargando { numero, sesion: sesion.clone(), exclusivo, de_respaldo, sonar, en });
        self.viejos.retain(|h| !h.is_finished());
        let carga = Carga {
            cancion,
            sistema: self.sistema.clone(),
            exclusivo: exclusivo.then(|| self.e.dispositivo_exclusivo.clone()),
            sesion,
            anteriores: if exclusivo { std::mem::take(&mut self.viejos) } else { Vec::new() },
            control: self.buzon.evento.clone(),
        };
        let b = self.buzon.clone();
        if let Err(e) = lanzar_lector(carga, move |r| b.echar(Orden::Cargada(numero, Box::new(r)))) {
            self.cargando = None;
            self.fallo(e.to_string(), false);
        }
    }

    fn cargada(&mut self, numero: u32, r: Result<Cargada, FalloCarga>) {
        let Some(c) = self.cargando.take_if(|c| c.numero == numero) else {
            // entretanto se pidió otra: su lector ya está avisado, pero este núcleo no se conocía
            return cerrar_nucleo(r);
        };
        let cargada = match r {
            Ok(x) => x,
            Err(e) if c.exclusivo => {
                let motivo = e.to_string();
                self.e.salida = format!("Salida normal · {motivo}");
                self.nota(format!("Bit a bit no disponible: {motivo}. Suena en modo normal."));
                return self.lanzar_carga(c.sonar, c.en, false, true);
            }
            Err(e) => {
                // sin salida de audio, la siguiente fallaría igual; y si no iba a sonar, no se arranca otra
                let pasar = c.sonar && !matches!(e, FalloCarga::Salida(..));
                self.quiere = false;
                return self.fallo(e.to_string(), pasar);
            }
        };
        if c.exclusivo {
            self.e.salida = format!("Bit a bit · {} · {}", cargada.texto, cargada.nombre);
        } else if !c.de_respaldo {
            self.e.salida = format!("Salida normal · {} · {}", cargada.texto, cargada.nombre);
        }
        self.e.cargando = None;
        self.fallos = 0;
        let nucleo = cargada.nucleo.clone();
        let duracion = cargada.duracion;
        self.abierta = Some(Abierta { sesion: c.sesion.clone(), c: cargada, vista: 0 });
        self.aplicar_ecualizador();
        if let Some(en) = c.en.filter(|&s| s > 0.0) {
            self.saltar(en);
        }
        c.sesion.mandar(&nucleo, OrdenLector::Arrancar);
        {
            let mut v = tomar(&self.vista);
            v.nucleo = Some(nucleo);
            v.fija = None;
        }
        self.duracion_abierta(duracion);
        self.publicar();
        if let Some(id) = self.e.actual {
            self.aviso(Aviso::Abierta(id));
        }
        if c.sonar {
            self.sonar_salida();
        } else {
            self.estado_controles(EstadoControles::Pausa);
        }
        self.cancion_en_controles();
    }

    fn duracion_abierta(&mut self, d: f64) {
        if d <= 0.0 {
            return;
        }
        self.e.duracion = d;
        if let Some(c) = &mut self.actual {
            if c.duracion.is_none() {
                c.duracion = Some(d);
                let id = c.id;
                self.aviso(Aviso::Duracion(id, d));
            }
        }
    }

    /// Cierra lo que suena o se está abriendo. No espera a nadie: se corta la red y cada hilo acaba cuando se entera.
    fn cerrar_sesion(&mut self) {
        self.quiere = false;
        self.preparada = None;
        self.freno_siguiente.cancelar();
        self.plazos.salto = None;
        if let Some(c) = self.cargando.take() {
            c.sesion.freno.cancelar();
        }
        {
            let mut v = tomar(&self.vista);
            v.nucleo = None;
        }
        if let Some(a) = self.abierta.take() {
            a.c.nucleo.cerrado.store(true, SeqCst);
            a.sesion.freno.cancelar();
            a.c.nucleo.despertar_lector();
        }
        self.soltar_audio();
        self.sonando(false);
    }

    fn soltar_audio(&mut self) {
        if let Some(a) = self.audio.take() {
            a.mando.parar();
            self.viejos.push(a.hilo);
        }
    }

    // ---------- la salida ----------

    /// Empieza o reanuda (en exclusivo, toma el dispositivo).
    fn sonar_salida(&mut self) {
        let Some(a) = &self.abierta else { return };
        self.quiere = true;
        if let Some(x) = &self.audio {
            x.mando.pausar(false);
            return self.sonando(true);
        }
        let Ok(mando) = Mando::nuevo() else { return self.fallo("no quedan recursos en Windows".into(), false) };
        let mando = Arc::new(mando);
        mando.volumen(self.e.volumen, self.e.mudo);
        self.numero_audio += 1;
        let numero = self.numero_audio;
        let ganancia = self.actual.as_ref().map_or(1.0, |c| lineal(c.ganancia_db));
        let (b1, b2) = (self.buzon.clone(), self.buzon.clone());
        let r = lanzar_audio(
            a.c.nucleo.clone(),
            a.c.equipo.clone(),
            ganancia,
            mando.clone(),
            std::mem::take(&mut self.viejos),
            move |r| b1.echar(Orden::AudioAbierto(numero, r)),
            move |r| b2.echar(Orden::AudioAcabado(numero, r)),
        );
        match r {
            Ok(hilo) => self.audio = Some(Audio { numero, mando, hilo }),
            Err(e) => self.fallo(e.to_string(), false),
        }
    }

    fn audio_abierto(&mut self, numero: u32, r: Result<(), FalloSalida>) {
        if self.audio.as_ref().is_none_or(|a| a.numero != numero) {
            return; // ya no importa
        }
        let e = match r {
            Ok(()) => {
                if self.quiere {
                    self.sonando(true);
                }
                return;
            }
            Err(e) => e,
        };
        self.audio = None;
        self.quiere = false;
        if self.abierta.as_ref().is_some_and(|a| a.c.nucleo.exclusivo) {
            // el dispositivo exclusivo está ocupado: sigue en modo normal
            let en = self.posicion();
            self.nota(format!("No se pudo abrir el dispositivo en exclusivo ({e}). Suena en modo normal."));
            if let Some(id) = self.e.actual {
                self.cargar_por(id, true, Some(en), false);
            }
        } else {
            self.fallo(e.to_string(), e == FalloSalida::FormatoNoAdmitido);
        }
    }

    fn audio_acabado(&mut self, numero: u32, r: Acabado) {
        if self.audio.as_ref().is_none_or(|a| a.numero != numero) {
            return;
        }
        self.mirar_sesion(); // por si enlazó justo antes de acabar
        self.audio = None;
        self.quiere = false;
        self.sonando(false);
        match r {
            Acabado::Parado => {}
            // se apagaron los cascos: en pausa hasta que Windows elija otra salida
            Acabado::Fallo(FalloSalida::Desaparecido) => {}
            Acabado::Fallo(e) => self.fallo(e.to_string(), false),
            Acabado::Fin => {
                let fallo = self.abierta.as_ref().and_then(|a| tomar(&a.sesion.fallo).clone());
                match fallo {
                    Some(e) => self.fallo(e.to_string(), true),
                    None => {
                        self.avisar_medidas(true);
                        self.acabada();
                    }
                }
            }
        }
    }

    /// La última ha llegado al final.
    fn acabada(&mut self) {
        if self.e.parar_al_acabar {
            self.e.parar_al_acabar = false;
            self.saltar(0.0);
            self.pausar();
            self.actualizar_proximas();
        } else if self.e.repetir == Repetir::Una {
            self.saltar(0.0);
            self.sonar();
        } else {
            self.avanzar();
        }
    }

    /// `pasar`: a la siguiente en un momento (el problema es de esta canción).
    fn fallo(&mut self, motivo: String, pasar: bool) {
        self.e.cargando = None;
        let titulo = self.actual.as_ref().map_or("", |c| &c.titulo);
        self.e.error = Some(format!("No se pudo reproducir «{titulo}»"));
        self.plazos.error = dentro_de(5000);
        self.aviso(Aviso::Fallo(self.e.actual, motivo));
        if !pasar {
            return;
        }
        self.fallos += 1;
        if self.fallos < 5 {
            self.plazos.pasar = dentro_de(1200);
        }
    }

    fn aplicar_volumen(&mut self) {
        if let Some(a) = &self.audio {
            a.mando.volumen(self.e.volumen, self.e.mudo);
        }
    }

    fn aplicar_ecualizador(&mut self) {
        if let Some(a) = &self.abierta {
            let n = &a.c.nucleo;
            if !n.exclusivo {
                n.poner_cadena(Cadena::nueva(&self.eq, n.salida.hz, n.salida.canales));
            }
        }
    }

    fn refrescar_ganancia(&mut self) {
        let Some(nueva) = self.e.actual.and_then(|id| self.biblioteca.cancion(id)) else { return };
        let db = nueva.ganancia_db;
        if let Some(c) = &mut self.actual {
            c.ganancia_db = db;
        }
        if let Some(a) = self.abierta.as_ref().filter(|a| !a.c.nucleo.exclusivo) {
            a.sesion.mandar(&a.c.nucleo, OrdenLector::Ganancia(a.vista, db));
        }
        // la siguiente ya preparada se vuelve a preparar con la suya
        self.descartar_preparada();
    }

    /// Vuelve a abrir la canción por la salida que toque, en el mismo punto.
    fn cambiar_de_salida(&mut self) {
        self.ultima_nota = None;
        if self.actual.is_none() || self.sin_abrir {
            self.e.salida = if self.e.exclusivo { EXCLUSIVA } else { NORMAL }.into();
            return;
        }
        let (sonar, en) = (self.debe_sonar(), self.posicion());
        self.cargar_actual(sonar, Some(en));
    }

    /// ¿Tiene que sonar? También mientras carga o se abre el dispositivo, que aún no suena.
    fn debe_sonar(&self) -> bool {
        self.cargando.as_ref().map_or(self.quiere, |c| c.sonar)
    }

    /// En modo normal sigue a la salida predeterminada de Windows (p. ej. al conectar los cascos).
    fn seguir_dispositivo(&mut self) {
        let exclusiva = self.abierta.as_ref().is_some_and(|a| a.c.nucleo.exclusivo);
        if self.actual.is_none() || self.sin_abrir || exclusiva {
            return;
        }
        let (sonar, en) = (self.debe_sonar(), self.posicion());
        self.cargar_actual(sonar, Some(en));
    }

    // ---------- lo que pasa mientras suena ----------

    /// Lo que han dejado apuntado el lector y el hilo de audio.
    fn mirar_sesion(&mut self) {
        while let Some(a) = &mut self.abierta {
            if a.vista == a.c.nucleo.cancion.load(SeqCst) {
                break;
            }
            a.vista += 1;
            let Some((c, duracion)) = tomar(&a.sesion.enlazadas).pop_front() else { continue };
            a.c.duracion = duracion;
            self.enlazada(c, duracion);
        }
        self.avisar_medidas(false);
        if self.abierta.as_ref().is_some_and(|a| a.sesion.siguiente_perdida.swap(false, SeqCst)) {
            self.preparada = None;
            self.plazos.latido = self.plazos.latido.and(dentro_de(0));
        }
    }

    fn avisar_medidas(&mut self, todas: bool) {
        let Some(a) = &self.abierta else { return };
        let vista = a.vista;
        let mut listas = Vec::new();
        tomar(&a.sesion.medidas).retain_mut(|m| {
            let lista = todas || m.cancion < vista;
            if lista {
                listas.push((m.id, m.medida, m.tempo));
            }
            !lista
        });
        for (id, medida, tempo) in listas {
            if let Some(m) = medida {
                self.aviso(Aviso::Medida(id, m));
            }
            if let Some(t) = tempo {
                self.aviso(Aviso::Tempo(id, t));
            }
        }
    }

    /// La salida enlazó con la canción preparada: se avanza la cola como al pasar de canción.
    fn enlazada(&mut self, c: Cancion, duracion: f64) {
        self.preparada = None;
        let id = c.id;
        if !(self.e.repetir == Repetir::Una && self.e.actual == Some(id)) {
            if self.cola.front() == Some(&id) {
                self.cola.pop_front();
            } else if self.pos + 1 < self.contexto.len() && self.contexto[self.indice(self.pos + 1)] == id {
                self.pos += 1;
            } else if self.e.repetir == Repetir::Todo && !self.contexto.is_empty() && self.contexto[self.indice(0)] == id {
                self.pos = 0;
            }
        }
        self.version += 1;
        self.fallos = 0;
        self.poner_actual(c);
        self.duracion_abierta(duracion);
        self.actualizar_proximas();
        self.publicar();
        self.aviso(Aviso::Abierta(id));
        self.cancion_en_controles();
        self.plazos.latido = self.plazos.latido.and(dentro_de(0));
    }

    fn vencer(&mut self) {
        let ahora = Instant::now();
        if vencido(&mut self.plazos.error, ahora) {
            self.e.error = None;
        }
        if vencido(&mut self.plazos.dispositivo, ahora) {
            self.seguir_dispositivo();
        }
        if vencido(&mut self.plazos.pasar, ahora) {
            self.avanzar();
        }
        if vencido(&mut self.plazos.salto, ahora) {
            if let Some(a) = &self.abierta {
                if a.sesion.salto_recogido.load(SeqCst) != a.c.nucleo.salto_pedido.load(SeqCst) {
                    // el lector está esperando a la red, y lo que espera ya no hace falta
                    a.sesion.freno.interrumpir();
                    self.plazos.salto = dentro_de(50);
                }
            }
        }
        if vencido(&mut self.plazos.latido, ahora) && self.e.sonando {
            self.contar();
            self.preparar_siguiente();
            self.plazos.latido = Some(self.proximo_latido(ahora));
        }
    }

    /// Un latido por segundo mientras suena, o antes si es para contar la escucha en su momento.
    fn proximo_latido(&self, ahora: Instant) -> Instant {
        let falta = self.para_contar() - self.escuchado;
        let espera = if !self.contada && falta > 0.0 && falta < 1.0 { Duration::from_secs_f64(falta + 0.005) } else { LATIDO };
        ahora + espera
    }

    fn para_contar(&self) -> f64 {
        if self.e.duracion > 0.0 { CONTAR_TRAS.min(self.e.duracion * 0.5) } else { CONTAR_TRAS }
    }

    /// Apunta lo escuchado desde la última vez.
    fn contar(&mut self) {
        let ahora = Instant::now();
        let pasado = ahora.duration_since(self.reloj).as_secs_f64();
        self.reloj = ahora;
        // más de 3 segundos: el equipo ha estado suspendido
        if !self.e.sonando || self.cargando.is_some() || pasado > 3.0 || pasado <= 0.0 {
            return;
        }
        let Some(id) = self.e.actual else { return };
        self.escuchado += pasado;
        self.aviso(Aviso::Escuchado(id, pasado));
        if !self.contada && self.escuchado >= self.para_contar() {
            self.contada = true;
            self.aviso(Aviso::Contada(id));
        }
    }

    // ---------- sin pausas entre canciones ----------

    fn preparar_antes(&self) -> f64 {
        PREPARAR_ANTES.max(self.fundido + 4.0)
    }

    /// En los últimos segundos deja abierta la siguiente.
    fn preparar_siguiente(&mut self) {
        let Some(a) = &self.abierta else { return };
        if self.cargando.is_some() || self.e.duracion <= 0.0 || self.e.duracion - a.c.nucleo.posicion() > self.preparar_antes() {
            return;
        }
        let Some(id) = self.mirar_siguiente() else { return };
        if self.preparada == Some(id) {
            return;
        }
        self.preparada = Some(id); // aunque no se pueda (otro formato), no se reintenta en cada latido
        let Some(c) = self.biblioteca.cancion(id) else { return };
        let fundido = self.fundido_con(&c);
        self.freno_siguiente.cancelar();
        self.freno_siguiente = Arc::default();
        let version = a.sesion.version.fetch_add(1, SeqCst) + 1;
        lanzar_preparar(a.c.nucleo.clone(), a.sesion.clone(), self.freno_siguiente.clone(), c, fundido, version);
    }

    /// Fundido con la siguiente, salvo si es la pista que sigue en el mismo disco (un álbum en directo suena enlazado, como se
    /// grabó) o si se repite la misma.
    fn fundido_con(&self, sig: &Cancion) -> f64 {
        let Some(act) = &self.actual else { return 0.0 };
        if self.fundido <= 0.0 || act.id == sig.id {
            return 0.0;
        }
        let seguida = (sig.disco == act.disco && sig.pista == act.pista + 1) || (sig.pista == 0 && act.pista == 0);
        if act.clave_album == sig.clave_album && seguida && !self.fundir_albumes {
            return 0.0;
        }
        // nunca más de un tercio de ninguna de las dos (una canción corta no se pasa entera fundiéndose)
        let mut f = self.fundido;
        for d in [act.duracion, sig.duracion].into_iter().flatten().filter(|&d| d > 0.0) {
            f = f.min(d / 3.0);
        }
        f.min(self.preparar_antes() - 2.0)
    }

    /// Si la siguiente ya no es la preparada (cola, aleatorio, repetición…), se descarta.
    fn comprobar_preparada(&mut self) {
        if self.preparada.is_some() && self.mirar_siguiente() != self.preparada {
            self.descartar_preparada();
        }
    }

    fn descartar_preparada(&mut self) {
        if self.preparada.take().is_none() {
            return;
        }
        self.freno_siguiente.cancelar();
        self.freno_siguiente = Arc::default();
        if let Some(a) = &self.abierta {
            a.sesion.version.fetch_add(1, SeqCst);
            a.sesion.mandar(&a.c.nucleo, OrdenLector::QuitarSiguiente);
        }
        // que no espere al próximo segundo para preparar la nueva
        self.plazos.latido = self.plazos.latido.and(dentro_de(0));
    }
}
