//! Para medir: un servidor en 127.0.0.1 con 10 000 canciones inventadas; dice lo que ocupa lo suyo y espera a la entrada.

#[path = "../tests/comun/mod.rs"]
mod comun;

use movil::Servidor;
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Cuenta;
static VIVOS: AtomicUsize = AtomicUsize::new(0);
static PICO: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Cuenta {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        PICO.fetch_max(VIVOS.fetch_add(l.size(), Relaxed) + l.size(), Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        VIVOS.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static MEMORIA: Cuenta = Cuenta;

fn main() {
    let falso = Arc::new(comun::Falso::inflado(std::env::args().nth(1).and_then(|n| n.parse().ok()).unwrap_or(10_000)));
    let ajustes = comun::ajustes(&falso.estado, std::env::temp_dir().join("movil-reposo"));
    let servidor = Servidor::new(falso, ajustes);
    let puerto = servidor.arrancar(Ipv4Addr::LOCALHOST.into(), 0).unwrap();
    let antes = VIVOS.load(Relaxed);
    for url in ["ping?", "getArtists?", "getArtists?", "getAlbumList2?type=newest&size=500&", "search3?query=&songCount=500&", "search3?query=tema&f=json&"] {
        PICO.store(VIVOS.load(Relaxed), Relaxed);
        let base = VIVOS.load(Relaxed);
        let t = std::time::Instant::now();
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, puerto)).unwrap();
        write!(s, "GET /rest/{url}u=echoplex&p=clave-de-prueba HTTP/1.1\r\nConnection: close\r\n\r\n").unwrap();
        let mut r = Vec::new();
        s.read_to_end(&mut r).unwrap();
        let (ms, largo) = (t.elapsed().as_secs_f64() * 1000.0, r.len());
        drop(r);
        println!("{url}: {largo} bytes en {ms:.1} ms, pico +{} KB", (PICO.load(Relaxed) - base) / 1024);
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    println!("retenido tras las peticiones: {} KB", (VIVOS.load(Relaxed) - antes) / 1024);
    println!("LISTO");
    let _ = std::io::stdin().read_line(&mut String::new());
}
