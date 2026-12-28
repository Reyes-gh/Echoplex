//! Una tarjeta de sonido y unas canciones de mentira. La tarjeta gasta el sonido a su ritmo (más deprisa que en la realidad,
//! para no tardar) y guarda todo lo que se le entrega.
#![allow(dead_code)]

use audio::dispositivo::*;
use audio::evento::Evento;
use audio::formato::Formato;
use audio::origen::*;
use audio::reproductor::*;
use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct Apertura {
    pub formato: FormatoSalida,
    pub exclusivo: bool,
    pub datos: Vec<u8>,
    pub volumen: Option<(f32, bool)>,
    /// Veces que se le entregó menos de lo que cabía.
    pub cortas: usize,
}

#[derive(Default)]
pub struct Tarjeta {
    pub aperturas: Vec<Apertura>,
    pub abiertas: usize,
    pub max_abiertas: usize,
    pub falta: bool,
    pub ocupada: bool,
    pub desaparece: bool,
    /// (bits, válidos, flotante) que admite en exclusivo.
    pub exclusivos: Vec<(u16, u16, bool)>,
    pub solo_mascara: Option<u32>,
    pub vigia: Option<Arc<dyn Fn() + Send + Sync>>,
}

#[derive(Clone)]
pub struct Falsa {
    pub t: Arc<Mutex<Tarjeta>>,
    pub velocidad: f64,
}

impl Falsa {
    pub fn nueva(velocidad: f64) -> Self {
        let t = Tarjeta { exclusivos: vec![(16, 16, false), (24, 24, false), (32, 32, false)], ..Default::default() };
        Self { t: Arc::new(Mutex::new(t)), velocidad }
    }
    /// Todo lo entregado, en todas las aperturas.
    pub fn aperturas(&self) -> Vec<Apertura> {
        self.t.lock().unwrap().aperturas.clone()
    }
    pub fn cambio_de_salida(&self) {
        let v = self.t.lock().unwrap().vigia.clone();
        v.expect("nadie vigila")();
    }
}

impl Sistema for Falsa {
    fn equipo(&self, id: Option<&str>) -> Result<Box<dyn Equipo>, FalloSalida> {
        if self.t.lock().unwrap().falta {
            return Err(if id.is_some() { FalloSalida::NoDisponible } else { FalloSalida::NoHay });
        }
        Ok(Box::new(self.clone()))
    }
    fn vigilar(&self, cambio: Box<dyn Fn() + Send + Sync>) -> Option<Box<dyn Send>> {
        self.t.lock().unwrap().vigia = Some(cambio.into());
        Some(Box::new(()))
    }
}

impl Equipo for Falsa {
    fn nombre(&self) -> String {
        "Tarjeta de mentira".into()
    }
    fn admite_exclusivo(&self, f: &FormatoSalida) -> Result<bool, FalloSalida> {
        let t = self.t.lock().unwrap();
        Ok(t.exclusivos.contains(&(f.bits, f.validos, f.flotante)) && t.solo_mascara.is_none_or(|m| m == f.mascara))
    }
    fn abrir(&self, f: &FormatoSalida, exclusivo: bool) -> Result<Box<dyn Corriente>, FalloSalida> {
        let mut t = self.t.lock().unwrap();
        if t.ocupada && exclusivo {
            return Err(FalloSalida::EnUso);
        }
        if t.desaparece {
            return Err(FalloSalida::Desaparecido);
        }
        t.abiertas += 1;
        t.max_abiertas = t.max_abiertas.max(t.abiertas);
        t.aperturas.push(Apertura { formato: *f, exclusivo, datos: Vec::new(), volumen: None, cortas: 0 });
        Ok(Box::new(Sonando {
            n: t.aperturas.len() - 1,
            f: self.clone(),
            trama: f.trama(),
            hz: f.hz as f64,
            exclusivo,
            dentro: 0,
            reloj: None,
            bufer: Vec::new(),
        }))
    }
}

struct Sonando {
    f: Falsa,
    n: usize,
    trama: usize,
    hz: f64,
    exclusivo: bool,
    /// Tramas entregadas que aún no han sonado.
    dentro: usize,
    reloj: Option<Instant>,
    bufer: Vec<u8>,
}

impl Sonando {
    fn gastar(&mut self) {
        if let Some(r) = &mut self.reloj {
            let n = (r.elapsed().as_secs_f64() * self.f.velocidad * self.hz) as usize;
            *r = Instant::now();
            self.dentro = self.dentro.saturating_sub(n);
        }
    }
}

