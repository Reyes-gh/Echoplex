//! HttpLite, hablándole como lo hacen las apps del móvil.

use super::wait;
use crate::cancel::lock;
use crate::httplite::{Body, HttpLite, Response};
use crate::process;
use crate::{Cancel, tailscale};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct OnDrop(Arc<AtomicUsize>);
impl Drop for OnDrop {
    fn drop(&mut self) {
        self.0.fetch_add(1, SeqCst);
    }
}

fn start(closed: Arc<AtomicUsize>) -> HttpLite {
    let handler = Arc::new(move |r: crate::httplite::Request| match r.path.as_str() {
        "/eco" => Response::text(200, format!("{} {:?} {}", r.method, r.query, r.remote)).header("X-Título", "sí\r\nInyectada: 1"),
        "/cancion" => {
            let file = OnDrop(closed.clone());
            let write = move |out: &mut dyn Write, _: &Cancel| {
                let _file = file;
                (0..100).try_for_each(|_| out.write_all(&[7; 10_000]))
            };
            Response::new("audio/mpeg", Body::Writer(Some(1_000_000), Box::new(write)))
        }
        "/sin-largo" => Response::new("audio/mpeg", Body::Writer(None, Box::new(|out, _| out.write_all(b"abc")))),
        "/para" => {
            let file = OnDrop(closed.clone());
            let write = move |_: &mut dyn Write, ct: &Cancel| {
                let _file = file;
                ct.sleep(Duration::from_secs(20));
                Ok(())
            };
            Response::new("audio/mpeg", Body::Writer(Some(1), Box::new(write)))
        }
        "/comun" => Response::new("image/jpeg", Body::Shared(Arc::new(vec![1; 40_000]))),
        "/falla" => panic!("prueba"),
        _ => Response::text(404, "no está"),
    });
    HttpLite::with(Ipv4Addr::LOCALHOST.into(), 0, handler, Duration::from_millis(400)).unwrap()
}

fn connect(s: &HttpLite) -> TcpStream {
    let c = TcpStream::connect(("127.0.0.1", s.port())).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    c
}

