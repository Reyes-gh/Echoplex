//! La [`Casa`]: abrir, dar órdenes y cerrar.

use crate::vigia::{Cambio, Vigia};
use crate::musica::Musica;
use crate::nucleo::{Escaneo, Nucleo, fuentes, hilo, para_red, tomar};
use crate::{Aviso, cuentas, tempo};
use audio::analisis::MedirBiblioteca;
use audio::dispositivo::Sistema;
use audio::ecualizador;
use audio::origen::Origen;
use audio::reproductor::{Repetir, Reproductor};
use datos::ajustes::{Ajustes, CarpetaEnLinea, carpeta_de_datos};
use datos::biblioteca::{Biblioteca, Carga, montar};
use datos::cancion::marca;
use datos::usuario::DatosUsuario;
use datos::{escaneo, etiquetas, listas, rutas};
use movil::fuera::{Nodo, Paquete, direccion_fuera};
use red::discord::Show;
use red::{Cancel, Config, DiscordPresence, Net, OnlineLog, Scrobbler, Service, Sites};
use std::collections::HashSet;
use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

/// Como mucho 10 segundos de fundido, como en Ajustes.
const FUNDIDO_MAX: f64 = 10.0;
/// Las que se añaden detrás de la elegida al pedir una radio.
const DE_RADIO: usize = 40;

/// Cómo se abre. Lo de serie es lo de verdad; las pruebas cambian lo que toque.
pub struct Opciones {
    /// Vacía: la de siempre (o la de ECHOPLEX_DATA).
    pub datos: Option<String>,
    /// Ver [`Config::online_names`].
    pub nombres_en_linea: Option<String>,
    /// La carpeta del programa (donde puede estar el paquete fuera de casa).
    pub programa: PathBuf,
    pub version: (u32, u32, u32),
    pub sitios: Sites,
    /// Dónde escucha el servidor del móvil.
    pub escucha: IpAddr,
    /// Otra tarjeta de sonido.
    pub sistema: Option<Arc<dyn Sistema>>,
}

impl Opciones {
    pub fn nuevas(version: (u32, u32, u32)) -> Self {
        let programa = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_owned())).unwrap_or_default();
        Self { datos: None, nombres_en_linea: None, programa, version, sitios: Sites::default(), escucha: Ipv4Addr::UNSPECIFIED.into(), sistema: None }
    }
}

struct Fuera {
    nodo: Nodo,
    paquete: Paquete,
    puerto: Mutex<Option<u16>>,
}

/// Todo Echoplex menos la ventana. Al soltarla se cierra ([`Casa::cerrar`]).
pub struct Casa {
    n: Arc<Nucleo>,
    fuera: Arc<Fuera>,
    midiendo: Mutex<Option<MedirBiblioteca>>,
    anadiendo: Arc<AtomicBool>,
    refrescando: Arc<AtomicBool>,
}

/// Lo que se puede preguntar (biblioteca, portadas, letras, contextos…) está en el [`Nucleo`]. Para usarlo desde un hilo de
/// fondo: [`Casa::nucleo`].
impl Deref for Casa {
    type Target = Arc<Nucleo>;
    fn deref(&self) -> &Arc<Nucleo> {
        &self.n
    }
}

impl Casa {
    /// Abre los datos y lo pone todo en marcha según los ajustes. Vuelve enseguida: la biblioteca llega con
    /// [`Aviso::Biblioteca`], con la última canción ya preparada.
    pub fn abrir(o: Opciones, avisar: impl Fn(Aviso) + Send + Sync + 'static) -> io::Result<Self> {
        audio::com::asegurar();
        let dir = o.datos.unwrap_or_else(carpeta_de_datos);
        // tal cual, sin el prefijo de las rutas largas: de aquí salen las de las canciones en línea, que se guardan
        let camino = PathBuf::from(&dir);
        std::fs::create_dir_all(rutas::del_disco(&dir))?;
        let registro = OnlineLog::new(&camino);
        let trace: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |l: &str| registro.write(l));
        let red = Net::new(Config { trace: Some(trace), sites: o.sitios, online_names: o.nombres_en_linea, ..Config::new(&camino, o.version) });
        let version = red.version_text();
        let n = Nucleo::nuevo(dir, red.clone(), Box::new(avisar), o.escucha)?;

        let debil = Arc::downgrade(&n);
        let del_rep = move |a| {
            if let Some(n) = debil.upgrade() {
                n.del_reproductor(a);
            }
        };
        let musica = Arc::new(Musica(Arc::downgrade(&n)));
        let r = match o.sistema {
            Some(s) => Reproductor::con_sistema(musica, s, del_rep)?,
            None => Reproductor::nuevo(musica, del_rep)?,
        };
        *tomar(&n.reproductor) = Some(Arc::new(r));