impl Corriente for Sonando {
    fn esperar(&mut self, orden: &Evento) -> Result<(), FalloSalida> {
        orden.esperar(Some(Duration::from_millis(4)));
        self.gastar();
        if self.f.t.lock().unwrap().desaparece { Err(FalloSalida::Desaparecido) } else { Ok(()) }
    }
    fn servir(&mut self, llenar: &mut dyn FnMut(&mut [u8]) -> usize) -> Result<(), FalloSalida> {
        let cabe = (self.hz / 10.0) as usize;
        let hueco = cabe - self.dentro.min(cabe);
        if hueco < 10 || (self.exclusivo && self.dentro > 0) {
            return Ok(());
        }
        // basura, como la que puede traer la memoria de Windows: lo que no se escriba no puede sonar
        self.bufer.clear();
        self.bufer.resize(hueco * self.trama, 0xAA);
        let n = llenar(&mut self.bufer);
        assert_eq!(n % self.trama, 0, "tramas enteras");
        let mut t = self.f.t.lock().unwrap();
        let a = &mut t.aperturas[self.n];
        a.datos.extend_from_slice(&self.bufer[..n]);
        if n > 0 && n < self.bufer.len() {
            a.cortas += 1;
        }
        if self.exclusivo {
            a.datos.resize(a.datos.len() + self.bufer.len() - n, 0);
        }
        self.dentro += if self.exclusivo { hueco } else { n / self.trama };
        Ok(())
    }
    fn vacia(&mut self) -> Result<bool, FalloSalida> {
        Ok(self.dentro == 0)
    }
    fn arrancar(&mut self) -> Result<(), FalloSalida> {
        self.reloj.get_or_insert_with(Instant::now);
        Ok(())
    }
    fn parar(&mut self) {
        self.gastar();
        self.reloj = None;
    }
    fn volumen(&mut self, volumen: f32, mudo: bool) {
        self.f.t.lock().unwrap().aperturas[self.n].volumen = Some((volumen, mudo));
    }
}

impl Drop for Sonando {
    fn drop(&mut self) {
        self.f.t.lock().unwrap().abiertas -= 1;
    }
}

// ---------- canciones ----------

pub const E44: Formato = Formato { hz: 44100, canales: 2, bits: 24, flotante: false };

/// Un WAV en el que cada muestra dice qué canción es y qué trama: así, de lo que recibe la tarjeta se sabe exactamente qué
/// sonó. Con 24 bits: canal 0 = trama + 1; los demás = canción * 1000 + canal.
pub fn numerada(f: Formato, cancion: u32, tramas: u32) -> Arc<[u8]> {
    let ancho = f.bits as usize / 8;
    let datos = tramas as usize * f.trama();
    let mut v = Vec::with_capacity(44 + datos);
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + datos as u32).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt \x10\0\0\0");
    v.extend_from_slice(&(if f.flotante { 3u16 } else { 1 }).to_le_bytes());
    v.extend_from_slice(&f.canales.to_le_bytes());
    v.extend_from_slice(&f.hz.to_le_bytes());
    v.extend_from_slice(&(f.hz * f.trama() as u32).to_le_bytes());
    v.extend_from_slice(&(f.trama() as u16).to_le_bytes());
    v.extend_from_slice(&f.bits.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&(datos as u32).to_le_bytes());
    for t in 0..tramas {
        for c in 0..f.canales as u32 {
            let n = if c == 0 { t + 1 } else { cancion * 1000 + c };
            if f.flotante {
                v.extend_from_slice(&(n as f32 / 8388608.0).to_le_bytes());
            } else {
                v.extend_from_slice(&n.to_le_bytes()[..ancho]);
            }
        }
    }
    v.into()
}

/// Ruido con golpes (para medir sonoridad y tempo).
pub fn ruidosa(f: Formato, bpm: f64, segundos: f64) -> Arc<[u8]> {
    let tramas = (segundos * f.hz as f64) as u32;
    let mut v = numerada(f, 0, tramas).to_vec();
    let ancho = f.bits as usize / 8;
    let mut x = 1u32;
    for (i, m) in v[44..].chunks_exact_mut(ancho).enumerate() {
        let t = (i / f.canales as usize) as f64 / f.hz as f64;
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        let golpe = (-(t * bpm / 60.0).fract() * 20.0).exp();
        let y = ((x >> 1) as f64 / 2f64.powi(30) - 1.0) * golpe * 0.5;
        m.copy_from_slice(&((y * 2147483647.0) as i32).to_le_bytes()[4 - ancho..]);
    }
    v.into()
}

