//! Echoplex como servidor Subsonic: el móvil ve la biblioteca, escucha en streaming, marca favoritas, usa las playlists y sus
//! escuchas cuentan aquí.

use crate::api::{self, Api, Memoria};
use crate::datos::{Anfitrion, Portada};
use crate::indice::Indice;
use crate::nodo::{Nodo, Sobre, escribir};
use crate::win::{self, hex, md5, nombre, padre};
use red::Cancel;
use red::httplite::{Body, HttpLite, Request, Response};
use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;

/// Lo que se puede cambiar con el servidor en marcha.
#[derive(Clone)]
pub struct Ajustes {
    /// Usuario y contraseña que piden las apps. Sin contraseña no entra nadie.
    pub usuario: String,
    pub clave: String,
    /// Calidad fuera de casa (por Tailscale) cuando la app no pide nada (0 = el archivo tal cual).
    pub kbps_fuera: u32,
    /// La carpeta de datos (registro `movil.log` y la cola `movil-cola.json`).
    pub datos: PathBuf,
    /// La versión de Echoplex («2.0.5»).
    pub version: String,
}

const MAX_PORTADAS: usize = 500;
const MAX_BYTES_PORTADAS: usize = 16 << 20; // el móvil guarda las suyas: aquí solo las de ahora
/// Fallos seguidos que bloquean una dirección, y durante cuánto (ticks).
const MAX_FALLOS: u32 = 10;
const BLOQUEO: i64 = 6_000_000_000;

#[derive(Default)]
struct Estado {
    indice: Option<Indice>,
    memoria: Memoria,
}

#[derive(Default)]
struct Portadas {
    guardadas: HashMap<(String, u32), Arc<Vec<u8>>>,
    bytes: usize,
}

impl Portadas {
    fn vaciar(&mut self) {
        *self = Self::default();
    }
}

struct Dentro {
    anfitrion: Arc<dyn Anfitrion>,
    ajustes: RwLock<Ajustes>,
    estado: Mutex<Estado>,
    /// Cambiaron etiquetas: rehacer el índice (como mucho uno cada 5 s).
    viejo: AtomicBool,
    portadas: Mutex<Portadas>,
    fallos: Mutex<HashMap<IpAddr, (u32, i64)>>,
}

fn cerrojo<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Servidor {
    dentro: Arc<Dentro>,
    http: Mutex<Option<HttpLite>>,
}

/// Una línea en `movil.log` (sin contraseñas).
pub(crate) fn registrar(datos: &Path, texto: &str) {
    static CERROJO: Mutex<()> = Mutex::new(());
    let _uno = cerrojo(&CERROJO);
    let archivo = datos.join("movil.log");
    if std::fs::metadata(&archivo).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::rename(&archivo, datos.join("movil.log.old"));
    }
    // sin registro, se sigue igual
    let _ = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(archivo)
        .and_then(|mut f| f.write_all(format!("{} {}\r\n", win::ahora_texto(), texto.replace(['\r', '\n'], " ")).as_bytes()));
}

pub fn tipo_contenido(ruta: &str) -> &'static str {
    match win::extension(ruta).to_ascii_lowercase().as_str() {
        ".mp3" => "audio/mpeg",
        ".flac" => "audio/flac",
        ".m4a" | ".mp4" | ".alac" => "audio/mp4",
        ".aac" => "audio/aac",
        ".ogg" | ".oga" | ".opus" => "audio/ogg",
        ".wav" => "audio/wav",
        ".wma" => "audio/x-ms-wma",
        ".aiff" | ".aif" => "audio/aiff",
        ".ape" => "audio/x-ape",
        ".wv" => "audio/x-wavpack",
        _ => "application/octet-stream",
    }
}

/// Comparar sin que el tiempo diga por dónde difieren.
fn iguales_fijo(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && std::hint::black_box(a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y))) == 0
}