        let a = tomar(&n.ajustes).clone();
        let _ = n.scrobbler.set(Scrobbler::new(red.clone(), cuentas::de_ajustes(&a), Box::new(cuentas::Avisos(Arc::downgrade(&n)))));
        let (d1, d2) = (Arc::downgrade(&n), Arc::downgrade(&n));
        let portada = move |c: &red::Song| {
            let n = d1.upgrade()?;
            let b = n.biblioteca();
            n.portada_original(&b, b.buscar(&c.path)?)
        };
        let estado = move |t: &str| {
            if let Some(n) = d2.upgrade() {
                n.aviso(Aviso::Discord(t.into()));
            }
        };
        if let Ok(d) = DiscordPresence::new(red, Arc::new(portada), Box::new(estado)) {
            let _ = n.discord.set(d);
        }
        let d = Arc::downgrade(&n);
        let nodo = Nodo::new(move |e| {
            if let Some(n) = d.upgrade() {
                n.aviso(Aviso::Tailscale(e));
            }
        });
        let fuera = Fuera { nodo, paquete: Paquete::new(&camino, o.programa, version), puerto: Mutex::new(None) };
        let casa = Self {
            n,
            fuera: Arc::new(fuera),
            midiendo: Mutex::new(None),
            anadiendo: Arc::default(),
            refrescando: Arc::default(),
        };
        // de los ajustes de fábrica a los suyos: se aplica todo lo que cambie
        casa.aplicar(None, &a);
        let n = casa.n.clone();
        let refrescando = casa.refrescando.clone();
        hilo("biblioteca", move || {
            n.recargar(true);
            n.refrescar_en_linea(false, &refrescando);
        });
        Ok(casa)
    }

    pub fn nucleo(&self) -> Arc<Nucleo> {
        self.n.clone()
    }

    /// Para todo y lo guarda.
    pub fn cerrar(self) {}

    fn al_cerrar(&mut self) {
        let n = &self.n;
        *tomar(&self.midiendo) = None;
        n.dejar_tempo_en_linea();
        // el reproductor, lo primero: al cerrarse cuenta lo último escuchado y termina lo que se le haya pedido
        // (la ventana lo sigue teniendo cogido: se cierra sin esperar a que lo suelte)
        let r = tomar(&n.reproductor).take();
        let estado = r.and_then(|r| r.cerrar());
        if let Some(e) = estado {
            let ruta = e.actual.and_then(|id| n.ruta_de(id));
            let mut a = tomar(&n.ajustes);
            a.volume = (e.volumen as f64 * 1e4).round() / 1e4;
            a.shuffle = e.aleatorio;
            a.repeat = match e.repetir {
                Repetir::No => 0,
                Repetir::Todo => 1,
                Repetir::Una => 2,
            };
            a.auto_radio = e.radio_automatica;
            a.exclusive_mode = e.exclusivo;
            a.exclusive_device_id = e.dispositivo_exclusivo;
            if ruta.is_some() {
                a.last_song = ruta;
                a.last_context = Some(e.contexto).filter(|c| !c.is_empty());
            }
        }
        n.cerrado.store(true, SeqCst);
        *tomar(&n.vigia) = None;
        n.bpm.stop();
        if let Some(s) = n.movil.get() {
            s.parar();
        }
        self.fuera.nodo.parar();
        if let Some(d) = n.discord.get() {
            d.stop();
        }
        if let Some(s) = n.scrobbler.get() {
            s.stop();
        }
        n.guardar_y_cerrar();
    }

    // ---------- ajustes ----------

    pub fn ajustes(&self) -> Ajustes {
        tomar(&self.n.ajustes).clone()
    }

    /// Cambia ajustes: se guardan y se aplica lo que haya cambiado (volumen, ecualizador, Discord, móvil, carpetas…).
    pub fn cambiar_ajustes(&self, f: impl FnOnce(&mut Ajustes)) {
        let (antes, ahora) = {
            let mut a = tomar(&self.n.ajustes);
            let antes = a.clone();
            f(&mut a);
            a.crossfade = a.crossfade.clamp(0.0, FUNDIDO_MAX);
            a.remote_port = a.remote_port.clamp(1024, 65535);
            (antes, a.clone())
        };
        if antes == ahora {
            return;
        }
        self.n.apuntar_ajustes();
        self.aplicar(Some(&antes), &ahora);
    }

    fn aplicar(&self, antes: Option<&Ajustes>, a: &Ajustes) {
        let n = &self.n;
        macro_rules! cambia {
            ($($campo:ident),+) => { antes.is_none_or(|x| $(x.$campo != a.$campo)||+) };
        }
        n.con_reproductor(|r| {
            if cambia!(volume) {
                r.poner_volumen(a.volume as f32);
            }
            if cambia!(shuffle) {
                r.poner_aleatorio(a.shuffle);
            }
            if cambia!(repeat) {
                r.poner_repetir(match a.repeat.clamp(0, 2) {
                    0 => Repetir::No,
                    1 => Repetir::Todo,
                    _ => Repetir::Una,
                });
            }
            if cambia!(auto_radio) {
                r.poner_radio_automatica(a.auto_radio);
            }
            if cambia!(exclusive_mode, exclusive_device_id) {
                r.poner_exclusivo(a.exclusive_mode, a.exclusive_device_id.clone());
            }
            if cambia!(crossfade, crossfade_same_album) {
                r.poner_fundido(a.crossfade.clamp(0.0, FUNDIDO_MAX), a.crossfade_same_album);
            }
            if cambia!(eq_enabled, eq_gains, eq_preamp, eq_auto_headroom) {
                let g = a.eq_gains.as_deref().unwrap_or(&[]);
                r.poner_ecualizador(&ecualizador::Ajustes::nuevos(a.eq_enabled, g, a.eq_preamp, a.eq_auto_headroom));
            }
            if antes.is_some() && cambia!(normalization) {
                r.refrescar_ganancia();
            }
        });
        if let Some(d) = n.discord.get() {
            if cambia!(discord_show) {
                d.set_show(match a.discord_show.as_str() {
                    "title" => Show::Title,
                    "app" => Show::App,
                    _ => Show::Artist,
                });
            }
            if cambia!(discord_play_state) {
                d.set_show_play_state(a.discord_play_state);
            }
            if cambia!(discord_upload_command, discord_manual_covers) {
                let orden = a.discord_upload_command.as_deref();
                d.set_upload_command(orden);
                d.set_manual_covers(a.discord_manual_covers.unwrap_or(orden.is_some_and(|c| !c.trim().is_empty())));
            }
            if antes.map_or(a.discord_presence, |x| x.discord_presence != a.discord_presence) {
                d.set_enabled(a.discord_presence);
                n.a_discord();
            }
        }
        if antes.map_or(a.remote_enabled, |x| {
            (x.remote_enabled, x.remote_port, x.remote_tailscale) != (a.remote_enabled, a.remote_port, a.remote_tailscale)
        }) {
            // abrir el puerto puede hacer esperar
            let (n, f) = (n.clone(), self.fuera.clone());
            hilo("móvil", move || {
                n.aplicar_movil();
                f.aplicar(&n);
            });
        } else if let Some(s) = n.movil.get().filter(|_| cambia!(remote_user, remote_away_kbps)) {
            s.ajustar(|x| (x.usuario, x.kbps_fuera) = (a.remote_user.clone(), a.remote_away_kbps.max(0) as u32));
        }
        // lo que sigue lo hace la propia carga al abrir
        let Some(antes) = antes else { return };
        if (antes.prefer_file_name, &antes.folder_file_names) != (a.prefer_file_name, &a.folder_file_names) {
            let excepciones = a.excepciones();
            n.cambiar_biblioteca(|b| b.aplicar_nombres(a.prefer_file_name, &excepciones));
            n.con_reproductor(|r| r.refrescar_controles());
            n.a_discord();
        }
        if antes.custom_covers != a.custom_covers {
            n.poner_portadas(a);
        }
        if con_bpm(antes) != con_bpm(a) {
            let (deezer, propio) = con_bpm(a);
            n.bpm.set_enabled(deezer);
            if con_bpm(antes).1 != propio {
                let n = n.clone();
                hilo("bpm", move || n.poner_tempos(propio));
            }
        }
        if antes.online_sources != a.online_sources {
            n.linea.0.load(fuentes(a));
        }
        if antes.music_roots != a.music_roots || antes.online_sources != a.online_sources {
            self.reescanear();
        }
    }

    /// La ventana está escondida o minimizada: lo de fondo gasta aún menos.
    pub fn en_segundo_plano(&self, si: bool) {
        self.n.en_fondo.store(si && tomar(&self.n.ajustes).light_when_away, SeqCst);
    }

    // ---------- biblioteca ----------

    /// Vuelve a mirar las carpetas de música (canciones nuevas, borradas o movidas).
    pub fn reescanear(&self) {
        let n = self.n.clone();
        hilo("biblioteca", move || n.recargar(false));
    }

    /// Las canciones que se ven ahora: sus etiquetas y su BPM, por delante.
    pub fn a_la_vista(&self, canciones: &[u32]) {
        self.n.leer_etiquetas(Some(canciones.to_vec()));
        if self.n.bpm.enabled() {
            self.n.bpm.prioritize(canciones.iter().map(|&i| i as usize).collect());
        }
    }

    /// Lee los datos del usuario (favoritas, playlists, escuchas) sin cambiarlos.
    pub fn con_usuario<R>(&self, f: impl FnOnce(&DatosUsuario) -> R) -> R {
        f(&tomar(&self.n.usuario))
    }

    /// Los cambia. Se guardan solos.
    pub fn cambiar_usuario<R>(&self, f: impl FnOnce(&mut DatosUsuario, &Biblioteca) -> R) -> R {
        let b = self.n.biblioteca();
        let r = f(&mut tomar(&self.n.usuario), &b);
        drop(b);
        self.n.apuntar();
        r
    }

    /// Pone o quita la marca de favorita.
    pub fn favorita(&self, cancion: u32, si: bool) {
        let ruta = self.n.biblioteca().ruta(cancion);
        tomar(&self.n.usuario).poner_favorita(&ruta, si);
        self.n.cambiar_cancion(&ruta, |c| c.poner(marca::FAVORITA, si));
        self.n.apuntar();
    }

    // ---------- sonar ----------

    /// El reproductor, para las órdenes sueltas (pausar, siguiente, saltar…). No hay que quedárselo.
    pub fn reproductor(&self) -> Arc<Reproductor> {
        tomar(&self.n.reproductor).clone().expect("solo falta al cerrar")
    }

    /// Hace sonar una lista (ver [`Nucleo::canciones_de_contexto`]) desde esa canción; sin ella, desde el principio (o por
    /// una cualquiera, en aleatorio). `false` si está vacía o no existe.
    pub fn sonar(&self, contexto: &str, desde: Option<u32>) -> bool {
        let Some(v) = self.n.canciones_de_contexto(contexto) else { return false };
        let inicio = desde.and_then(|d| v.iter().position(|&i| i == d));
        self.sonar_canciones(contexto, &self.n.nombre_de_contexto(contexto), &v, inicio)
    }

    /// Igual, con las canciones en el orden en que se ven.
    pub fn sonar_canciones(&self, contexto: &str, nombre: &str, canciones: &[u32], inicio: Option<usize>) -> bool {
        if canciones.is_empty() {
            return false;
        }
        self.n.con_reproductor(|r| {
            // antes de que pida la canción: de la lista depende su volumen
            *tomar(&self.n.modo) = (contexto.into(), r.estado().aleatorio);
            r.sonar_lista(contexto, nombre, self.n.ids(canciones), inicio);
        });
        true
    }

    /// Una radio con canciones parecidas a esta.
    pub fn radio(&self, cancion: u32) {
        let b = self.n.biblioteca();
        let mut v = vec![cancion];
        v.extend(listas::radio(&b, &tomar(&self.n.usuario), cancion, &[cancion], DE_RADIO, &mut tomar(&self.n.azar)));
        self.sonar_canciones(&format!("radio:{}", b.ruta(cancion)), &format!("Radio · {}", b.titulo(cancion)), &v, Some(0));
    }

    /// Mide en segundo plano el volumen de las del PC que no lo traen en sus etiquetas. Da cuántas faltan; llamar otra vez lo
    /// para (y da 0).
    pub fn medir_biblioteca(&self) -> u32 {
        let mut m = tomar(&self.midiendo);
        if m.take().is_some() {
            return 0;
        }
        let n = self.n.clone();
        let b = n.biblioteca();
        let falta = |n: &Nucleo, b: &Biblioteca, i: u32| {
            let c = b.cancion(i);
            c.ganancia.is_nan() && !c.es(marca::NUBE) && !c.es(marca::EN_LINEA) && n.medida(b, i).is_none()
        };
        let pendientes: Vec<String> = (0..b.len() as u32).filter(|&i| falta(&n, &b, i)).map(|i| b.ruta(i)).collect();
        drop(b);
        let total = pendientes.len() as u32;
        if total == 0 {
            return 0;
        }
        let mut v = pendientes.into_iter();
        let siguiente = move || v.next().map(|r| (r.clone(), Origen::archivo(rutas::del_disco(&r))));
        let hechas = AtomicU32::new(0);
        let (n1, n2, n3) = (n.clone(), n.clone(), n);
        let hecha = move |ruta: String, medida| {
            if let Some(m) = medida {
                n1.medida_nueva(&ruta, m);
            }
            n1.aviso(Aviso::Midiendo { hechas: hechas.fetch_add(1, SeqCst) + 1, acabado: false });
        };
        let acabado = move |hechas| n2.aviso(Aviso::Midiendo { hechas, acabado: true });
        *m = MedirBiblioteca::empezar(siguiente, hecha, acabado, move || n3.en_fondo.load(SeqCst)).ok();
        total
    }

    /// Cuántas saben ya su volumen: por sus etiquetas, medidas por Echoplex, y el total.
    pub fn resumen_volumen(&self) -> (usize, usize, usize) {
        let b = self.n.biblioteca();
        let (mut etiquetas, mut medidas) = (0, 0);
        for i in 0..b.len() as u32 {
            if !b.cancion(i).ganancia.is_nan() { etiquetas += 1 } else if self.n.medida(&b, i).is_some() { medidas += 1 }
        }
        (etiquetas, medidas, b.len())
    }

    // ---------- carpetas en línea ----------

    /// Busca las canciones de una dirección (Drive, OneDrive o una web) y la añade. Cuenta cómo va con [`Aviso::EnLinea`] y,
    /// si falla, con [`Aviso::Nota`].
    pub fn anadir_en_linea(&self, url: &str, nombre: &str) {
        let (url, nombre) = (url.trim().to_owned(), nombre.trim());
        let nombre = if nombre.is_empty() { "Carpeta en línea" } else { nombre }.to_owned();
        let n = self.n.clone();
        if n.linea.0.sources().iter().any(|s| s.url.eq_ignore_ascii_case(&url)) {
            return n.aviso(Aviso::Nota("Esa carpeta en línea ya está en tu biblioteca".into()));
        }
        if self.anadiendo.swap(true, SeqCst) {
            return n.aviso(Aviso::Nota("Ya se está añadiendo otra carpeta en línea: espera a que termine".into()));
        }
        let anadiendo = self.anadiendo.clone();
        hilo("carpeta en línea", move || {
            let decir = |texto: Option<String>| n.aviso(Aviso::EnLinea { id: String::new(), ocupada: texto.is_some(), texto });
            decir(Some("Buscando canciones…".into()));
            let progreso = |van: usize, carpeta: &str| {
                let punto = if carpeta.is_empty() { "" } else { " · " };
                decir(Some(format!("Buscando canciones… {van}{punto}{carpeta}")));
            };
            match n.linea.0.list(&url, &progreso, &Cancel::new()) {
                Ok(indice) => {
                    let id = movil::emparejar::nueva_clave().bytes().take(12).map(|c| char::from(b"0123456789abcdef"[c as usize % 16])).collect();
                    let s = red::OnlineSource { id, name: nombre, url, enabled: true };
                    n.linea.0.add(s);
                    // con lo que se le haya puesto al añadirla
                    if let Some(s) = n.linea.0.sources().last() {
                        n.linea.0.set_index(s, indice);
                    }
                    n.guardar_fuentes();
                    n.recargar(false);
                }
                Err(e) => n.aviso(Aviso::Nota(format!("No se pudo leer la dirección: {e}"))),
            }
            decir(None);
            anadiendo.store(false, SeqCst);
        });
    }

    /// La quita de la biblioteca (en la nube no se toca nada).
    pub fn quitar_en_linea(&self, id: &str) {
        let Some(s) = self.n.linea.0.sources().into_iter().find(|s| s.id == id) else { return };
        self.n.linea.0.forget(&s);
        self.n.guardar_fuentes();
        self.reescanear();
    }

    /// Conectada o no: sin conectar sigue en el árbol, pero sin canciones y sin pedir nada a internet.
    pub fn conectar_en_linea(&self, id: &str, si: bool) {
        self.cambiar_ajustes(|a| {
            if let Some(f) = a.online_sources.iter_mut().flatten().find(|f| f.id == id) {
                f.enabled = si;
            }
        });
        if si {
            self.refrescar_en_linea(false);
        }
    }

    /// Mira si hay cambios en las carpetas en línea. `todo`: recorrerlas enteras aunque digan que no ha cambiado nada.
    pub fn refrescar_en_linea(&self, todo: bool) {
        let (n, r) = (self.n.clone(), self.refrescando.clone());
        hilo("carpetas en línea", move || n.refrescar_en_linea(todo, &r));
    }

    // ---------- cuentas y Discord ----------

    pub fn conectar_lastfm(&self, clave: &str, secreto: &str) {
        self.n.conectar_lastfm(clave, secreto);
    }

    pub fn conectar_listenbrainz(&self, ficha: &str) {
        self.n.conectar_listenbrainz(ficha);
    }

    pub fn desconectar(&self, s: Service) {
        self.n.desconectar_cuenta(s, true);
    }

    /// Las escuchas sin enviar y el último problema.
    pub fn escuchas_pendientes(&self) -> (usize, Option<String>) {
        self.n.scrobbler.get().map_or((0, None), |s| (s.pending_count(), s.last_error()))
    }

    pub fn enviar_pendientes(&self) {
        self.n.enviar_pendientes();
    }

    /// Vuelve a subir las carátulas de estas canciones para Discord. Tarda: desde un hilo de fondo.
    pub fn subir_caratulas(&self, canciones: &[u32]) -> Result<(usize, usize), String> {
        let b = self.n.biblioteca();
        let v: Vec<_> = canciones.iter().map(|&i| Arc::new(para_red(&b, i))).collect();
        drop(b);
        let d = self.n.discord.get().ok_or("Discord no está disponible")?;
        d.refresh_covers(&v).map_err(|e| e.to_string())
    }

    // ---------- fuera de casa ----------

    pub fn tailscale(&self) -> movil::fuera::Estado {
        self.fuera.nodo.estado()
    }

    /// ¿Está descargado el paquete fuera de casa?
    pub fn tailscale_instalado(&self) -> bool {
        self.fuera.paquete.ejecutable().is_some()
    }

    /// Lo descarga y, al acabar, arranca y pide iniciar sesión.
    pub fn descargar_tailscale(&self) {
        let (n, f) = (self.n.clone(), self.fuera.clone());
        hilo("fuera de casa", move || {
            let progreso = |p: f64| n.aviso(Aviso::Nota(format!("Descargando el paquete fuera de casa… {:.0} %", p * 100.0)));
            let r = f.paquete.descargar(&Cancel::new(), &progreso, &|| f.nodo.parar());
            *tomar(&f.puerto) = None;
            match r {
                Ok(()) => f.entrar(&n),
                Err(e) => {
                    n.aviso(Aviso::Nota(e));
                    f.aplicar(&n);
                }
            }
        });
    }

    /// Lo enciende y pide iniciar sesión: el enlace llega en [`Aviso::Tailscale`].
    pub fn entrar_en_tailscale(&self) {
        let (n, f) = (self.n.clone(), self.fuera.clone());
        hilo("fuera de casa", move || f.entrar(&n));
    }

    pub fn salir_de_tailscale(&self) {
        self.fuera.nodo.cerrar_sesion();
    }

    /// Lo apaga y lo quita, con su sesión.
    pub fn quitar_tailscale(&self) {
        self.cambiar_ajustes(|a| a.remote_tailscale = false);
        let f = self.fuera.clone();
        hilo("fuera de casa", move || {
            f.nodo.parar();
            f.nodo.esperar();
            f.paquete.quitar();
        });
    }

    /// La dirección del móvil fuera de casa, y si hay un Tailscale instalado pero parado. Tarda: desde un hilo de fondo.
    pub fn direccion_fuera(&self) -> (Option<String>, bool) {
        direccion_fuera(&self.fuera.nodo, tomar(&self.n.ajustes).remote_port as u16, &Cancel::new())
    }

    /// Lo mismo, desde un hilo suyo.
    pub fn direccion_fuera_luego(&self, tras: impl FnOnce((Option<String>, bool)) + Send + 'static) {
        let (f, puerto) = (self.fuera.clone(), tomar(&self.n.ajustes).remote_port as u16);
        hilo("fuera de casa", move || tras(direccion_fuera(&f.nodo, puerto, &Cancel::new())));
    }
}