/// (canción, trama) de cada trama que recibió la tarjeta en la salida normal, sin contar los silencios.
pub fn leidas(a: &Apertura) -> Vec<(u32, u32)> {
    let canales = a.formato.canales as usize;
    let ancho = a.formato.bits as usize / 8;
    a.datos
        .chunks_exact(ancho * canales)
        .filter_map(|t| {
            let m = |c: usize| {
                let b = &t[c * ancho..][..ancho];
                if a.formato.flotante {
                    (f32::from_le_bytes([b[0], b[1], b[2], b[3]]) * 8388608.0) as u32
                } else {
                    let mut x = [0; 4];
                    x[4 - ancho..].copy_from_slice(b);
                    u32::from_le_bytes(x) >> 8
                }
            };
            (m(0) != 0).then(|| ((m(1) - 1) / 1000, m(0) - 1))
        })
        .collect()
}

/// Los tramos seguidos: (canción, primera trama, cuántas).
pub fn tramos(l: &[(u32, u32)]) -> Vec<(u32, u32, u32)> {
    let mut v: Vec<(u32, u32, u32)> = Vec::new();
    for &(c, t) in l {
        match v.last_mut() {
            Some(u) if u.0 == c && u.1 + u.2 == t => u.2 += 1,
            _ => v.push((c, t, 1)),
        }
    }
    v
}

/// Un origen en línea de mentira: se puede quedar parado o cortarse.
pub struct Red {
    pub datos: Arc<[u8]>,
    /// Al llegar a este byte se queda esperando hasta que lo corten o lo suelten.
    pub parar_en: AtomicUsize,
    /// Al llegar a este, falla.
    pub fallar_en: AtomicUsize,
    pub tardar: Duration,
    pub aperturas: AtomicUsize,
    pub suelto: AtomicBool,
}

impl Red {
    pub fn nueva(datos: Arc<[u8]>) -> Arc<Self> {
        Arc::new(Self {
            datos,
            parar_en: usize::MAX.into(),
            fallar_en: usize::MAX.into(),
            tardar: Duration::ZERO,
            aperturas: 0.into(),
            suelto: false.into(),
        })
    }
}

pub struct DeRed(pub Arc<Red>);

impl Abridor for DeRed {
    fn abrir(&self) -> io::Result<Box<dyn Flujo>> {
        std::thread::sleep(self.0.tardar);
        self.0.aperturas.fetch_add(1, SeqCst);
        Ok(Box::new(FlujoRed { red: self.0.clone(), pos: 0, corte: Arc::default() }))
    }
}

#[derive(Default)]
struct CorteRed {
    cortado: Mutex<bool>,
    aviso: Condvar,
}

impl Corte for CorteRed {
    fn interrumpir(&self) {
        *self.cortado.lock().unwrap() = true;
        self.aviso.notify_all();
    }
    fn cancelar(&self) {
        self.interrumpir();
    }
    fn roto(&self) -> bool {
        *self.cortado.lock().unwrap()
    }
}

struct FlujoRed {
    red: Arc<Red>,
    pos: usize,
    corte: Arc<CorteRed>,
}

impl Read for FlujoRed {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let hasta = (self.pos + b.len()).min(self.red.datos.len());
        if hasta > self.red.fallar_en.load(SeqCst) {
            return Err(io::Error::other("se cortó"));
        }
        if hasta > self.red.parar_en.load(SeqCst) {
            let mut c = self.corte.cortado.lock().unwrap();
            while !*c && !self.red.suelto.load(SeqCst) {
                c = self.corte.aviso.wait_timeout(c, Duration::from_millis(5)).unwrap().0;
            }
        }
        if self.corte.roto() {
            return Err(io::Error::other("cortado"));
        }
        let n = hasta.saturating_sub(self.pos);
        b[..n].copy_from_slice(&self.red.datos[self.pos..hasta]);
        self.pos = hasta;
        Ok(n)
    }
}

impl Seek for FlujoRed {
    fn seek(&mut self, p: SeekFrom) -> io::Result<u64> {
        self.pos = match p {
            SeekFrom::Start(n) => n as usize,
            SeekFrom::Current(n) => (self.pos as i64 + n) as usize,
            SeekFrom::End(n) => (self.red.datos.len() as i64 + n) as usize,
        };
        Ok(self.pos as u64)
    }
}

impl Flujo for FlujoRed {
    fn largo(&self) -> u64 {
        self.red.datos.len() as u64
    }
    fn corte(&self) -> Option<Arc<dyn Corte>> {
        Some(self.corte.clone())
    }
}

/// Un archivo de prueba que se borra solo.
pub struct Archivo(pub std::path::PathBuf);

impl Archivo {
    pub fn nuevo(nombre: &str, datos: &[u8]) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let r = std::env::temp_dir().join(format!("audio-{}-{}-{nombre}", std::process::id(), N.fetch_add(1, SeqCst)));
        std::fs::write(&r, datos).unwrap();
        Self(r)
    }
}

