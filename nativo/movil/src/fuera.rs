//! El «paquete fuera de casa»: Tailscale dentro de Echoplex, sin instalar su app. Es un programa aparte
//! (`echoplex-tailscale.exe`) que se descarga solo si se quiere; Echoplex lo arranca y lo para como proceso hijo (al cerrarse
//! su entrada, se apaga solo). Escucha en la red de Tailscale y pasa las peticiones del móvil al servidor de Echoplex.

use crate::win;
use red::http::{self, Request};
use red::{Cancel, NetError};
use serde_json::Value;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::net::Ipv4Addr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const EJECUTABLE: &str = "echoplex-tailscale.exe";
const VERSION_TXT: &str = "version.txt";

/// Cómo está el Tailscale de Echoplex.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Estado {
    /// Starting, NeedsLogin, NeedsMachineAuth, Running, Stopped o Error.
    pub estado: String,
    /// El enlace para iniciar sesión (con NeedsLogin).
    pub enlace: Option<String>,
    pub ip: Option<String>,
    pub dns: Option<String>,
    pub usuario: Option<String>,
    pub error: Option<String>,
}

fn en(estado: &str) -> Estado {
    Estado { estado: estado.into(), ..Estado::default() }
}

fn fallo(error: impl Into<String>) -> Estado {
    Estado { error: Some(error.into()), ..en("Error") }
}

/// Dónde están el paquete y la sesión.
#[derive(Clone)]
pub struct Paquete {
    /// La carpeta de datos de Echoplex.
    pub datos: PathBuf,
    /// La del programa (para pruebas, un ejecutable en `fuera-de-casa`).
    pub programa: PathBuf,
    pub version: String,
    /// `https://api.github.com/repos/<repositorio>`.
    pub api: String,
}

impl Paquete {
    pub fn new(datos: impl Into<PathBuf>, programa: impl Into<PathBuf>, version: impl Into<String>) -> Self {
        let api = format!("https://api.github.com/repos/{}", red::REPOSITORY);
        Paquete { datos: datos.into(), programa: programa.into(), version: version.into(), api }
    }

    /// Donde queda el descargado.
    pub fn carpeta(&self) -> PathBuf {
        self.datos.join("paquetes").join("fuera-de-casa")
    }

    /// Donde guarda la sesión de Tailscale (borrarla = empezar de cero).
    pub fn sesion(&self) -> PathBuf {
        self.datos.join("tailscale")
    }

    pub fn ejecutable(&self) -> Option<PathBuf> {
        [self.carpeta(), self.programa.join("fuera-de-casa")].into_iter().map(|d| d.join(EJECUTABLE)).find(|p| p.is_file())
    }

    /// El descargado es de otra versión de Echoplex: hay que bajar el suyo.
    pub fn anticuado(&self) -> bool {
        self.carpeta().join(EJECUTABLE).is_file()
            && fs::read_to_string(self.carpeta().join(VERSION_TXT)).map_or(true, |v| v.trim_start_matches('\u{feff}').trim() != self.version)
    }