impl Drop for Casa {
    fn drop(&mut self) {
        self.al_cerrar();
    }
}

impl Fuera {
    /// Lo arranca o lo para según los ajustes.
    fn aplicar(&self, n: &Nucleo) {
        let (si, puerto) = {
            let a = tomar(&n.ajustes);
            (a.remote_enabled && a.remote_tailscale, a.remote_port as u16)
        };
        let mut antes = tomar(&self.puerto);
        if si && self.paquete.ejecutable().is_some() && !n.cerrado.load(SeqCst) {
            if !self.nodo.en_marcha() || *antes != Some(puerto) {
                *antes = Some(puerto);
                let equipo = std::env::var("COMPUTERNAME").unwrap_or_default();
                self.nodo.arrancar(&self.paquete, puerto, &movil::emparejar::nombre_tailscale(&equipo));
            }
        } else {
            *antes = None;
            self.nodo.parar();
        }
    }

    fn entrar(&self, n: &Arc<Nucleo>) {
        let sin_servidor = {
            let mut a = tomar(&n.ajustes);
            a.remote_tailscale = true;
            !std::mem::replace(&mut a.remote_enabled, true)
        };
        n.apuntar_ajustes();
        if sin_servidor {
            n.aplicar_movil();
        }
        if self.nodo.en_marcha() {
            self.nodo.iniciar_sesion();
        } else {
            self.aplicar(n);
        }
    }
}

