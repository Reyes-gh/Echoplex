//! La red de verdad: redirecciones, cortes, servidores mudos y archivos a medio bajar.

use super::falso::{Falso, data, file, reply, serve};
use super::{Dir, net, wait};
use crate::cancel::lock;
use crate::http::{Request, send};
use crate::*;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

const SEC: Duration = Duration::from_secs(1);

fn get(f: &Falso, path: &str) -> Request {
    Request::get(format!("http://127.0.0.1:{}{path}", f.port))
}

fn soon(s: u64) -> Option<Instant> {
    Some(Instant::now() + SEC * s as u32)
}

fn count(f: &Falso, what: &str) -> usize {
    lock(&f.log).iter().filter(|l| l.contains(what)).count()
}

fn wait_closed(s: &mut TcpStream) {
    let _ = s.set_read_timeout(Some(SEC * 20));
    let _ = s.read(&mut [0; 16]);
}

#[test]
fn redirecciones() {
    let f = serve(|req, s| {
        let port = s.local_addr().unwrap().port();
        match req.target.as_str() {
            "/a" => reply(s, req, 302, "Location: /b?x=1\r\n", b"fuera"),
            "/b?x=1" => reply(s, req, 301, &format!("Location: http://127.0.0.2:{port}/c%20d\r\n"), b""),
            "/bucle" => reply(s, req, 302, "Location: /bucle\r\n", b""),
            "/post307" => reply(s, req, 307, "Location: /fin\r\n", b""),
            "/post302" => reply(s, req, 302, "Location: /fin\r\n", b""),
            _ => reply(s, req, 200, "", format!("{} {}", req.target, req.header("Authorization").unwrap_or("sin permiso")).as_bytes()),
        }
    });
    let ct = Cancel::new();
    let mut r = send(&get(&f, "/a").header("Authorization", "Token x"), &ct, soon(5)).unwrap();
    assert_eq!((r.status, r.url.to_string()), (200, format!("http://127.0.0.2:{}/c%20d", f.port)));
    assert_eq!(r.text(soon(5)).unwrap(), "/c%20d sin permiso"); // la clave no viaja a otra dirección
    let r = send(&get(&f, "/bucle"), &ct, soon(20)).unwrap();
    assert_eq!((r.status, count(&f, "/bucle")), (302, 51));
    let post = |p: &str| send(&Request::post(format!("http://127.0.0.1:{}{p}", f.port), "text/plain", b"hola".to_vec()), &ct, soon(5)).unwrap();
    post("/post307");
    post("/post302");
    let log = lock(&f.log);
    let ends: Vec<_> = log.iter().filter(|l| l.contains("/fin")).map(String::as_str).collect();
    assert!(ends[0].starts_with("POST") && ends[0].ends_with("hola") && ends[1] == "GET /fin", "{ends:?}");
}

#[test]
fn respuestas_raras() {
    let f = serve(|req, s| {
        let mut raw = |t: &str| s.write_all(t.as_bytes()).is_ok();
        match req.target.as_str() {
            "/corta" => raw("HTTP/1.1 200 X\r\nContent-Length: 100\r\n\r\nsolo esto") && false,
            "/trozos" => raw("HTTP/1.1 200 X\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nhola\r\n5\r\n mund\r\n1\r\no\r\n0\r\n\r\n"),
            "/trozos-corta" => raw("HTTP/1.1 200 X\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nhola\r\n9\r\nme") && false,
            "/sin-largo" => raw("HTTP/1.1 200 X\r\nConnection: close\r\n\r\nhasta el final") && false,
            "/basura" => raw("esto no es HTTP\r\n\r\n") && false,
            "/nada" => false,
            "/lenta" => {
                let mut ok = raw("HTTP/1.1 200 X\r\nContent-Length: 5\r\n\r\n");
                for b in ["l", "e", "n", "t", "a"] {
                    std::thread::sleep(Duration::from_millis(100));
                    ok &= s.write_all(b.as_bytes()).is_ok();
                }
                ok
            }
            _ => reply(s, req, 404, "", b""),
        }
    });
    let ct = Cancel::new();
    let text = |p: &str| send(&get(&f, p), &ct, soon(5)).and_then(|mut r| r.text(soon(5)));
    assert_eq!(text("/trozos").unwrap(), "hola mundo");
    assert_eq!(text("/sin-largo").unwrap(), "hasta el final");
    assert_eq!(text("/lenta").unwrap(), "lenta");
    for p in ["/corta", "/trozos-corta", "/basura", "/nada"] {
        assert!(matches!(text(p), Err(NetError::Connection(_))), "{p}: {:?}", text(p));
    }
    // un puerto cerrado
    assert!(matches!(send(&Request::get("http://127.0.0.1:9/"), &ct, soon(20)), Err(NetError::Connection(_))));
}

