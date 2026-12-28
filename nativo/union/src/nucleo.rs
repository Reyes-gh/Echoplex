//! Lo que comparten el reproductor, el servidor del móvil y los hilos de fondo.
//!
//! La biblioteca es una foto compartida ([`Nucleo::biblioteca`]): quien la lee no espera a nadie, ni a la red ni a un
//! reescaneo; quien la cambia lo hace sobre la suya y, si alguien está leyendo la de antes, sobre una copia. Los cerrojos se
//! cogen de uno en uno o, si hacen falta los dos, primero el del usuario y luego el de los ajustes.

use crate::linea::Linea;
use crate::tempo::Tempos;
use crate::Aviso;
use audio::reproductor::{Id, Reproductor};
use audio::sonoridad;
use datos::ajustes::{self, Ajustes};
use datos::azar::Azar;
use datos::biblioteca::{Biblioteca, NINGUNA};
use datos::cancion::marca;
use datos::cola::{Cola, Toca};
use datos::meta::CacheEtiquetas;
use datos::portadas::Portadas;
use datos::usuario::DatosUsuario;
use red::{DiscordPresence, Net, OnlineBpmService, OnlineLyricsService, Scrobbler, Song};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

pub fn tomar<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Un hilo de los que hacen algo y se van.
pub fn hilo(nombre: &str, f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(nombre.into()).stack_size(512 * 1024).spawn(f);
}

/// Cada cuánto se guardan las escuchas y las etiquetas leídas, si hay algo nuevo.
const GUARDAR: Duration = Duration::from_secs(45);
/// Las etiquetas que van llegando se avisan juntas.
const JUNTAR: Duration = Duration::from_millis(400);

struct Lista {
    b: Arc<Biblioteca>,
    /// Cuántas bibliotecas van: los [`Id`] la llevan dentro, para reconocer los de la de antes.
    generacion: u32,
    /// Dónde está ahora cada canción de la anterior.
    ahora: Vec<u32>,
}

#[derive(Default)]
struct PorGuardar {
    ajustes: bool,
    datos: Option<Instant>,
    en_marcha: bool,
    cerrado: bool,
}

#[derive(Default)]
struct Lectura {
    cola: Cola,
    en_marcha: bool,
}

/// La que suena, para las escuchas.
#[derive(Default)]
pub(crate) struct Oyendo {
    pub ruta: String,
    pub cancion: Song,
    /// Cuándo empezó (Unix) y cuánto se lleva escuchado.
    pub inicio: i64,
    pub oido: f64,
    pub avisada: bool,
    pub enviada: bool,
    /// Cuándo sonó algo por última vez en el PC (ticks UTC; 0 = aún nada).
    pub ultima: i64,
}

pub struct Nucleo {
    pub dir: String,
    pub red: Arc<Net>,
    pub linea: Linea,
    lista: Mutex<Lista>,
    pub(crate) usuario: Mutex<DatosUsuario>,
    pub(crate) ajustes: Mutex<Ajustes>,
    almacen: ajustes::Almacen,
    pub(crate) etiquetas: CacheEtiquetas,
    pub(crate) portadas: Mutex<Arc<Portadas>>,
    pub(crate) sonoridad: Mutex<sonoridad::Almacen>,
    pub(crate) sonoridad_nueva: AtomicBool,
    pub(crate) tempos: Tempos,
    pub(crate) azar: Mutex<Azar>,
    avisar: Box<dyn Fn(Aviso) + Send + Sync>,
    pub(crate) escucha: std::net::IpAddr,
    pub(crate) oyendo: Mutex<Oyendo>,
    /// La lista que suena y si va en aleatorio: de eso depende la normalización «inteligente».
    pub(crate) modo: Mutex<(String, bool)>,
    pub(crate) reproductor: Mutex<Option<Arc<Reproductor>>>,
    pub(crate) scrobbler: OnceLock<Arc<Scrobbler>>,
    pub(crate) discord: OnceLock<DiscordPresence>,
    pub(crate) movil: OnceLock<movil::Servidor>,
    pub(crate) bpm: Arc<OnlineBpmService>,
    pub(crate) vigia: Mutex<Option<crate::vigia::Vigia>>,
    pub(crate) letras: Arc<OnlineLyricsService>,
    lectura: Mutex<Lectura>,
    hay_lectura: Condvar,
    por_guardar: Mutex<PorGuardar>,
    hay_que_guardar: Condvar,
    pub(crate) cerrado: AtomicBool,
    /// La ventana no está a la vista: lo de fondo, en el modo de fondo de Windows.
    pub(crate) en_fondo: AtomicBool,
    pub(crate) escaneando: Mutex<Escaneo>,
    /// Para cancelar una conexión con Last.fm a medias.
    pub(crate) intento_lastfm: AtomicU32,
}