/// (el de Deezer, el que se calcula aquí). Sin la columna a la vista, ninguno.
fn con_bpm(a: &Ajustes) -> (bool, bool) {
    let se_ve = !a.hidden_columns.iter().flatten().any(|c| c == "bpm");
    (a.bpm_from_deezer && se_ve, a.bpm_from_audio && se_ve)
}

impl Nucleo {
    fn poner_portadas(&self, a: &Ajustes) {
        let nuevas = datos::portadas::Portadas::nuevas(a.custom_covers.iter().flatten(), &rutas::unir(&self.dir, "covers"));
        *tomar(&self.portadas) = Arc::new(nuevas);
    }

    fn guardar_fuentes(self: &Arc<Self>) {
        {
            let mut a = tomar(&self.ajustes);
            let antes = a.online_sources.take().unwrap_or_default();
            let v: Vec<CarpetaEnLinea> = self
                .linea
                .0
                .sources()
                .into_iter()
                .map(|s| {
                    let otros = antes.iter().find(|f| f.id == s.id).map(|f| f.otros.clone()).unwrap_or_default();
                    CarpetaEnLinea { id: s.id, name: s.name, url: s.url, enabled: s.enabled, otros }
                })
                .collect();
            a.online_sources = Some(v).filter(|v| !v.is_empty());
        }
        self.apuntar_ajustes();
    }