    /// Descarga el de la release de esta versión, comprueba su huella SHA-256 con la que publica GitHub y lo cambia por el que
    /// hubiera. `antes` se llama justo antes del cambio (para parar el que esté en marcha). El error, para enseñarlo.
    pub fn descargar(&self, ct: &Cancel, progreso: &dyn Fn(f64), antes: &dyn Fn()) -> Result<(), String> {
        let v = &self.version;
        let nombre = format!("Echoplex-{v}-fuera-de-casa-windows.zip");
        let red_mal = |e: NetError| format!("No se pudo descargar: {e}");
        let disco_mal = |e: io::Error| format!("No se pudo descargar: {e}");
        let pedir = |url: &str| {
            let r = Request::get(url).header("User-Agent", format!("Echoplex/{v}")).header("Accept", "application/vnd.github+json");
            http::send(&r, ct, Some(Instant::now() + Duration::from_secs(600))).map_err(red_mal)
        };
        let plazo = || Some(Instant::now() + Duration::from_secs(100));
        let mut r = pedir(&format!("{}/releases/tags/v{v}", self.api))?;
        if !r.ok() {
            return Err(format!("La versión {v} aún no está publicada en GitHub con el paquete."));
        }
        let publicada = r.json(plazo()).map_err(red_mal)?;
        let Some(archivo) = publicada["assets"].as_array().into_iter().flatten().find(|a| a["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(&nombre)))
        else {
            return Err(format!("La versión {v} no incluye {nombre}."));
        };
        let url = archivo["browser_download_url"].as_str().ok_or("No se pudo descargar: falta la dirección")?;
        let total = archivo["size"].as_u64().unwrap_or(0);

        let trabajo = self.datos.join("paquetes");
        fs::create_dir_all(&trabajo).map_err(disco_mal)?;
        let zip = trabajo.join(&nombre);
        let mut origen = pedir(url)?;
        if !origen.ok() {
            return Err("No se pudo descargar: el servidor no lo da".into());
        }
        let mut destino = fs::File::create(&zip).map_err(disco_mal)?;
        let mut trozo = vec![0; 64 * 1024];
        let mut hechos = 0;
        loop {
            let n = origen.read(&mut trozo, plazo()).map_err(red_mal)?;
            if n == 0 {
                break;
            }
            destino.write_all(&trozo[..n]).map_err(disco_mal)?;
            hechos += n as u64;
            if total > 0 {
                progreso(hechos as f64 / total as f64);
            }
        }
        drop(destino);
        self.instalar(&zip, &archivo["digest"], antes)
    }

    fn instalar(&self, zip: &Path, huella: &Value, antes: &dyn Fn()) -> Result<(), String> {
        let mal = |e: io::Error| format!("No se pudo descargar: {e}");
        let bytes = fs::read(zip).map_err(mal)?;
        // sin huella publicada se instala igual (como en C#)
        if let Some(h) = huella.as_str().and_then(|d| d.strip_prefix("sha256:"))
            && !win::hex(&win::sha256(&bytes)).eq_ignore_ascii_case(h)
        {
            let _ = fs::remove_file(zip);
            return Err("La descarga no coincide con la huella publicada en GitHub; no se ha instalado.".into());
        }
        // aparte y solo entonces se cambia por el de antes
        let nueva = self.datos.join("paquetes").join("fuera-de-casa.nuevo");
        if nueva.is_dir() {
            fs::remove_dir_all(&nueva).map_err(mal)?;
        }
        descomprimir(&bytes, &nueva).map_err(mal)?;
        fs::remove_file(zip).map_err(mal)?;
        if !nueva.join(EJECUTABLE).is_file() {
            let _ = fs::remove_dir_all(&nueva);
            return Err(format!("El paquete no contiene {EJECUTABLE}."));
        }
        fs::write(nueva.join(VERSION_TXT), &self.version).map_err(mal)?;
        antes();
        let carpeta = self.carpeta();
        if carpeta.is_dir() {
            fs::remove_dir_all(&carpeta).map_err(mal)?;
        }
        fs::rename(&nueva, &carpeta).map_err(mal)
    }

    /// Quita el paquete y la sesión (con el nodo ya parado: [`Nodo::esperar`]).
    pub fn quitar(&self) {
        let _ = fs::remove_dir_all(self.carpeta());
        self.olvidar_sesion();
    }

    pub fn olvidar_sesion(&self) {
        let _ = fs::remove_dir_all(self.sesion());
    }
}

/// Un zip corriente (sin cifrar ni zip64), sin salirse de `destino`.
fn descomprimir(zip: &[u8], destino: &Path) -> io::Result<()> {
    let mal = || io::Error::new(io::ErrorKind::InvalidData, "el paquete está dañado");
    let n = |p: usize, largo: usize| -> io::Result<usize> {
        let b = zip.get(p..p + largo).ok_or_else(mal)?;
        Ok(b.iter().rev().fold(0, |a, &x| a << 8 | usize::from(x)))
    };
    let fin = (0..=zip.len().checked_sub(22).ok_or_else(mal)?).rev().find(|&i| zip[i..].starts_with(b"PK\x05\x06")).ok_or_else(mal)?;
    let mut p = n(fin + 16, 4)?;
    fs::create_dir_all(destino)?;
    for _ in 0..n(fin + 10, 2)? {
        if n(p, 4)? != 0x0201_4b50 {
            return Err(mal());
        }
        let (metodo, comprimido, largo) = (n(p + 10, 2)?, n(p + 20, 4)?, n(p + 24, 4)?);
        let (ln, extra, comentario, local) = (n(p + 28, 2)?, n(p + 30, 2)?, n(p + 32, 2)?, n(p + 42, 4)?);
        let nombre = String::from_utf8_lossy(zip.get(p + 46..p + 46 + ln).ok_or_else(mal)?).into_owned();
        p += 46 + ln + extra + comentario;
        let ruta = Path::new(&nombre);
        if nombre.contains(':') || !ruta.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
            return Err(mal());
        }
        let archivo = destino.join(ruta);
        if nombre.ends_with(['/', '\\']) {
            fs::create_dir_all(&archivo)?;
            continue;
        }
        let datos = local + 30 + n(local + 26, 2)? + n(local + 28, 2)?;
        let crudo = zip.get(datos..datos + comprimido).ok_or_else(mal)?;
        let contenido = match metodo {
            0 => crudo.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(crudo, largo).map_err(|_| mal())?,
            _ => return Err(mal()),
        };
        if let Some(d) = archivo.parent() {
            fs::create_dir_all(d)?;
        }
        fs::write(archivo, contenido)?;
    }
    Ok(())
}

struct Proceso {
    entrada: ChildStdin,
    hijo: Arc<Mutex<Child>>,
}

#[derive(Default)]
struct Interior {
    proceso: Option<Proceso>,
    /// Cambia en cada parada: anula un arranque que aún esperaba y calla al anterior.
    version: u64,
    esperando: bool,
    /// El cierre en marcha (hasta 3 s).
    cierre: Option<JoinHandle<()>>,
    estado: Estado,
}

struct Comun {
    dentro: Mutex<Interior>,
    aviso: Box<dyn Fn(Estado) + Send + Sync>,
}

fn cerrojo<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Comun {
    /// Si sigue siendo el de ahora, cambia el estado y avisa.
    fn poner(&self, version: u64, f: impl FnOnce(&Estado) -> Estado) {
        let estado = {
            let mut d = cerrojo(&self.dentro);
            if d.version != version {
                return;
            }
            d.estado = f(&d.estado);
            d.estado.clone()
        };
        (self.aviso)(estado);
    }
}

/// El proceso del nodo. En reposo, un solo hilo dormido leyendo lo que cuenta.
pub struct Nodo {
    comun: Arc<Comun>,
}

impl Nodo {
    pub fn new(aviso: impl Fn(Estado) + Send + Sync + 'static) -> Self {
        let dentro = Interior { estado: en("Stopped"), ..Interior::default() };
        Nodo { comun: Arc::new(Comun { dentro: Mutex::new(dentro), aviso: Box::new(aviso) }) }
    }