/// La cabecera y el cuerpo de una respuesta.
fn answer(c: &mut TcpStream, body: bool) -> (String, Vec<u8>) {
    let mut head = Vec::new();
    let mut b = [0];
    while !head.ends_with(b"\r\n\r\n") {
        assert_eq!(c.read(&mut b).unwrap(), 1, "cortada tras {:?}", String::from_utf8_lossy(&head));
        head.push(b[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let mut out = Vec::new();
    match head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).map(|l| l.parse::<usize>().unwrap()) {
        Some(n) if body => {
            out.resize(n, 0);
            c.read_exact(&mut out).unwrap();
        }
        None if body => drop(c.read_to_end(&mut out)),
        _ => {}
    }
    (head, out)
}

#[test]
fn peticiones() {
    let closed = Arc::new(AtomicUsize::new(0));
    let s = start(closed.clone());
    let mut c = connect(&s);
    // dos peticiones seguidas en el mismo paquete, por la misma conexión
    c.write_all(b"GET /eco?a=1&A=dos+%C3%B1 HTTP/1.1\r\nHost: x\r\n\r\nPOST /%65co?q=1 HTTP/1.1\r\nX-Forwarded-For: 9.9.9.9, ::ffff:100.64.0.7\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 7\r\n\r\nid=5&x=").unwrap();
    let (h, b) = answer(&mut c, true);
    assert_eq!(
        h,
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 43\r\nX-Título: s?Inyectada: 1\r\nServer: Echoplex\r\nConnection: keep-alive\r\n\r\n"
            .replace("43", &b.len().to_string())
    );
    assert_eq!(String::from_utf8(b).unwrap(), r#"GET [("a", "1"), ("A", "dos ñ")] 127.0.0.1"#);
    assert_eq!(String::from_utf8(answer(&mut c, true).1).unwrap(), r#"POST [("q", "1"), ("id", "5"), ("x", "")] 100.64.0.7"#);
    let mut ask = |path: &str, body: bool, method: &str| {
        c.write_all(format!("{method} {path} HTTP/1.1\r\n\r\n").as_bytes()).unwrap();
        answer(&mut c, body)
    };
    assert_eq!(ask("/cancion", true, "GET").1.len(), 1_000_000);
    assert!(ask("/cancion", false, "HEAD").0.contains("Content-Length: 1000000"));
    assert_eq!(closed.load(SeqCst), 2); // el archivo se suelta siempre, también con HEAD
    assert_eq!(ask("/comun", true, "GET").1, vec![1; 40_000]);
    assert!(ask("/nada", true, "GET").0.starts_with("HTTP/1.1 404 Not Found"));
    assert!(ask("/falla", true, "GET").0.starts_with("HTTP/1.1 500"));
    let (h, b) = ask("/sin-largo", true, "GET");
    assert!(h.contains("Connection: close") && b == b"abc");
}

#[test]
fn limites_y_parada() {
    let closed = Arc::new(AtomicUsize::new(0));
    let s = start(closed.clone());
    let ends = |c: &mut TcpStream| matches!(c.read(&mut [0; 10]), Ok(0) | Err(_));
    // cabecera enorme, cuerpo enorme, sin sentido, HTTP/1.0
    for bad in [format!("GET / HTTP/1.1\r\nA: {}", "x".repeat(40_000)), "POST / HTTP/1.1\r\nContent-Length: 2000000\r\n\r\n".into(), "hola\r\n\r\n".into()] {
        let mut c = connect(&s);
        let _ = c.write_all(bad.as_bytes());
        assert!(ends(&mut c));
    }
    let mut c = connect(&s);
    c.write_all(b"GET /eco HTTP/1.0\r\n\r\n").unwrap();
    assert!(answer(&mut c, true).0.contains("Connection: close") && ends(&mut c));
    // quien no pide nada se queda sin sitio
    let (mut c, t) = (connect(&s), Instant::now());
    let r = c.read(&mut [0; 10]);
    assert!(matches!(r, Ok(0) | Err(_)) && (300..1500).contains(&t.elapsed().as_millis()), "{r:?} {:?}", t.elapsed());
    // como mucho 48 a la vez
    let mut many: Vec<_> = (0..60).map(|_| connect(&s)).collect();
    let served = many.iter_mut().filter_map(|c| c.write_all(b"HEAD /eco HTTP/1.1\r\n\r\n").ok().and_then(|()| c.read(&mut [0; 9]).ok())).filter(|n| *n == 9).count();
    assert_eq!(served, 48);
    drop(many);
    wait("sitio libre", Duration::from_secs(3), || {
        let mut c = connect(&s);
        c.write_all(b"HEAD /eco HTTP/1.1\r\n\r\n").is_ok() && matches!(c.read(&mut [0; 9]), Ok(9))
    });
    // al parar se corta lo que esté sonando y el puerto queda libre
    let mut c = connect(&s);
    c.write_all(b"GET /para HTTP/1.1\r\n\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let port = s.port();
    let t = Instant::now();
    drop(s);
    assert!(t.elapsed() < Duration::from_millis(500));
    wait("cierre", Duration::from_secs(2), || closed.load(SeqCst) == 1);
    wait("puerto", Duration::from_secs(2), || std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
}

#[test]
fn programas_externos() {
    let cmd = std::env::var("ComSpec").unwrap();
    let ct = Cancel::new();
    let sec = Duration::from_secs;
    let r = process::run(&cmd, "/c findstr x & echo mal 1>&2 & exit 3", "é x\r\n".as_bytes(), sec(10), &ct).ok().unwrap();
    assert_eq!((r.code, r.stdout.trim(), r.stderr.trim()), (3, "é x", "mal"));
    let t = Instant::now();
    let slow = "/c ping -n 20 127.0.0.1";
    assert!(matches!(process::run(&cmd, slow, b"", Duration::from_millis(300), &ct), Err(process::Failure::Timeout)));
    let c2 = ct.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        c2.cancel();
    });
    assert!(matches!(process::run(&cmd, slow, b"", sec(30), &ct), Err(process::Failure::Cancelled)));
    assert!(t.elapsed() < sec(3));
    assert!(matches!(process::run(r"X:\no\existe.exe", "", b"", sec(1), &Cancel::new()), Err(process::Failure::NotStarted(_))));
}

#[test]
fn tailscale_direcciones() {
    for (ip, yes) in [("100.64.0.1", true), ("100.127.255.255", true), ("100.128.0.1", false), ("100.63.0.1", false), ("fd7a::1", false)] {
        assert_eq!(tailscale::is_tailscale_address(ip.parse().unwrap()), yes, "{ip}");
    }
    // que mirar los adaptadores de este PC no falle, los tenga o no
    let seen = Mutex::new(None);
    *lock(&seen) = Some(tailscale::detect(&Cancel::new()));
    assert!(lock(&seen).is_some());
}