    /// Recorre las carpetas y monta la biblioteca. Si ya hay uno en ello, al acabar da otra vuelta.
    pub(crate) fn recargar(self: &Arc<Self>, primera: bool) {
        {
            let mut e = tomar(&self.escaneando);
            if e.en_marcha {
                e.otra_vez = true;
                return;
            }
            e.en_marcha = true;
        }
        let mut primera = primera;
        loop {
            self.recargar_una(primera);
            primera = false;
            let mut e = tomar(&self.escaneando);
            if !std::mem::take(&mut e.otra_vez) || self.cerrado.load(SeqCst) {
                *e = Escaneo::default();
                return;
            }
        }
    }

    fn recargar_una(self: &Arc<Self>, primera: bool) {
        let raices: Vec<String> = {
            let a = tomar(&self.ajustes);
            let del_pc = a.music_roots.iter().filter(|r| !self.linea.0.is_online(r)).cloned();
            del_pc.chain(self.linea.0.sources().iter().map(|s| self.linea.0.root_path(s))).collect()
        };
        let Some(r) = escaneo::recorrer(&raices, &self.linea, &mut |_| !self.cerrado.load(SeqCst)) else { return };
        let antes = self.biblioteca();
        let carga = montar(r, (!primera).then_some(&*antes), &self.etiquetas, &self.linea, &mut |p| etiquetas::de_camino(p));
        drop(antes);
        let ahora = match carga {
            Carga::Igual { nube } => {
                self.cambiar_biblioteca(|b| {
                    for (i, si) in nube {
                        if let Some(c) = b.canciones.get_mut(i as usize) {
                            c.poner(marca::NUBE, si);
                        }
                    }
                });
                self.vigilar();
                self.leer_etiquetas(None);
                return self.aviso(Aviso::SinCambios);
            }
            Carga::Nueva { mut biblioteca, ahora } => {
                // lo que haya cambiado mientras se montaba
                let (general, excepciones) = {
                    let a = tomar(&self.ajustes);
                    (a.prefer_file_name, a.excepciones())
                };
                biblioteca.aplicar_nombres(general, &excepciones);
                {
                    let u = tomar(&self.usuario);
                    biblioteca.aplicar_favoritas(u.favoritas());
                    self.poner_biblioteca(*biblioteca, ahora.clone());
                }
                ahora
            }
        };
        if let Some(m) = self.movil.get() {
            m.invalidar();
        }
        self.vigilar();
        self.refrescar_inteligentes();
        let (deezer, propio) = con_bpm(&tomar(&self.ajustes));
        if primera {
            self.reanudar();
        }
        self.bpm.start(Arc::new(tempo::ParaBpm(Arc::downgrade(self))), deezer);
        self.poner_tempos(propio);
        self.aviso(Aviso::Biblioteca { ahora: ahora.into() });
        self.leer_etiquetas(None);
    }