impl Drop for Archivo {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn cancion(id: Id, origen: Origen) -> Cancion {
    Cancion {
        id,
        origen,
        titulo: format!("Canción {id}"),
        artista: "Nadie".into(),
        album: "Disco".into(),
        duracion: None,
        ganancia_db: 0.0,
        medir_tempo: false,
        clave_album: id,
        disco: 1,
        pista: 1,
        texto_carga: None,
    }
}

#[derive(Default)]
pub struct Lista {
    pub canciones: Mutex<HashMap<Id, Cancion>>,
    pub radio: Vec<Id>,
}

impl Biblioteca for Lista {
    fn cancion(&self, id: Id) -> Option<Cancion> {
        self.canciones.lock().unwrap().get(&id).cloned()
    }
    fn radio(&self, _: Id, contexto: &[Id]) -> Vec<Id> {
        self.radio.iter().copied().filter(|i| !contexto.contains(i)).collect()
    }
}

/// Un reproductor con su tarjeta de mentira, sus canciones y los avisos que va dando.
pub struct Banco {
    pub r: Reproductor,
    pub tarjeta: Falsa,
    pub lista: Arc<Lista>,
    pub avisos: mpsc::Receiver<Aviso>,
    pub vistos: Vec<Aviso>,
    _archivos: Vec<Archivo>,
}

impl Banco {
    /// Canciones 1, 2, 3… numeradas, con esas tramas, en archivos.
    pub fn nuevo(f: Formato, tramas: &[u32]) -> Self {
        Self::con(f, tramas, Falsa::nueva(8.0), Vec::new())
    }

    pub fn con(f: Formato, tramas: &[u32], tarjeta: Falsa, radio: Vec<Id>) -> Self {
        let mut archivos = Vec::new();
        let mut canciones = HashMap::new();
        for (i, &t) in tramas.iter().enumerate() {
            let id = i as Id + 1;
            let a = Archivo::nuevo("prueba.wav", &numerada(f, id as u32, t));
            canciones.insert(id, cancion(id, Origen::archivo(&a.0)));
            archivos.push(a);
        }
        let lista = Arc::new(Lista { canciones: Mutex::new(canciones), radio });
        let (tx, avisos) = mpsc::channel();
        let r = Reproductor::con_sistema(lista.clone(), Arc::new(tarjeta.clone()), move |a| drop(tx.send(a))).unwrap();
        r.poner_radio_automatica(false);
        Self { r, tarjeta, lista, avisos, vistos: Vec::new(), _archivos: archivos }
    }

    pub fn cambiar(&self, id: Id, f: impl FnOnce(&mut Cancion)) {
        f(self.lista.canciones.lock().unwrap().get_mut(&id).unwrap());
    }

    pub fn sonar(&self, ids: &[Id]) {
        self.r.sonar_lista("prueba", "Prueba", ids.to_vec(), Some(0));
    }

    /// Espera a que se cumpla (10 s como mucho), recogiendo avisos.
    pub fn hasta(&mut self, que: &str, mut f: impl FnMut(&Self) -> bool) {
        let limite = Instant::now() + Duration::from_secs(20);
        loop {
            self.vistos.extend(self.avisos.try_iter());
            if f(self) {
                return;
            }
            assert!(Instant::now() < limite, "no llegó: {que}\n{:?}\n{:?}", self.r.estado(), self.vistos);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn visto(&self, a: &Aviso) -> bool {
        self.vistos.contains(a)
    }

    pub fn abiertas(&self) -> Vec<Id> {
        self.vistos.iter().filter_map(|a| if let Aviso::Abierta(i) = a { Some(*i) } else { None }).collect()
    }

    /// Suena todo hasta que se para sola.
    pub fn hasta_el_final(&mut self) {
        self.hasta("sonar", |b| b.r.estado().sonando || !b.abiertas().is_empty());
        // y que siga así un rato: entre dos canciones de distinto formato también hay un momento sin nada abierto
        let mut desde = None;
        self.hasta("el final", |b| {
            let e = b.r.estado();
            let parada = !e.sonando && e.cargando.is_none() && b.tarjeta.t.lock().unwrap().abiertas == 0 && !b.tarjeta.aperturas().is_empty();
            desde = desde.filter(|_| parada).or(parada.then(Instant::now));
            desde.is_some_and(|t| t.elapsed() > Duration::from_millis(400))
        });
    }

    pub fn tramos(&self) -> Vec<Vec<(u32, u32, u32)>> {
        self.tarjeta.aperturas().iter().map(|a| tramos(&leidas(a))).collect()
    }

    pub fn dormir(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}