    pub fn estado(&self) -> Estado {
        cerrojo(&self.comun.dentro).estado.clone()
    }

    pub fn en_marcha(&self) -> bool {
        let d = cerrojo(&self.comun.dentro);
        d.esperando || d.proceso.as_ref().is_some_and(|p| matches!(cerrojo(&p.hijo).try_wait(), Ok(None)))
    }

    /// Arranca el nodo (si ya estaba, lo reinicia): escucha en Tailscale en ese puerto y pasa a Echoplex.
    pub fn arrancar(&self, paquete: &Paquete, puerto: u16, equipo: &str) {
        self.parar();
        let Some(exe) = paquete.ejecutable() else {
            let v = cerrojo(&self.comun.dentro).version;
            return self.comun.poner(v, |_| fallo("Falta el paquete fuera de casa"));
        };
        let mut orden = Command::new(exe);
        let puerto = puerto.to_string();
        orden.args(["-mode", "serve", "-dir"]).arg(paquete.sesion()).args(["-hostname", equipo, "-port", &puerto, "-target"]);
        orden.arg(format!("http://127.0.0.1:{puerto}"));
        orden.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x0800_0000); // sin ventana
        let sesion = paquete.sesion();
        let (version, cierre) = {
            let mut d = cerrojo(&self.comun.dentro);
            d.esperando = true;
            (d.version, d.cierre.take_if(|c| !c.is_finished()))
        };
        self.comun.poner(version, |_| en("Starting"));
        let comun = self.comun.clone();
        match cierre {
            // dos a la vez compartirían la sesión: se arranca cuando el anterior haya salido
            Some(c) => {
                std::thread::spawn(move || {
                    let _ = c.join();
                    lanzar(comun, orden, &sesion, version);
                });
            }
            None => lanzar(comun, orden, &sesion, version),
        }
    }

    fn mandar(&self, orden: &str) {
        if let Some(p) = cerrojo(&self.comun.dentro).proceso.as_mut() {
            let _ = writeln!(p.entrada, "{orden}");
        }
    }

    /// Pide otra vez el enlace de inicio de sesión.
    pub fn iniciar_sesion(&self) {
        self.mandar("login");
    }