    /// Que se entere solo de lo que cambie en las carpetas que hay ahora. Si ya las vigila, no se toca: rehacerlo perdería lo que pase entretanto.
    fn vigilar(self: &Arc<Self>) {
        let raices: Vec<String> = {
            let b = self.biblioteca();
            b.presentes().iter().map(|r| b.ruta_carpeta(*r)).filter(|r| !self.linea.0.is_online(r)).collect()
        };
        let mut v = tomar(&self.vigia);
        if self.cerrado.load(SeqCst) || v.as_ref().is_some_and(|v| v.raices == raices) {
            return;
        }
        *v = None;
        if raices.is_empty() {
            return;
        }
        let n = Arc::downgrade(self);
        *v = Vigia::nueva(raices, move |c| {
            let Some(n) = n.upgrade() else { return };
            match c {
                Cambio::Imagen(d) => {
                    if let Some(m) = n.movil.get() {
                        m.invalidar();
                    }
                    n.aviso(Aviso::Imagen(d));
                }
                Cambio::Canciones { perdida } => {
                    if perdida {
                        *tomar(&n.vigia) = None;
                    }
                    hilo("biblioteca", move || n.recargar(false));
                }
            }
        });
    }

    /// Rehace una playlist inteligente (al abrirla, al sonar, o con `nuevas` reglas).
    pub fn refrescar_lista(self: &Arc<Self>, id: &str, nuevas: bool) {
        let b = self.biblioteca();
        if listas::refrescar(&b, &mut tomar(&self.usuario), id, nuevas, &mut tomar(&self.azar)) {
            self.apuntar();
        }
    }
    /// Cuántas canciones darían ahora esas reglas.
    pub fn cuantas_darian(&self, r: &listas::Reglas) -> usize {
        r.canciones(&self.biblioteca(), &tomar(&self.usuario), &mut tomar(&self.azar)).len()
    }