/// Cancelar corta de verdad: el servidor ve cerrarse la conexión, y quien esperaba vuelve al momento.
#[test]
fn cancelar_y_plazos() {
    let (closed, arrived) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (c, a) = (closed.clone(), arrived.clone());
    let f = serve(move |req, s| {
        if req.target == "/a-medias" {
            let _ = s.write_all(b"HTTP/1.1 200 X\r\nContent-Length: 1000\r\n\r\nprincipio");
        }
        a.fetch_add(1, SeqCst);
        wait_closed(s); // muda
        c.fetch_add(1, SeqCst);
        false
    });
    let quick = |t: Instant| assert!(t.elapsed() < Duration::from_millis(400), "tardó {:?}", t.elapsed());
    for turn in 1..=20 {
        let path = if turn % 2 == 0 { "/muda" } else { "/a-medias" };
        let ct = Cancel::new();
        let (c2, a) = (ct.clone(), arrived.clone());
        // en cuanto la petición está en el servidor
        let cut = std::thread::spawn(move || {
            wait("petición", SEC * 10, || a.load(SeqCst) == turn);
            std::thread::sleep(Duration::from_millis(turn as u64 % 7 * 5));
            c2.cancel();
            Instant::now()
        });
        let r = send(&get(&f, path), &ct, soon(30)).and_then(|mut r| r.bytes(10_000, soon(30)));
        assert!(matches!(r, Err(NetError::Cancelled)), "{r:?}");
        quick(cut.join().unwrap());
        wait("cierre", SEC * 2, || closed.load(SeqCst) == turn);
    }
    // y el plazo, igual
    for path in ["/muda", "/a-medias"] {
        let t = Instant::now() + Duration::from_millis(300);
        let r = send(&get(&f, path), &Cancel::new(), Some(t)).and_then(|mut r| r.bytes(10_000, Some(t)));
        assert!(matches!(r, Err(NetError::Timeout)), "{r:?}");
        quick(t);
    }
    wait("cierre", SEC * 2, || closed.load(SeqCst) == arrived.load(SeqCst));
}

// ---------- archivos ----------

const SIZE: usize = 3_000_123;

fn playback() -> OpenOptions {
    OpenOptions { block: 64 * 1024, stream: true, playback: true, ahead: 0 }
}

fn open(f: &Falso, dir: &Dir, path: &str, opt: OpenOptions) -> Result<Arc<RemoteFile>, NetError> {
    RemoteFile::open(&net(dir, f.port), &format!("http://127.0.0.1:{}{path}", f.port), "prueba.mp3", opt, &Cancel::new(), None)
}

fn read_everything(file: &Arc<RemoteFile>) -> Vec<u8> {
    let mut all = Vec::new();
    RemoteStream::new(file.clone()).read_to_end(&mut all).unwrap();
    all
}

