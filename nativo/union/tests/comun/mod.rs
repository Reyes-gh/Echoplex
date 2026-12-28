//! Una biblioteca inventada y unos servicios de mentira, todo en este PC.
#![allow(dead_code)]

use audio::mp3::CodificadorMp3;
use serde_json::{Value, json};
use std::fs::File;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE};
use windows::core::HSTRING;

/// Nada de esto arranca sin ECHOPLEX_DATA, con un settings.json suyo que diga dónde está la música: sin él, los ajustes
/// cogen la carpeta Música de Windows.
pub fn datos_de_prueba() -> PathBuf {
    let d = std::env::var("ECHOPLEX_DATA").ok().filter(|d| !d.is_empty()).expect("falta ECHOPLEX_DATA: aquí no se tocan los datos de verdad");
    let d = PathBuf::from(d);
    if let Ok(l) = std::env::var("LOCALAPPDATA") {
        assert!(!d.starts_with(Path::new(&l).join("Echoplex")), "esa es la carpeta de verdad");
    }
    let a: Value = serde_json::from_slice(&std::fs::read(d.join("settings.json")).expect("ECHOPLEX_DATA necesita su settings.json")).unwrap();
    let raices = a["MusicRoots"].as_array().expect("settings.json sin MusicRoots");
    assert!(!raices.is_empty() && raices.iter().all(|r| Path::new(r.as_str().unwrap()).starts_with(d.parent().unwrap())), "la música tiene que ser inventada");
    d
}

pub fn esperar(que: &str, limite: u64, ok: impl Fn() -> bool) {
    let t = Instant::now();
    while !ok() {
        assert!(t.elapsed() < Duration::from_secs(limite), "no llegó: {que}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Todo a un puerto en el que no hay nadie.
pub fn sin_internet() -> red::Sites {
    let nada = || "http://127.0.0.1:9".to_string();
    red::Sites {
        drive_hosts: Vec::new(),
        drive: nada(),
        drive_download: nada(),
        onedrive_api: nada(),
        onedrive_host: "127.0.0.1:9".into(),
        onedrive_token: nada(),
        deezer: nada(),
        itunes: nada(),
        lrclib: nada(),
        lastfm: nada(),
        listenbrainz: nada(),
        releases: nada(),
        assets: nada(),
        discord_pipe: "echoplex-prueba-ninguna-".into(),
    }
}

// ---------- canciones ----------

pub fn cabecera_id3(titulo: &str, artista: &str, album: &str) -> Vec<u8> {
    let mut marcos = Vec::new();
    for (k, v) in [("TIT2", titulo), ("TPE1", artista), ("TALB", album)] {
        marcos.extend_from_slice(k.as_bytes());
        marcos.extend_from_slice(&(v.len() as u32 + 1).to_be_bytes());
        marcos.extend_from_slice(&[0, 0, 3]);
        marcos.extend_from_slice(v.as_bytes());
    }
    let n = marcos.len() as u32;
    let mut f = b"ID3\x03\0\0".to_vec();
    f.extend_from_slice(&[(n >> 21) as u8 & 127, (n >> 14) as u8 & 127, (n >> 7) as u8 & 127, n as u8 & 127]);
    f.extend_from_slice(&marcos);
    f
}

/// Un MP3 de ruido con golpes, con sus etiquetas.
pub fn mp3(titulo: &str, artista: &str, album: &str, segundos: f64) -> Vec<u8> {
    let mut f = cabecera_id3(titulo, artista, album);
    let mut x = 1u32;
    let pcm: Vec<u8> = (0..(segundos * 44100.0) as usize)
        .flat_map(|t| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            let golpe = (-(t as f64 / 44100.0 * 2.0).fract() * 20.0).exp();
            let m = (((x >> 1) as f64 / 2f64.powi(30) - 1.0) * golpe * 12000.0) as i16;
            let m = m.to_le_bytes();
            [m[0], m[1], m[0], m[1]]
        })
        .collect();
    audio::com::asegurar();
    let mut c = CodificadorMp3::nuevo(44100, 2, 128).unwrap();
    for t in pcm.chunks(88200) {
        c.codificar(t, &mut f).unwrap();
    }
    c.acabar(&mut f).unwrap();
    f
}

// ---------- servidor ----------

pub struct Peticion {
    pub metodo: String,
    pub ruta: String,
    pub cabeceras: Vec<(String, String)>,
    pub cuerpo: String,
}

impl Peticion {
    fn rango(&self) -> Option<(usize, Option<usize>)> {
        let r = &self.cabeceras.iter().find(|h| h.0.eq_ignore_ascii_case("range"))?.1;
        let (a, b) = r.strip_prefix("bytes=")?.split_once('-')?;
        Some((a.parse().ok()?, b.parse().ok()))
    }
}

pub struct Falso {
    pub puerto: u16,
    pub vistas: Arc<Mutex<Vec<String>>>,
}

/// `contestar` da el tipo y el cuerpo, o nada (404). Entiende los rangos.
pub fn servir(contestar: impl Fn(&Peticion) -> Option<(&'static str, Arc<Vec<u8>>)> + Send + Sync + 'static) -> Falso {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let puerto = l.local_addr().unwrap().port();
    let vistas: Arc<Mutex<Vec<String>>> = Arc::default();
    let (v, contestar) = (vistas.clone(), Arc::new(contestar));
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let (v, c) = (v.clone(), contestar.clone());
            std::thread::spawn(move || atender(s, &v, &*c));
        }
    });
    Falso { puerto, vistas }
}