fn de_hex(h: &str) -> Option<String> {
    let v: Option<Vec<u8>> =
        h.as_bytes().chunks(2).map(|c| Some(((c[0] as char).to_digit(16)? * 16 + (*c.get(1)? as char).to_digit(16)?) as u8)).collect();
    v.map(|v| String::from_utf8_lossy(&v).into_owned())
}

impl Servidor {
    pub fn new(anfitrion: Arc<dyn Anfitrion>, ajustes: Ajustes) -> Self {
        let dentro = Dentro {
            anfitrion,
            ajustes: RwLock::new(ajustes),
            estado: Mutex::default(),
            viejo: AtomicBool::new(false),
            portadas: Mutex::default(),
            fallos: Mutex::default(),
        };
        Servidor { dentro: Arc::new(dentro), http: Mutex::default() }
    }

    /// Empieza a escuchar ahí (falla si el puerto está ocupado); con el puerto 0, uno libre. Da el puerto.
    pub fn arrancar(&self, direccion: IpAddr, puerto: u16) -> io::Result<u16> {
        self.parar();
        let dentro = self.dentro.clone();
        let http = HttpLite::start(direccion, puerto, Arc::new(move |r| dentro.atender(r)))?;
        let puerto = http.port();
        *cerrojo(&self.http) = Some(http);
        registrar(&self.dentro.ajustes().datos, &format!("escuchando en {direccion}:{puerto}"));
        Ok(puerto)
    }

    pub fn parar(&self) {
        if cerrojo(&self.http).take().is_some() {
            registrar(&self.dentro.ajustes().datos, "parado");
        }
    }

    pub fn puerto(&self) -> Option<u16> {
        cerrojo(&self.http).as_ref().map(HttpLite::port)
    }

    /// Cambia el usuario, la contraseña, la calidad…
    pub fn ajustar(&self, f: impl FnOnce(&mut Ajustes)) {
        f(&mut self.dentro.ajustes.write().unwrap_or_else(|e| e.into_inner()));
    }

    /// Cambiaron las etiquetas: el índice se rehará en la próxima petición.
    pub fn invalidar(&self) {
        self.dentro.viejo.store(true, Ordering::Relaxed);
        cerrojo(&self.dentro.portadas).vaciar();
    }
}

fn responder(n: &Nodo, formato: Option<&str>, callback: Option<&str>, version: &str) -> Response {
    let (cuerpo, tipo) = escribir(n, formato, callback, version);
    Response::new(tipo, Body::Bytes(cuerpo))
}

struct Pista {
    ruta: String,
    tam: u64,
    segundos: f64,
}