    /// Cierra la sesión de Tailscale de este PC.
    pub fn cerrar_sesion(&self) {
        self.mandar("logout");
    }

    /// Lo para sin esperar: el proceso termina de cerrarse en segundo plano.
    pub fn parar(&self) {
        let (avisar, version) = {
            let mut d = cerrojo(&self.comun.dentro);
            d.version += 1;
            let esperaba = std::mem::take(&mut d.esperando);
            let proceso = d.proceso.take();
            let habia = proceso.is_some() || esperaba;
            if let Some(Proceso { mut entrada, hijo }) = proceso {
                let antes = d.cierre.take();
                d.cierre = Some(std::thread::spawn(move || {
                    let _ = writeln!(entrada, "quit");
                    drop(entrada);
                    let fin = Instant::now() + Duration::from_secs(3);
                    while matches!(cerrojo(&hijo).try_wait(), Ok(None)) {
                        if Instant::now() > fin {
                            let mut h = cerrojo(&hijo);
                            let _ = h.kill();
                            let _ = h.wait();
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(30));
                    }
                    if let Some(a) = antes {
                        let _ = a.join();
                    }
                }));
            }
            (habia, d.version)
        };
        if avisar {
            self.comun.poner(version, |_| en("Stopped"));
        }
    }

    /// Espera a que el parado haya salido (antes de borrar o cambiar el paquete, y al cerrar Echoplex).
    pub fn esperar(&self) {
        let cierre = cerrojo(&self.comun.dentro).cierre.take();
        if let Some(c) = cierre {
            let _ = c.join();
        }
    }
}

impl Drop for Nodo {
    fn drop(&mut self) {
        self.parar();
        self.esperar();
    }
}

fn lanzar(comun: Arc<Comun>, mut orden: Command, sesion: &Path, version: u64) {
    let mut d = cerrojo(&comun.dentro);
    if d.version != version {
        return;
    }
    d.esperando = false;
    let hijo = fs::create_dir_all(sesion).and_then(|_| orden.spawn()).and_then(|mut h| {
        let entrada = h.stdin.take().ok_or_else(|| io::Error::other("sin entrada"))?;
        let salida = h.stdout.take().ok_or_else(|| io::Error::other("sin salida"))?;
        Ok((entrada, salida, Arc::new(Mutex::new(h))))
    });
    let (entrada, salida, hijo) = match hijo {
        Ok(h) => h,
        Err(e) => {
            drop(d);
            return comun.poner(version, |_| fallo(e.to_string()));
        }
    };
    d.proceso = Some(Proceso { entrada, hijo });
    drop(d);
    let mio = comun.clone();
    std::thread::spawn(move || {
        for linea in BufReader::new(salida).split(b'\n').map_while(Result::ok) {
            leer(&mio, version, &linea);
        }
        // se cerró solo
        mio.poner(version, |_| fallo("El Tailscale de Echoplex se ha cerrado"));
    });
}

fn leer(comun: &Comun, version: u64, linea: &[u8]) {
    let Ok(v) = serde_json::from_slice::<Value>(linea) else { return }; // una línea que no es nuestra
    let s = |k: &str| v[k].as_str().filter(|x| !x.is_empty()).map(String::from);
    match s("type").as_deref() {
        Some("state") => comun.poner(version, |_| Estado {
            estado: s("state").unwrap_or_else(|| "Starting".into()),
            enlace: s("authUrl"),
            ip: s("ip"),
            dns: s("dnsName"),
            usuario: s("user"),
            error: None,
        }),
        Some("error") => comun.poner(version, |antes| Estado { error: s("message"), ..antes.clone() }),
        _ => {}
    }
}

/// La dirección para fuera de casa y si hay un Tailscale instalado pero desconectado. El de Echoplex manda; si no está
/// conectado, se mira si hay una app de Tailscale (puede tardar: fuera del hilo de la interfaz).
pub fn direccion_fuera(nodo: &Nodo, puerto: u16, ct: &Cancel) -> (Option<String>, bool) {
    let e = nodo.estado();
    if let Some(ip) = e.ip.filter(|_| e.estado == "Running" && nodo.en_marcha()) {
        return (Some(format!("http://{ip}:{puerto}")), false);
    }
    let info = red::tailscale::detect(ct);
    let parado = info.as_ref().is_some_and(|i| !i.running);
    let equipo = info.and_then(|i| i.name.or_else(|| i.ip.as_ref().map(Ipv4Addr::to_string)));
    (equipo.map(|h| format!("http://{h}:{puerto}")), parado)
}