fn atender(mut s: TcpStream, vistas: &Mutex<Vec<String>>, contestar: &dyn Fn(&Peticion) -> Option<(&'static str, Arc<Vec<u8>>)>) {
    let (mut datos, mut buf) = (Vec::new(), [0; 8192]);
    loop {
        let fin = loop {
            if let Some(p) = datos.windows(4).position(|w| w == b"\r\n\r\n") {
                break p;
            }
            match s.read(&mut buf) {
                Ok(n) if n > 0 => datos.extend_from_slice(&buf[..n]),
                _ => return,
            }
        };
        let cabeza = String::from_utf8_lossy(&datos[..fin]).into_owned();
        let mut lineas = cabeza.split("\r\n");
        let mut una = lineas.next().unwrap().split(' ');
        let (metodo, ruta) = (una.next().unwrap().to_owned(), una.next().unwrap().to_owned());
        let cabeceras: Vec<_> = lineas.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.to_owned(), v.trim().to_owned())).collect();
        let largo: usize = cabeceras.iter().find(|h| h.0.eq_ignore_ascii_case("content-length")).map_or(0, |h| h.1.parse().unwrap());
        while datos.len() < fin + 4 + largo {
            match s.read(&mut buf) {
                Ok(n) if n > 0 => datos.extend_from_slice(&buf[..n]),
                _ => return,
            }
        }
        let cuerpo = String::from_utf8_lossy(&datos[fin + 4..fin + 4 + largo]).into_owned();
        datos.drain(..fin + 4 + largo);
        vistas.lock().unwrap().push(format!("{metodo} {ruta} {cuerpo}"));
        let p = Peticion { metodo, ruta, cabeceras, cuerpo };
        let (estado, extra, tipo, trozo) = match contestar(&p) {
            None => (404, String::new(), "text/plain", Vec::new()),
            Some((tipo, d)) => match p.rango().filter(|r| r.0 < d.len()) {
                Some((a, b)) => {
                    let b = b.map_or(d.len(), |b| (b + 1).min(d.len()));
                    (206, format!("Content-Range: bytes {a}-{}/{}\r\n", b - 1, d.len()), tipo, d[a..b].to_vec())
                }
                None => (200, "Accept-Ranges: bytes\r\n".into(), tipo, d.to_vec()),
            },
        };
        let c = format!("HTTP/1.1 {estado} X\r\nContent-Type: {tipo}\r\nContent-Length: {}\r\n{extra}\r\n", trozo.len());
        if s.write_all(c.as_bytes()).is_err() || p.metodo != "HEAD" && s.write_all(&trozo).is_err() {
            return;
        }
    }
}

pub fn pedir(puerto: u16, ruta: &str) -> (String, Vec<u8>) {
    let mut s = TcpStream::connect(("127.0.0.1", puerto)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(format!("GET {ruta} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
    let mut v = Vec::new();
    s.read_to_end(&mut v).unwrap();
    let p = v.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    (String::from_utf8_lossy(&v[..p]).into_owned(), v[p + 4..].to_vec())
}

// ---------- Discord ----------

/// Una tubería con otro nombre que contesta como Discord. Da el prefijo y lo recibido.
pub fn discord() -> (String, Arc<Mutex<Vec<Value>>>) {
    let prefijo = format!("echoplex-prueba-union-{}-", std::process::id());
    let recibido: Arc<Mutex<Vec<Value>>> = Arc::default();
    let (nombre, r) = (HSTRING::from(format!(r"\\.\pipe\{prefijo}0")), recibido.clone());
    let h = unsafe { CreateNamedPipeW(&nombre, PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_TYPE_BYTE, 1, 65536, 65536, 0, None) };
    assert!(!h.is_invalid());
    let h = h.0 as usize;
    std::thread::spawn(move || {
        let _ = unsafe { ConnectNamedPipe(HANDLE(h as _), None) };
        let mut f = unsafe { File::from_raw_handle(h as _) };
        let mut c = [0; 8];
        while f.read_exact(&mut c).is_ok() {
            let mut cuerpo = vec![0; u32::from_le_bytes(c[4..].try_into().unwrap()) as usize];
            f.read_exact(&mut cuerpo).unwrap();
            r.lock().unwrap().push(serde_json::from_slice(&cuerpo).unwrap());
            if c[0] == 0 {
                let v = json!({ "cmd": "DISPATCH", "evt": "READY", "data": { "user": { "username": "falso" } } }).to_string();
                let _ = f.write_all(&[&1u32.to_le_bytes()[..], &(v.len() as u32).to_le_bytes(), v.as_bytes()].concat());
            }
        }
    });
    (prefijo, recibido)
}