impl Dentro {
    fn ajustes(&self) -> Ajustes {
        self.ajustes.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Con la biblioteca en exclusiva y el índice al día.
    fn con<T>(&self, a: &Ajustes, f: impl FnOnce(&mut Api) -> T) -> Option<T> {
        let (mut f, mut sale) = (Some(f), None);
        self.anfitrion.con(&mut |b, u| {
            let Some(f) = f.take() else { return };
            let estado = &mut *cerrojo(&self.estado);
            let rehacer = estado.indice.as_ref().is_none_or(|i| {
                i.version != b.version() || (i.hecho.elapsed() > Duration::from_secs(5) && self.viejo.load(Ordering::Relaxed))
            });
            if rehacer {
                if estado.indice.as_ref().is_some_and(|i| i.version != b.version()) {
                    cerrojo(&self.portadas).vaciar();
                }
                self.viejo.store(false, Ordering::Relaxed);
                estado.indice = None; // que no estén los dos a la vez en memoria
            }
            let ix = estado.indice.get_or_insert_with(|| Indice::new(b));
            sale = Some(f(&mut Api {
                b,
                u,
                ix,
                usuario: &a.usuario,
                sobre: Sobre(&a.version),
                datos: &a.datos,
                memoria: &mut estado.memoria,
                sonoridad: HashMap::new(),
            }));
        });
        sale
    }

    fn atender(&self, req: Request) -> Response {
        let inicio = std::time::Instant::now();
        let ruta = req.path.trim_end_matches('/');
        if !win::empieza(ruta, "/rest/") {
            return Response::text(404, "Echoplex: aquí se conectan las apps compatibles con Subsonic (Tempus, Symfonium…).");
        }
        let mut metodo = &ruta[6..];
        if let Some(i) = metodo.len().checked_sub(5).filter(|&i| metodo.get(i..).is_some_and(|f| f.eq_ignore_ascii_case(".view"))) {
            metodo = &metodo[..i];
        }
        let a = self.ajustes();
        let (formato, callback) = (req.get("f"), req.get("callback"));
        let sobre = Sobre(&a.version);
        if self.bloqueada(req.remote) {
            let mut r = responder(&sobre.error(40, "Demasiados intentos fallidos: espera unos minutos."), formato, callback, &a.version);
            r.status = 429;
            return r;
        }
        if let Err((codigo, mensaje)) = self.identificar(&req, &a) {
            registrar(&a.datos, &format!("{} {metodo}: {mensaje}", req.remote));
            return responder(&sobre.error(codigo, mensaje), formato, callback, &a.version);
        }
        let app = req.get("c").unwrap_or("");
        self.anfitrion.acceso(app, req.remote);

        let bajo = win::minusculas(metodo);
        let fallo = || Response::text(500, "Error: fallo interno de Echoplex");
        let respuesta = match bajo.as_str() {
            "stream" | "download" => self.stream(&req, &a, bajo == "download"),
            "getcoverart" => self.portada(&req, &a),
            "getlyrics" => self.letras(&req, &a, false),
            "getlyricsbysongid" => self.letras(&req, &a, true),
            "search3" | "search2" => {
                let n = self.con(&a, |api| api.buscar(&req, bajo == "search3"));
                n.map_or_else(fallo, |n| responder(&n, formato, callback, &a.version))
            }
            _ => self.con(&a, |api| api.atender(&bajo, &req)).map_or_else(fallo, |n| responder(&n, formato, callback, &a.version)),
        };
        let ms = inicio.elapsed().as_millis();
        if ms > 300 || respuesta.status >= 400 {
            registrar(&a.datos, &format!("{} {app} {metodo}: {} en {ms} ms", req.remote, respuesta.status));
        }
        respuesta
    }

    // ---------- usuario y contraseña ----------

    fn bloqueada(&self, ip: IpAddr) -> bool {
        cerrojo(&self.fallos).get(&ip).is_some_and(|f| f.0 >= MAX_FALLOS && win::ahora_utc() - f.1 < BLOQUEO)
    }

    /// u + p (en claro o «enc:» en hexadecimal) o u + t + s (t = md5(contraseña + s)).
    fn identificar(&self, req: &Request, a: &Ajustes) -> Result<(), (i32, &'static str)> {
        let Some(u) = req.get("u").filter(|u| !u.is_empty()) else { return Err((10, "Falta el usuario (u)")) };
        let mut bien = false;
        if win::igual(u, &a.usuario) && !a.clave.is_empty() {
            if let (Some(t), Some(s)) = (req.get("t"), req.get("s")) {
                let esperado = hex(&md5(format!("{}{s}", a.clave).as_bytes()));
                bien = iguales_fijo(esperado.as_bytes(), t.to_ascii_lowercase().as_bytes());
            } else if let Some(p) = req.get("p") {
                let p = match p.strip_prefix("enc:") {
                    Some(h) => de_hex(h).unwrap_or_default(),
                    None => p.to_string(),
                };
                bien = iguales_fijo(p.as_bytes(), a.clave.as_bytes());
            } else {
                return Err((10, "Falta la contraseña (p o t y s)"));
            }
        }
        let mut fallos = cerrojo(&self.fallos);
        if bien {
            fallos.remove(&req.remote);
            return Ok(());
        }
        let ahora = win::ahora_utc();
        let f = fallos.entry(req.remote).or_insert((0, ahora));
        *f = if ahora - f.1 > BLOQUEO { (1, ahora) } else { (f.0 + 1, f.1) };
        Err((40, "Usuario o contraseña incorrectos"))
    }

    // ---------- canciones ----------

    fn pista(&self, req: &Request, a: &Ajustes) -> Option<Pista> {
        let id = req.get("id")?;
        self.con(a, |api| {
            let n = api.ix.cancion(id)?;
            let f = api.b.cancion(n);
            Some(Pista { segundos: f.ms.map_or(0.0, |ms| f64::from(ms) / 1000.0), tam: f.tam, ruta: api.b.ruta(n).into_owned() })
        })?
    }

    fn stream(&self, req: &Request, a: &Ajustes, descarga: bool) -> Response {
        let Some(pista) = self.pista(req, a) else { return Response::text(404, "No existe esa canción") };
        if let Some(kbps) = convertir_a(req, a, &pista, descarga) {
            return self.convertida(req, a, &pista, kbps);
        }
        let no_abre = |e: io::Error| {
            registrar(&a.datos, &format!("{} stream {}: no se pudo abrir ({e})", req.remote, nombre(&pista.ruta)));
            Response::text(404, "No se pudo abrir la canción")
        };
        let mut flujo = match self.anfitrion.abrir(&pista.ruta) {
            Ok(f) => f,
            Err(e) => return no_abre(e),
        };
        let largo = match flujo.seek(SeekFrom::End(0)) {
            Ok(l) => l as i64,
            Err(e) => return no_abre(e),
        };
        let (mut de, mut hasta, mut estado) = (0, largo - 1, 200);
        let mut cabeceras = vec![("Accept-Ranges", "bytes".to_string())];
        if descarga {
            cabeceras.push(("Content-Disposition", format!("attachment; filename=\"{}\"", red::text::escape(nombre(&pista.ruta)))));
        }
        if let Some(rango) = req.header("Range").filter(|r| win::empieza(r, "bytes=")) {
            let mut trozos = rango[6..].split(',').next().unwrap_or("").split('-');
            let primero = trozos.next().and_then(|x| x.trim().parse::<i64>().ok());
            let ultimo = trozos.next().and_then(|x| x.trim().parse::<i64>().ok());
            let (mut x, mut y) = (primero.unwrap_or(0), ultimo.unwrap_or(largo - 1));
            if primero.is_none() && ultimo.is_some() {
                // «los últimos N bytes»
                x = largo.saturating_sub(y).max(0);
                y = largo - 1;
            }
            if x >= largo || x > y {
                return Response::text(416, "").header("Content-Range", format!("bytes */{largo}"));
            }
            (de, hasta, estado) = (x, y.min(largo - 1), 206);
            cabeceras.push(("Content-Range", format!("bytes {de}-{hasta}/{largo}")));
        }
        let cuanto = (hasta - de + 1).max(0) as u64;
        let escritor = move |sale: &mut dyn Write, ct: &Cancel| {
            flujo.seek(SeekFrom::Start(de as u64))?;
            let mut trozo = vec![0; cuanto.min(64 * 1024) as usize];
            let mut quedan = cuanto;
            while quedan > 0 && !ct.is_cancelled() {
                let pide = quedan.min(trozo.len() as u64) as usize;
                let n = flujo.read(&mut trozo[..pide])?;
                if n == 0 {
                    break;
                }
                sale.write_all(&trozo[..n])?;
                quedan -= n as u64;
            }
            Ok(())
        };
        Response { status: estado, content_type: tipo_contenido(&pista.ruta).into(), headers: cabeceras, body: Body::Writer(Some(cuanto), Box::new(escritor)) }
    }

    /// La canción en MP3 a medida que se convierte. Se anuncia un tamaño (el de su duración a esa tasa, con un margen que se
    /// rellena al final) para que la app pueda saltar: un salto llega como un rango y se convierte desde su segundo.
    fn convertida(&self, req: &Request, a: &Ajustes, pista: &Pista, kbps: u32) -> Response {
        let archivo = nombre(&pista.ruta).to_string();
        let conversion = match self.anfitrion.abrir_conversion(&pista.ruta) {
            Ok(c) => c,
            Err(e) => {
                registrar(&a.datos, &format!("{} convertir {archivo}: no se pudo abrir ({e})", req.remote));
                return Response::text(404, "No se pudo abrir la canción");
            }
        };
        const TASAS: [u32; 14] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
        let kbps = TASAS.into_iter().rev().find(|&t| t <= kbps).unwrap_or(TASAS[0]);
        let por_segundo = i64::from(kbps) * 125;
        let total = conversion.segundos();
        let margen = por_segundo / 2 + 4096; // + el retardo del codificador
        let mut largo = (total * por_segundo as f64) as i64 + margen;
        let mut salto = req.get("timeOffset").and_then(|t| t.trim().parse::<f64>().ok()).map_or(0.0, |t| t.max(0.0));
        let (mut de, mut estado) = (0, 200);
        let mut cabeceras = vec![("Accept-Ranges", "bytes".to_string())];
        if salto > 0.0 {
            largo = (((total - salto) * por_segundo as f64) as i64).max(0).saturating_add(margen);
        } else if let Some(x) = req
            .header("Range")
            .filter(|r| win::empieza(r, "bytes="))
            .and_then(|r| r[6..].split(',').next()?.split('-').next()?.trim().parse::<i64>().ok())
            .filter(|&x| x > 0)
        {
            if x >= largo {
                return Response::text(416, "").header("Content-Range", format!("bytes */{largo}"));
            }
            (de, estado) = (x, 206);
            salto = x as f64 / por_segundo as f64;
            cabeceras.push(("Content-Range", format!("bytes {de}-{}/{largo}", largo - 1)));
        }
        let app = req.get("c").unwrap_or("");
        registrar(&a.datos, &format!("{} {app}: {archivo} en MP3 de {kbps} kbps desde el segundo {salto:.0}", req.remote));
        let desde = if salto > 0.0 { salto.min((total - 0.5).max(0.0)) } else { 0.0 };
        let cuanto = (largo - de) as u64;
        let (datos, quien) = (a.datos.clone(), req.remote);
        let escritor = move |sale: &mut dyn Write, ct: &Cancel| {
            let mut quedan = cuanto;
            conversion
                .convertir(desde, kbps, &mut |d| {
                    let n = quedan.min(d.len() as u64) as usize;
                    sale.write_all(&d[..n])?;
                    quedan -= n as u64;
                    Ok(quedan > 0 && !ct.is_cancelled())
                })
                .inspect_err(|e| registrar(&datos, &format!("{quien} convertir {archivo}: {e}")))?;
            // el tamaño se anunció antes de convertir: lo que falte, con ceros (los decodificadores los ignoran)
            let ceros = [0; 8192];
            while quedan > 0 && !ct.is_cancelled() {
                let n = quedan.min(ceros.len() as u64) as usize;
                sale.write_all(&ceros[..n])?;
                quedan -= n as u64;
            }
            Ok(())
        };
        Response { status: estado, content_type: "audio/mpeg".into(), headers: cabeceras, body: Body::Writer(Some(cuanto), Box::new(escritor)) }
    }

    // ---------- carátulas ----------

    fn portada(&self, req: &Request, a: &Ajustes) -> Response {
        let id = req.get("id").unwrap_or("");
        let pedido = req.get("size").and_then(|s| s.trim().parse::<i32>().ok()).map_or(0, |s| s.clamp(32, 1500) as u32);
        let clave = (id.to_string(), pedido);
        let guardada = cerrojo(&self.portadas).guardadas.get(&clave).cloned();
        let bytes = guardada.or_else(|| {
            let px = if pedido > 0 { pedido } else { 600 };
            let candidatas = self.con(a, |api| candidatas(api, id)).unwrap_or_default();
            let jpeg = Arc::new(candidatas.iter().find_map(|c| self.anfitrion.portada(c, px)).filter(|j| !j.is_empty())?);
            let mut p = cerrojo(&self.portadas);
            if p.guardadas.len() > MAX_PORTADAS || p.bytes > MAX_BYTES_PORTADAS {
                p.vaciar();
            }
            // los «no hay» no se guardan: puede aparecer
            let largo = jpeg.len();
            if p.guardadas.insert(clave, jpeg.clone()).is_none() {
                p.bytes += largo;
            }
            Some(jpeg)
        });
        let Some(bytes) = bytes else {
            registrar(&a.datos, &format!("{} sin carátula para {id}", req.remote));
            return Response::text(404, "Sin carátula");
        };
        Response::new("image/jpeg", Body::Shared(bytes)).header("Cache-Control", "max-age=86400")
    }

    // ---------- letras ----------

    fn letras(&self, req: &Request, a: &Ajustes, por_id: bool) -> Response {
        let cancion = self.con(a, |api| {
            let n = if por_id { api.ix.cancion(req.get("id")?) } else { api.por_artista_y_titulo(req.get("artist"), req.get("title")) }?;
            let f = api.b.cancion(n);
            Some((api.b.ruta(n).into_owned(), f.artista.to_string(), f.titulo.to_string()))
        });
        let cancion = cancion.flatten();
        let versos = cancion.as_ref().and_then(|c| self.anfitrion.letra(&c.0));
        let n = api::letras(Sobre(&a.version), cancion.as_ref().map(|c| (c.1.as_str(), c.2.as_str())), versos, por_id);
        responder(&n, req.get("f"), req.get("callback"), &a.version)
    }
}

/// De qué puede salir la carátula de un id (canción, álbum, artista, playlist o carpeta), por orden.
fn candidatas(api: &mut Api, id: &str) -> Vec<Portada> {
    let b = api.b;
    let ruta = |c: u32| b.ruta(c).into_owned();
    if let Some(c) = api.ix.cancion(id) {
        return vec![Portada::Cancion(ruta(c))];
    }
    if let Some(al) = api.ix.album(id).or_else(|| api.ix.artista(id).and_then(|a| api.ix.artistas[a as usize].albumes.first().copied())) {
        let album = &api.ix.albumes[al as usize];
        let primera = album.canciones.first().map(|&c| ruta(c));
        // un disco doble («CD 1», «CD 2»…): la portada suele estar en la carpeta del álbum, encima
        let encima = primera.as_deref().is_none_or(|p| !win::igual(padre(p).unwrap_or(""), &album.carpeta));
        return primera.map(Portada::Cancion).into_iter().chain(encima.then(|| Portada::Carpeta(album.carpeta.to_string()))).collect();
    }
    if id.starts_with("pl-")
        && let Some(p) = api.u.listas().find(|p| id[3..].starts_with(p.id))
    {
        return vec![Portada::Lista(p.id.to_string())];
    }
    api.ix.carpeta(b, id).map(Portada::Carpeta).into_iter().collect()
}

/// A cuántos kbps convertir esta petición, o nada para mandar el archivo tal cual.
fn convertir_a(req: &Request, a: &Ajustes, p: &Pista, descarga: bool) -> Option<u32> {
    let formato = req.get("format").map(|f| f.trim().to_lowercase()).filter(|f| !f.is_empty());
    if descarga || formato.as_deref() == Some("raw") {
        return None;
    }
    let ext = win::minusculas(win::extension(&p.ruta).trim_start_matches('.'));
    let mut max = req.get("maxBitRate").and_then(|m| m.trim().parse::<i32>().ok()).unwrap_or(0);
    if max <= 0 && formato.is_none() && red::tailscale::is_tailscale_address(req.remote) {
        max = a.kbps_fuera.min(i32::MAX as u32) as i32; // fuera de casa
    }
    let otro = formato.is_some_and(|f| f != ext);
    if max <= 0 && !otro {
        return None;
    }
    let destino = if max > 0 { max.min(320) } else { 192 } as u32;
    let origen = if p.segundos > 0.0 { (p.tam as f64 * 8.0 / p.segundos / 1000.0) as i64 } else { 0 };
    if !otro && origen > 0 && origen <= i64::from(destino) + 8 {
        return None; // ya es así de ligera
    }
    Some(destino)
}