#[derive(Default)]
pub(crate) struct Escaneo {
    pub en_marcha: bool,
    pub otra_vez: bool,
}

impl Nucleo {
    pub(crate) fn nuevo(dir: String, red: Arc<Net>, avisar: Box<dyn Fn(Aviso) + Send + Sync>, escucha: std::net::IpAddr) -> io::Result<Arc<Self>> {
        let (ajustes, almacen) = Ajustes::cargar(&dir);
        let linea = Linea(Arc::new(red::OnlineLibrary::new(red.clone())));
        linea.0.load(fuentes(&ajustes));
        let cubiertas = datos::rutas::unir(&dir, "covers");
        let portadas = Portadas::nuevas(ajustes.custom_covers.iter().flatten(), &cubiertas);
        let camino = datos::rutas::del_disco(&dir);
        Ok(Arc::new(Self {
            lista: Mutex::new(Lista { b: Arc::default(), generacion: 0, ahora: Vec::new() }),
            usuario: Mutex::new(DatosUsuario::cargar(&dir)),
            etiquetas: CacheEtiquetas::nueva(&datos::rutas::unir(&dir, "metadata.json")),
            portadas: Mutex::new(Arc::new(portadas)),
            sonoridad: Mutex::new(sonoridad::Almacen::abrir(&camino)),
            sonoridad_nueva: AtomicBool::new(false),
            tempos: Tempos::abrir(&camino),
            azar: Mutex::new(Azar::nuevo()),
            avisar,
            escucha,
            oyendo: Mutex::default(),
            modo: Mutex::default(),
            reproductor: Mutex::default(),
            scrobbler: OnceLock::new(),
            discord: OnceLock::new(),
            movil: OnceLock::new(),
            bpm: OnlineBpmService::new(red.clone()),
            vigia: Mutex::default(),
            letras: OnlineLyricsService::new(red.clone()),
            lectura: Mutex::default(),
            hay_lectura: Condvar::new(),
            por_guardar: Mutex::default(),
            hay_que_guardar: Condvar::new(),
            cerrado: AtomicBool::new(false),
            en_fondo: AtomicBool::new(false),
            escaneando: Mutex::default(),
            intento_lastfm: AtomicU32::new(0),
            ajustes: Mutex::new(ajustes),
            almacen,
            dir,
            red,
            linea,
        }))
    }

    pub(crate) fn aviso(&self, a: Aviso) {
        if !self.cerrado.load(SeqCst) {
            (self.avisar)(a);
        }
    }

    // ---------- la biblioteca ----------

    /// Cómo se buscan las carátulas de carpetas (con las elegidas a mano).
    pub fn portadas(&self) -> Arc<Portadas> {
        self.portadas.lock().unwrap().clone()
    }
    /// La de ahora. No hay que quedársela: mientras alguien la tenga, cada cambio copia la biblioteca entera.
    pub fn biblioteca(&self) -> Arc<Biblioteca> {
        tomar(&self.lista).b.clone()
    }

    pub(crate) fn cambiar_biblioteca<R>(&self, f: impl FnOnce(&mut Biblioteca) -> R) -> R {
        f(Arc::make_mut(&mut tomar(&self.lista).b))
    }

    /// Cambia la canción de esa ruta (la biblioteca puede ser ya otra).
    pub(crate) fn cambiar_cancion(&self, ruta: &str, f: impl FnOnce(&mut datos::cancion::Cancion)) -> bool {
        self.cambiar_biblioteca(|b| match b.buscar(ruta) {
            Some(i) => {
                f(&mut b.canciones[i as usize]);
                true
            }
            None => false,
        })
    }

    pub(crate) fn poner_biblioteca(&self, b: Biblioteca, ahora: Vec<u32>) {
        let generacion = {
            // el que lee etiquetas no puede ver la biblioteca nueva con la cola de la de antes
            let mut lectura = tomar(&self.lectura);
            lectura.cola.cambiar(&ahora);
            let mut l = tomar(&self.lista);
            l.b = Arc::new(b);
            l.generacion = l.generacion.wrapping_add(1);
            l.ahora = ahora.clone();
            l.generacion
        };
        self.con_reproductor(|r| {
            r.cambiar_ids(move |id| match (id >> 32) as u32 {
                g if g == generacion => id,
                g if g.wrapping_add(1) == generacion => {
                    (generacion as u64) << 32 | ahora.get(id as u32 as usize).copied().unwrap_or(NINGUNA) as u64
                }
                _ => (generacion as u64) << 32 | NINGUNA as u64,
            })
        });
    }