#[test]
fn archivo_con_y_sin_rangos() {
    let whole = Arc::new(data(SIZE));
    let w = whole.clone();
    let f = serve(move |req, s| match req.target.as_str() {
        "/lista" => reply(s, req, 302, "Location: /final\r\n", b""),
        "/sin-rangos" => reply(s, req, 200, "Content-Type: audio/mpeg\r\n", &w),
        _ => file(s, req, &w),
    });
    let dir = Dir::new();
    for path in ["/lista", "/sin-rangos"] {
        for opt in [playback(), OpenOptions { block: 32 * 1024, stream: false, playback: false, ahead: 0 }] {
            let r = open(&f, &dir, path, opt).unwrap();
            assert_eq!(r.len(), SIZE as u64);
            let mut s = RemoteStream::new(r.clone());
            // el final, el medio y vuelta al principio, a trozos desiguales
            for at in [SIZE - 10, SIZE / 2 + 7, 0, 70_000, SIZE - 100_000] {
                s.seek(SeekFrom::Start(at as u64)).unwrap();
                let mut b = vec![0; 5000.min(SIZE - at)];
                s.read_exact(&mut b).unwrap();
                assert_eq!(b, whole[at..at + b.len()], "{path} {at}");
            }
            assert_eq!(s.seek(SeekFrom::End(0)).unwrap(), SIZE as u64);
            assert_eq!(s.read(&mut [0; 10]).unwrap(), 0);
            drop(s);
            assert!(read_everything(&r) == *whole);
            r.close();
        }
    }
    // la redirección solo se sigue la primera vez de cada apertura
    assert_eq!(count(&f, "/lista"), 2);
}

/// La descarga se corta cada poco: la música sigue entera.
#[test]
fn cortes_a_media_descarga() {
    let whole = Arc::new(data(SIZE));
    let w = whole.clone();
    let f = serve(move |req, s| {
        let (a, b) = req.range().unwrap_or((0, None));
        let b = b.map_or(SIZE, |b| (b + 1).min(SIZE));
        let head = format!("HTTP/1.1 206 X\r\nContent-Type: audio/mpeg\r\nContent-Length: {}\r\nContent-Range: bytes {a}-{}/{SIZE}\r\n\r\n", b - a, b - 1);
        let _ = s.write_all(head.as_bytes());
        let _ = s.write_all(&w[a..b.min(a + 700_000)]);
        b - a <= 700_000
    });
    let r = open(&f, &Dir::new(), "/x", playback()).unwrap();
    assert!(read_everything(&r) == *whole);
}

#[test]
fn errores_del_servidor() {
    let f = serve(|req, s| {
        let code: u16 = req.target[1..].parse().unwrap_or(0);
        match code {
            0 => reply(s, req, 200, "Content-Type: text/html; charset=utf-8\r\n", b"<html>cuota</html>"),
            _ => reply(s, req, code, "Retry-After: 0\r\n", b""),
        }
    });
    let dir = Dir::new();
    let fails = |p: &str| open(&f, &dir, p, playback()).err().unwrap();
    assert_eq!(fails("/404").to_string(), "el archivo ya no está en la carpeta en línea");
    assert_eq!(fails("/403").to_string(), "no hay permiso para leer el archivo (¿la carpeta sigue compartida?)");
    assert!(fails("/429").to_string().starts_with("el servidor pide esperar"));
    assert_eq!(count(&f, "/429"), 5); // la primera y 4 más
    assert_eq!(fails("/500").status(), Some(500));
    assert!(fails("/pagina").to_string().contains("una página en vez del archivo"));
}

