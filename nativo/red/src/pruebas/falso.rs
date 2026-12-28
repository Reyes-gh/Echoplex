//! El servidor falso.

use crate::cancel::lock;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

pub struct Req {
    pub method: String,
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Req {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.as_str())
    }

    /// El rango pedido.
    pub fn range(&self) -> Option<(usize, Option<usize>)> {
        let (a, b) = self.header("Range")?.strip_prefix("bytes=")?.split_once('-')?;
        Some((a.parse().ok()?, b.parse().ok()))
    }
}

pub struct Falso {
    pub port: u16,
    /// Las peticiones, como las apunta el oráculo.
    pub log: Arc<Mutex<Vec<String>>>,
}

/// `answer` escribe la respuesta entera; `false` = cerrar la conexión.
pub fn serve(answer: impl Fn(&Req, &mut TcpStream) -> bool + Send + Sync + 'static) -> Falso {
    let (a, b, port) = (0..50)
        .find_map(|_| {
            let a = TcpListener::bind("127.0.0.1:0").ok()?;
            let port = a.local_addr().ok()?.port();
            Some((a, TcpListener::bind(("127.0.0.2", port)).ok()?, port))
        })
        .unwrap();
    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let answer = Arc::new(answer);
    for l in [a, b] {
        let (answer, log) = (answer.clone(), log.clone());
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let (answer, log) = (answer.clone(), log.clone());
                std::thread::spawn(move || connection(s, &log, &*answer));
            }
        });
    }
    Falso { port, log }
}

fn connection(mut s: TcpStream, log: &Mutex<Vec<String>>, answer: &dyn Fn(&Req, &mut TcpStream) -> bool) {
    let _ = s.set_nodelay(true);
    let mut data = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let end = loop {
            if let Some(p) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                break p;
            }
            match s.read(&mut buf) {
                Ok(n) if n > 0 => data.extend_from_slice(&buf[..n]),
                _ => return,
            }
        };
        let head = String::from_utf8_lossy(&data[..end]).into_owned();
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap().split(' ');
        let (method, target) = (first.next().unwrap().to_owned(), first.next().unwrap().to_owned());
        let headers: Vec<_> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.to_owned(), v.trim().to_owned())).collect();
        let mut req = Req { method, target, headers, body: Vec::new() };
        let len: usize = req.header("Content-Length").and_then(|l| l.parse().ok()).unwrap_or(0);
        while data.len() < end + 4 + len {
            match s.read(&mut buf) {
                Ok(n) if n > 0 => data.extend_from_slice(&buf[..n]),
                _ => return,
            }
        }
        req.body = data[end + 4..end + 4 + len].to_vec();
        data.drain(..end + 4 + len);
        let mut line = format!("{} {}", req.method, req.target);
        for h in ["User-Agent", "Authorization", "Prefer", "Accept", "Content-Type"] {
            if let Some(v) = req.header(h) {
                line += &format!("\n{h}: {v}");
            }
        }
        if !req.body.is_empty() {
            line += &format!("\n\n{}", String::from_utf8_lossy(&req.body));
        }
        lock(log).push(line);
        if !answer(&req, &mut s) {
            return;
        }
    }
}

/// Una respuesta normal y corriente.
pub fn reply(s: &mut TcpStream, req: &Req, status: u16, headers: &str, body: &[u8]) -> bool {
    let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\n{headers}\r\n", body.len());
    s.write_all(head.as_bytes()).is_ok() && (req.method == "HEAD" || s.write_all(body).is_ok())
}

/// Un archivo con soporte de rangos.
pub fn file(s: &mut TcpStream, req: &Req, data: &[u8]) -> bool {
    match req.range() {
        Some((a, _)) if a >= data.len() => reply(s, req, 416, &format!("Content-Range: bytes */{}\r\n", data.len()), b""),
        Some((a, b)) => {
            let b = b.map_or(data.len(), |b| (b + 1).min(data.len()));
            reply(s, req, 206, &format!("Content-Type: audio/mpeg\r\nContent-Range: bytes {a}-{}/{}\r\n", b - 1, data.len()), &data[a..b])
        }
        None => reply(s, req, 200, "Content-Type: audio/mpeg\r\nAccept-Ranges: bytes\r\n", data),
    }
}

/// Datos que se reconocen por su posición.
pub fn data(len: usize) -> Vec<u8> {
    (0..len).map(|i| ((i as u32).wrapping_mul(2_654_435_761) >> 23) as u8).collect()
}
