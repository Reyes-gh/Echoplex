//! Cortes a media canción, muchas conexiones a la vez, rangos y parámetros raros, y lo de emparejar.

mod comun;

use movil::{Servidor, emparejar};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

const AUT: &str = "u=echoplex&p=clave-de-prueba&c=Prueba";

fn abrir(puerto: u16, url: &str, cabeceras: &str) -> TcpStream {
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, puerto)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(format!("GET {url} HTTP/1.1\r\n{cabeceras}Connection: close\r\n\r\n").as_bytes()).unwrap();
    s
}

fn estado(mut s: TcpStream) -> u16 {
    let mut todo = Vec::new();
    s.read_to_end(&mut todo).unwrap();
    String::from_utf8_lossy(&todo).split(' ').nth(1).and_then(|x| x.parse().ok()).unwrap_or(0)
}

#[test]
fn aguanta() {
    let falso = Arc::new(comun::Falso::new());
    let de = |fin: &str| {
        let d = falso.datos.lock().unwrap();
        let c = d.0.canciones.iter().position(|c| c.s("ruta").ends_with(fin)).unwrap();
        c as u32
    };
    let (grande, wav) = (de("larga.flac"), de("suelta.wav"));
    let ajustes = comun::ajustes(&falso.estado, std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("robustez"));
    let registro = ajustes.datos.join("movil.log");
    let servidor = Servidor::new(falso.clone(), ajustes);
    let puerto = servidor.arrancar(Ipv4Addr::LOCALHOST.into(), 0).unwrap();
    let id = |n: u32| {
        // el mismo identificador que da el servidor
        let mut s = abrir(puerto, &format!("/rest/search3?{AUT}&query=&songCount=100&f=json"), "");
        let mut t = String::new();
        s.read_to_string(&mut t).unwrap();
        let ruta = falso.estado["canciones"][n as usize]["relativa"].as_str().unwrap().replace('\\', "/");
        let v: serde_json::Value = serde_json::from_str(&t[t.find("\r\n\r\n").unwrap() + 4..]).unwrap();
        let canciones = v["subsonic-response"]["searchResult3"]["song"].as_array().unwrap();
        canciones.iter().find(|c| c["path"] == ruta.as_str()).unwrap()["id"].as_str().unwrap().to_string()
    };
    let (grande, wav) = (id(grande), id(wav));

    // cortar a media canción (tal cual y convirtiendo) no tumba nada
    for url in [format!("/rest/stream?{AUT}&id={grande}"), format!("/rest/stream?{AUT}&id={wav}&maxBitRate=320")] {
        for _ in 0..20 {
            let mut s = abrir(puerto, &url, "");
            let mut b = [0; 1000];
            s.read_exact(&mut b).unwrap();
        }
    }
    // a la vez
    let todas: Vec<_> = (0..40)
        .map(|i| {
            let url = match i % 3 {
                0 => format!("/rest/stream?{AUT}&id={grande}"),
                1 => format!("/rest/getAlbumList2?{AUT}&type=newest"),
                _ => format!("/rest/getCoverArt?{AUT}&id={wav}&size=200"),
            };
            std::thread::spawn(move || estado(abrir(puerto, &url, "")))
        })
        .collect();
    assert!(todas.into_iter().all(|h| h.join().unwrap() == 200));
    // rangos raros
    for r in ["bytes=99999999999999999999-", "bytes=-99999999999999999999", "bytes=9223372036854775807-", "bytes=-9223372036854775807", "bytes=,", "bytes=-"] {
        for url in [format!("/rest/stream?{AUT}&id={grande}"), format!("/rest/stream?{AUT}&id={wav}&maxBitRate=64")] {
            let e = estado(abrir(puerto, &url, &format!("Range: {r}\r\n")));
            assert!(matches!(e, 200 | 206 | 416), "{r}: {e}");
        }
    }
    // parámetros malos: contesta, sin errores internos
    let largo = "a".repeat(20_000);
    for p in [
        "getAlbumList2&type=newest&size=999999999999&offset=-5".to_string(),
        "stream&id=tr-zzzzzzzzzzzzzzzz".into(),
        format!("stream&id={wav}&maxBitRate=64&timeOffset=inf"),
        format!("stream&id={wav}&maxBitRate=64&timeOffset=NaN"),
        format!("stream&id={wav}&maxBitRate=-2147483648"),
        "search3&query=%FF%FE%00".into(),
        format!("search3&query={largo}"),
        "getMusicDirectory&id=%E2%82".into(),
        "getCoverArt&id=pl-".into(),
        "getCoverArt&size=2147483647".into(),
        "scrobble&id=x&time=abc".into(),
        format!("savePlayQueue&id={wav}&position=9223372036854775807"),
        "getPlayQueue&x".into(),
        "updatePlaylist&songIndexToRemove=1".into(),
        "getRandomSongs&fromYear=x&toYear=-1".into(),
    ] {
        let (metodo, resto) = p.split_once('&').unwrap();
        let e = estado(abrir(puerto, &format!("/rest/{metodo}?{AUT}&{resto}"), ""));
        assert!(e != 500 && e != 0, "{p}: {e}");
    }
    assert_eq!(estado(abrir(puerto, "/rest/%", "")), 200); // sin usuario: error 10 en el XML
    // parar corta y deja de escuchar
    let mut a_medias = abrir(puerto, &format!("/rest/stream?{AUT}&id={grande}"), "");
    a_medias.read_exact(&mut [0; 10]).unwrap();
    servidor.parar();
    assert!(servidor.puerto().is_none());
    let _ = a_medias.read_to_end(&mut Vec::new());
    assert!(TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, puerto).into(), Duration::from_millis(500)).is_err());
    let log = std::fs::read_to_string(registro).unwrap();
    assert!(log.contains("escuchando en 127.0.0.1") && log.contains("en MP3 de 320 kbps") && !log.contains("clave-de-prueba"));
}

#[test]
fn emparejar_movil() {
    let a = emparejar::nueva_clave();
    assert!(a.len() == 16 && a.chars().all(|c| c.is_ascii_alphanumeric() && !"0O1lI".contains(c)) && a != emparejar::nueva_clave());
    assert_eq!(
        emparejar::enlace_qr("MI PC", Some(Ipv4Addr::new(10, 0, 0, 2)), 4040, Some("http://pc.ts.net:4040"), "echoplex", "a b&c"),
        "echoplex://conectar?v=1&n=MI%20PC&l=http%3A%2F%2F10.0.0.2%3A4040&r=http%3A%2F%2Fpc.ts.net%3A4040&u=echoplex&p=a%20b%26c"
    );
    assert_eq!(emparejar::nombre_tailscale("Mi_PC-ñ "), "echoplex-mi-pc");
    assert_eq!(emparejar::limpiar_usuario(" a b\t"), "ab");
    assert!(emparejar::direcciones_locales().iter().all(|ip| !ip.is_loopback() && !ip.is_link_local()));
    assert_eq!(movil::tipo_contenido(r"C:\x.OPUS"), "audio/ogg");
}