/// Una lectura parada en un servidor mudo se corta desde otro hilo, y el archivo sigue sirviendo.
#[test]
fn cortar_una_lectura_parada() {
    let whole = Arc::new(data(SIZE));
    let (w, mute) = (whole.clone(), Arc::new(AtomicBool::new(true)));
    let m = mute.clone();
    let f = serve(move |req, s| {
        if m.load(SeqCst) && req.range().is_some() {
            // da el primer trozo y se calla
            let _ = write!(s, "HTTP/1.1 206 X\r\nContent-Length: {SIZE}\r\nContent-Range: bytes 0-{}/{SIZE}\r\n\r\n", SIZE - 1);
            let _ = s.write_all(&w[..70_000]);
            wait_closed(s);
            return false;
        }
        file(s, req, &w)
    });
    let r = open(&f, &Dir::new(), "/x", playback()).unwrap();
    for how in 0..2 {
        let mut s = RemoteStream::new(r.clone());
        let control = s.control();
        s.seek(SeekFrom::Start(500_000)).unwrap();
        let c2 = control.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            if how == 0 { c2.interrupt() } else { c2.cancel() }
        });
        let t = Instant::now();
        assert!(s.read(&mut [0; 100]).is_err());
        assert!(t.elapsed() < Duration::from_millis(600) && t.elapsed() > Duration::from_millis(150), "{:?}", t.elapsed());
        assert!(control.broken());
    }
    // cerrarlo despierta también a quien lee sin señal propia
    let r2 = r.clone();
    let reader = std::thread::spawn(move || r2.read_at(900_000, &mut [0; 100], &Cancel::new()));
    std::thread::sleep(Duration::from_millis(200));
    let t = Instant::now();
    r.close();
    assert!(reader.join().unwrap().is_err() && t.elapsed() < Duration::from_millis(400));
    mute.store(false, SeqCst);
    let r = open(&f, &Dir::new(), "/x", playback()).unwrap();
    assert!(read_everything(&r) == *whole);
}

/// Con una copia de los datos en otra carpeta, las canciones se llaman igual que en los originales (si no, sus etiquetas,
/// favoritas y listas guardadas no se reconocen) y lo que se guarda va a la copia.
#[test]
fn mismos_nombres_en_una_copia() {
    let dir = Dir::new();
    let names = "C:\\datos\\Echoplex\\online".to_string();
    let copy = || OnlineLibrary::new(Net::new(Config { online_names: Some(names.clone()), ..Config::new(&dir.0, (2, 0, 5)) }));
    let src = OnlineSource { id: "ab12".into(), name: "P".into(), url: "http://x.test/".into(), enabled: true };
    let lib = copy();
    lib.add(src.clone());
    lib.set_index(&src, OnlineIndex { files: vec![OnlineEntry { path: "a\\uno.flac".into(), url: "http://x.test/1".into(), web: None }], ..Default::default() });
    assert!(dir.0.join("online").join("ab12.json").is_file());
    let lib = copy();
    lib.load(vec![src.clone()]);
    let song = format!("{names}\\ab12\\a\\uno.flac");
    assert_eq!((lib.root_path(&src), lib.song_count(&src)), (format!("{names}\\ab12"), 1));
    assert_eq!(lib.url_of(&song).as_deref(), Some("http://x.test/1"));
    let own = dir.0.join("online").join("ab12").join("a").join("uno.flac");
    assert!(!lib.is_online(&own.to_string_lossy()));
}

/// La siguiente solo se prepara (2 MB) hasta que suena; al soltarla se queda con el principio.
#[test]
fn preparar_y_soltar() {
    let whole = Arc::new(data(12_000_000));
    let w = whole.clone();
    let f = serve(move |req, s| file(s, req, &w));
    let dir = Dir::new();
    let lib = OnlineLibrary::new(net(&dir, f.port));
    let src = OnlineSource { id: "p".into(), name: "P".into(), url: "http://x.test/".into(), enabled: true };
    lib.add(src.clone());
    let url = |n: &str| format!("http://127.0.0.1:{}/{n}", f.port);
    let files = ["uno.flac", "dos.flac"].map(|n| OnlineEntry { path: n.into(), url: url(n), web: None });
    lib.set_index(&src, OnlineIndex { files: files.to_vec(), ..Default::default() });
    let path = |n: &str| format!("{}\\{n}", lib.root_path(&src));
    let ct = Cancel::new();
    let mut one = lib.open_stream(&path("uno.flac"), &ct).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    let ready = one.file().memory();
    assert!((2_000_000..3_000_000).contains(&ready), "preparada: {ready}");
    lib.focus(&path("uno.flac"));
    wait("entera", SEC * 5, || one.file().memory() == whole.len());
    let mut down = lib.open_downloaded(&path("uno.flac"), &ct).unwrap();
    let (mut a, mut b) = (Vec::new(), Vec::new());
    one.read_to_end(&mut a).unwrap();
    down.read_to_end(&mut b).unwrap();
    assert!(a == *whole && b == *whole);
    drop((one, down));
    let two = lib.open_stream(&path("dos.flac"), &ct).unwrap();
    lib.focus(&path("dos.flac"));
    let old = lib.open_files().opened(&url("uno.flac")).unwrap();
    assert!(old.memory() < 1_000_000, "suelta: {}", old.memory());
    assert_eq!(count(&f, "/uno.flac"), 1); // una sola petición para toda la canción
    drop(two);
    lib.open_files().close_unused();
    assert!(lib.open_files().opened(&url("uno.flac")).is_none());
}