    fn refrescar_inteligentes(self: &Arc<Self>) {
        let b = self.biblioteca();
        let mut u = tomar(&self.usuario);
        let ids: Vec<String> = u.playlists().iter().filter(|p| p.reglas.is_some()).map(|p| p.id.clone()).collect();
        let mut azar = tomar(&self.azar);
        if ids.iter().fold(false, |c, id| listas::refrescar(&b, &mut u, id, false, &mut azar) || c) {
            drop((u, azar));
            self.apuntar();
        }
    }

    /// Deja preparada la última canción de la otra vez, en su lista.
    fn reanudar(self: &Arc<Self>) {
        let (ultima, contexto) = {
            let a = tomar(&self.ajustes);
            (a.last_song.clone(), a.last_context.clone())
        };
        let b = self.biblioteca();
        let Some(i) = ultima.and_then(|r| b.buscar(&r)) else { return };
        let esta = |c: &String| self.canciones_de_contexto(c).filter(|v| v.contains(&i));
        let (contexto, v) = match contexto.and_then(|c| esta(&c).map(|v| (c, v))) {
            Some(x) => x,
            None => {
                let carpeta = b.cancion(i).carpeta;
                (format!("folder:{}", b.ruta_carpeta(carpeta)), b.canciones_bajo(carpeta))
            }
        };
        let nombre = self.nombre_de_contexto(&contexto);
        let inicio = v.iter().position(|&x| x == i);
        self.con_reproductor(|r| {
            *tomar(&self.modo) = (contexto.clone(), r.estado().aleatorio);
            r.preparar_lista(&contexto, &nombre, self.ids(&v), inicio);
        });
    }