    /// El número con el que el reproductor conoce una canción.
    pub fn id(&self, n: u32) -> Id {
        (tomar(&self.lista).generacion as u64) << 32 | n as u64
    }

    pub fn ids(&self, ns: &[u32]) -> Vec<Id> {
        let g = (tomar(&self.lista).generacion as u64) << 32;
        ns.iter().map(|&n| g | n as u64).collect()
    }

    /// Qué canción es, con la biblioteca en la que vale su número.
    pub fn cancion_de(&self, id: Id) -> Option<(Arc<Biblioteca>, u32)> {
        let l = tomar(&self.lista);
        let g = (id >> 32) as u32;
        let n = if g == l.generacion {
            id as u32
        } else if g.wrapping_add(1) == l.generacion {
            *l.ahora.get(id as u32 as usize)?
        } else {
            return None;
        };
        ((n as usize) < l.b.len()).then(|| (l.b.clone(), n))
    }

    pub(crate) fn con_reproductor<R>(&self, f: impl FnOnce(&Reproductor) -> R) -> Option<R> {
        let r = tomar(&self.reproductor).clone()?;
        Some(f(&r))
    }

    // ---------- guardar ----------

    /// Hay algo nuevo en los datos del usuario, las etiquetas o lo medido: se guarda dentro de un rato.
    pub(crate) fn apuntar(self: &Arc<Self>) {
        let mut p = tomar(&self.por_guardar);
        p.datos.get_or_insert_with(|| Instant::now() + GUARDAR);
        self.guardador(&mut p);
    }

    pub(crate) fn apuntar_ajustes(self: &Arc<Self>) {
        let mut p = tomar(&self.por_guardar);
        p.ajustes = true;
        self.guardador(&mut p);
        self.hay_que_guardar.notify_all();
    }

    /// Un hilo que solo existe mientras quede algo por guardar.
    fn guardador(self: &Arc<Self>, p: &mut PorGuardar) {
        if p.en_marcha || p.cerrado {
            return;
        }
        p.en_marcha = true;
        let n = self.clone();
        hilo("guardar", move || {
            let mut p = tomar(&n.por_guardar);
            while !p.cerrado {
                let falta = p.datos.map(|t| t.saturating_duration_since(Instant::now()));
                if std::mem::take(&mut p.ajustes) {
                    drop(p);
                    n.guardar_ajustes();
                    p = tomar(&n.por_guardar);
                } else if falta == Some(Duration::ZERO) {
                    p.datos = None;
                    drop(p);
                    n.guardar_datos(false);
                    p = tomar(&n.por_guardar);
                } else if let Some(t) = falta {
                    p = n.hay_que_guardar.wait_timeout(p, t).unwrap_or_else(PoisonError::into_inner).0;
                } else {
                    break;
                }
            }
            p.en_marcha = false;
            n.hay_que_guardar.notify_all();
        });
    }

    fn guardar_ajustes(&self) {
        let a = tomar(&self.ajustes).clone();
        if let Err(e) = self.almacen.guardar(&a) {
            self.aviso(Aviso::Nota(format!("No se pudieron guardar los ajustes: {e}")));
        }
    }

    fn guardar_datos(&self, todo: bool) {
        let foto = tomar(&self.usuario).foto(todo);
        if let Some(f) = foto {
            let _ = f.escribir();
        }
        if self.etiquetas.por_guardar() > 0 {
            let _ = self.etiquetas.guardar();
        }
        if self.sonoridad_nueva.swap(false, SeqCst) {
            let _ = tomar(&self.sonoridad).guardar();
        }
        self.tempos.guardar();
    }

    /// Lo último: espera al que esté guardando y lo deja todo escrito.
    pub(crate) fn guardar_y_cerrar(&self) {
        let mut p = tomar(&self.por_guardar);
        p.cerrado = true;
        self.hay_que_guardar.notify_all();
        while p.en_marcha {
            p = self.hay_que_guardar.wait(p).unwrap_or_else(PoisonError::into_inner);
        }
        drop(p);
        self.guardar_ajustes();
        self.guardar_datos(true);
        tomar(&self.lectura).en_marcha = false;
        self.hay_lectura.notify_all();
    }

    // ---------- las etiquetas ----------