/// OneDrive rechaza el permiso caducado: se pide otro y se repite.
#[test]
fn onedrive_renueva_el_permiso() {
    let given = Arc::new(AtomicUsize::new(0));
    let g = given.clone();
    let f = serve(move |req, s| {
        if req.target.contains("token") {
            let n = g.fetch_add(1, SeqCst) + 1;
            return reply(s, req, 200, "Content-Type: application/json\r\n", format!("{{\"token\":\"t{n}\"}}").as_bytes());
        }
        if req.header("Authorization") == Some("Badger t1") && !req.target.contains("shares") { reply(s, req, 401, "", b"") } else { file(s, req, b"datos") }
    });
    let dir = Dir::new();
    // el permiso guardado de otra sesión, que el servidor ya no quiere
    std::fs::create_dir_all(dir.0.join("online")).unwrap();
    std::fs::write(dir.0.join("online/onedrive.json"), r#"{"Token":"t1","Expires":"2099-01-01T00:00:00Z","Redeemed":[],"Otro":1}"#).unwrap();
    given.store(1, SeqCst);
    let n = net(&dir, f.port);
    let url = format!("http://127.0.0.2:{}/x", f.port);
    let r = RemoteFile::open(&n, &url, "x.mp3", OpenOptions::default(), &Cancel::new(), None).unwrap();
    assert_eq!(read_everything(&r), b"datos");
    assert_eq!(count(&f, "Badger t2"), 1);
}

/// Una carátula grande se guarda en pequeño y la segunda vez no se pide.
#[test]
fn caratula_reducida() {
    // un BMP de 900 × 600 (1,6 MB)
    let (wide, high) = (900u32, 600u32);
    let mut bmp = b"BM".to_vec();
    for v in [54 + wide * high * 3, 0, 54, 40, wide, high, 1 | 24 << 16, 0, 0, 0, 0, 0, 0] {
        bmp.extend_from_slice(&v.to_le_bytes());
    }
    bmp.extend((0..wide * high).flat_map(|i| [(i % wide / 4) as u8, (i / wide / 3) as u8, 90]));
    let f = serve(move |req, s| file(s, req, &bmp));
    let dir = Dir::new();
    let src = OnlineSource { id: "p".into(), name: "P".into(), url: "http://x.test/".into(), enabled: true };
    let entry = OnlineEntry { path: "folder.bmp".into(), url: format!("http://127.0.0.1:{}/folder.bmp", f.port), web: None };
    let mut first = Vec::new();
    for turn in 0..2 {
        let lib = OnlineLibrary::new(net(&dir, f.port));
        lib.add(src.clone());
        lib.set_index(&src, OnlineIndex { files: vec![entry.clone()], ..Default::default() });
        let cover = lib.image_cover(&format!("{}\\folder.bmp", lib.root_path(&src)), &Cancel::new()).unwrap();
        assert!(cover.starts_with(&[0xFF, 0xD8, 0xFF]) && cover.len() < 100_000, "{}", cover.len());
        // el tamaño, en la cabecera del JPEG
        let sof = cover.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        assert_eq!(cover[sof + 5..sof + 9], [(427u16 >> 8) as u8, 427u16 as u8, (640u16 >> 8) as u8, 640u16 as u8]);
        if turn == 0 { first = cover } else { assert_eq!(first, cover) }
    }
    assert_eq!(count(&f, "folder.bmp"), 1);
    let name = library::cover_name("imagen|", &entry.url);
    assert!(std::fs::read_dir(dir.0.join("online/covers/p")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(&name)));
}