    fn refrescar_en_linea(self: &Arc<Self>, todo: bool, refrescando: &AtomicBool) {
        let fuentes: Vec<_> = self.linea.0.sources().into_iter().filter(|s| s.enabled).collect();
        if fuentes.is_empty() || refrescando.swap(true, SeqCst) {
            return;
        }
        let ct = Cancel::new();
        let mut cambio = false;
        let mut vistas = HashSet::new();
        for s in fuentes.iter().filter(|s| vistas.insert(s.id.clone())) {
            if self.cerrado.load(SeqCst) {
                break;
            }
            let decir = |texto: Option<&str>, ocupada| self.aviso(Aviso::EnLinea { id: s.id.clone(), texto: texto.map(Into::into), ocupada });
            decir(Some("Comprobando si hay cambios…"), true);
            if !todo && self.linea.0.unchanged(s, &ct).unwrap_or(false) {
                decir(None, false);
                continue;
            }
            match self.linea.0.list(&s.url, &|van, _| decir(Some(&format!("Comprobando si hay cambios… {van} canciones")), true), &ct) {
                Ok(indice) => {
                    cambio |= self.linea.0.set_index(s, indice);
                    decir(None, false);
                }
                // sin conexión, vale lo que ya se sabía
                Err(e) => decir(Some(&format!("No se pudo comprobar: {e}")), false),
            }
        }
        refrescando.store(false, SeqCst);
        if cambio {
            self.recargar(false);
        }
    }
}