    /// Lee las que falten, en un hilo que se va al acabar. `antes`: las de la página que se ve.
    pub(crate) fn leer_etiquetas(self: &Arc<Self>, antes: Option<Vec<u32>>) {
        let mut l = tomar(&self.lectura);
        if let Some(a) = antes {
            l.cola.primero(a);
        }
        if l.en_marcha {
            self.hay_lectura.notify_all();
            return;
        }
        l.en_marcha = true;
        let n = self.clone();
        hilo("etiquetas", move || n.lector());
    }

    fn lector(self: Arc<Self>) {
        let mut avisado = Instant::now();
        let mut nuevas = false;
        loop {
            audio::analisis::ceder(self.en_fondo.load(SeqCst));
            let mut l = tomar(&self.lectura);
            if self.cerrado.load(SeqCst) {
                return;
            }
            // con el cerrojo de la lectura cogido, la biblioteca no cambia de números (poner_biblioteca lo espera)
            let b = self.biblioteca();
            let toca = l.cola.siguiente(&b);
            if nuevas && !matches!(toca, Toca::Leer(_)) {
                nuevas = false;
                drop((l, b));
                self.etiquetas_nuevas();
                continue;
            }
            match toca {
                Toca::Leer(id) => {
                    drop(l);
                    if nuevas && avisado.elapsed() >= JUNTAR {
                        avisado = Instant::now();
                        self.etiquetas_nuevas();
                    }
                    let (ruta, c) = (b.ruta(id), *b.cancion(id));
                    let meta = if c.es(marca::EN_LINEA) { datos::etiquetas::de_ruta(&ruta, &self.linea) } else { datos::etiquetas::de_camino(&b.camino(id)) };
                    drop(b);
                    if let Some(m) = &meta {
                        self.etiquetas.poner(&ruta, c.tam, c.modificada, m.clone());
                    }
                    let mut l = tomar(&self.lectura);
                    self.cambiar_biblioteca(|b| {
                        // puede ser otra que la de antes de leer
                        if let Some(id) = b.buscar(&ruta) {
                            l.cola.leida(b, id, meta.as_ref());
                        }
                    });
                    nuevas = true;
                }
                Toca::Esperar(t) => {
                    drop(b);
                    drop(self.hay_lectura.wait_timeout(l, t));
                }
                Toca::Nada => {
                    l.en_marcha = false;
                    return;
                }
            }
        }
    }

    fn etiquetas_nuevas(self: &Arc<Self>) {
        if let Some(m) = self.movil.get() {
            m.invalidar();
        }
        self.bpm.wake();
        self.calcular_tempos();
        self.apuntar();
        self.aviso(Aviso::Etiquetas);
    }

    /// Vuelve a leer una ahora mismo (p. ej. la que suena, que estaba solo en la nube). Tarda: es para hilos de fondo.
    pub(crate) fn releer(self: &Arc<Self>, ruta: &str) {
        let Some((c, camino)) = ({
            let b = self.biblioteca();
            b.buscar(ruta).map(|i| (*b.cancion(i), b.camino(i)))
        }) else {
            return;
        };
        let meta = datos::etiquetas::de_ruta(ruta, &self.linea);
        let nube = !c.es(marca::EN_LINEA) && datos::onedrive::en_la_nube(&camino);
        if let Some(m) = &meta {
            self.etiquetas.poner(ruta, c.tam, c.modificada, m.clone());
        }
        self.cambiar_biblioteca(|b| {
            if let Some(i) = b.buscar(ruta) {
                datos::cola::releida(b, i, meta.as_ref(), nube);
            }
        });
        self.etiquetas_nuevas();
        self.con_reproductor(|r| r.refrescar_controles());
        self.a_discord();
    }
}

pub(crate) fn fuentes(a: &Ajustes) -> Vec<red::OnlineSource> {
    let una = |f: &ajustes::CarpetaEnLinea| red::OnlineSource { id: f.id.clone(), name: f.name.clone(), url: f.url.clone(), enabled: f.enabled };
    a.online_sources.iter().flatten().map(una).collect()
}

/// Una canción como la quiere `red`.
pub(crate) fn para_red(b: &Biblioteca, n: u32) -> Song {
    let c = b.cancion(n);
    Song {
        path: b.ruta(n),
        title: b.textos.ver(c.titulo).into(),
        artist: b.artista(n).into(),
        album: b.album(n).into(),
        album_artist: b.textos.ver(c.artista_album).into(),
        duration: c.segundos(),
        track_number: c.pista,
        metadata_loaded: c.es(marca::LEIDA),
        is_cloud: c.es(marca::NUBE),
        tag_bpm: c.bpm_etiqueta as u32,
    }
}
