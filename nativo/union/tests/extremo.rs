//! De punta a punta: una canción del PC y otra de una carpeta en línea, con tarjeta, Last.fm, Discord y móvil de mentira.

mod comun;
#[path = "../../audio/tests/comun/mod.rs"]
mod tarjeta;

use comun::*;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use union_echoplex::{Aviso, Casa, Opciones};

#[test]
fn de_punta_a_punta() {
    let base = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("extremo");
    let _ = std::fs::remove_dir_all(&base);
    let (dir, disco) = (base.join("datos"), base.join("musica").join("Grupo Uno").join("Disco Uno"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(&disco).unwrap();
    let local = mp3("La del PC", "Grupo Uno", "Disco Uno", 32.0);
    let lejos = Arc::new(mp3("La de lejos", "Grupo Dos", "Disco Dos", 32.0));
    std::fs::write(disco.join("01 local.mp3"), &local).unwrap();
    let cuadro = union_echoplex::imagenes::Imagen { ancho: 300, alto: 300, pixeles: [40, 90, 200].repeat(300 * 300) };
    std::fs::write(disco.join("folder.jpg"), cuadro.a_jpeg(0.9).unwrap()).unwrap();

    let web = {
        let lejos = lejos.clone();
        servir(move |p| match p.ruta.as_str() {
            "/musica/" => Some(("text/html", Arc::new(b"<html><body><a href=\"lejos.mp3\">lejos.mp3</a></body></html>".to_vec()))),
            "/musica/lejos.mp3" => Some(("audio/mpeg", lejos.clone())),
            r if r.starts_with("/lastfm") => {
                let j = if p.cuerpo.contains("updateNowPlaying") {
                    json!({ "nowplaying": { "ignoredMessage": { "code": "0", "#text": "" } } })
                } else {
                    json!({ "scrobbles": { "@attr": { "accepted": 1, "ignored": 0 } } })
                };
                Some(("application/json", Arc::new(j.to_string().into_bytes())))
            }
            r if r.starts_with("/deezer") => Some(("application/json", Arc::new(b"{\"data\":[]}".to_vec()))),
            r if r.starts_with("/itunes") => Some(("application/json", Arc::new(b"{\"results\":[]}".to_vec()))),
            _ => None,
        })
    };
    let u = format!("http://127.0.0.1:{}", web.puerto);
    let (tuberia, discord) = discord();
    let puerto = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let cifrado = |t: &str| datos::secreto::cifrar(t).unwrap();
    let ajustes = json!({
        "MusicRoots": [base.join("musica")],
        "OnlineSources": [{ "Id": "0123456789ab", "Name": "La nube", "Url": format!("{u}/musica/"), "Enabled": true }],
        "LastFmKey": "k", "LastFmSecret": cifrado("s"), "LastFmSession": cifrado("x"), "LastFmUser": "nadie",
        "DiscordPresence": true, "RemoteEnabled": true, "RemotePort": puerto, "RemoteUser": "prueba", "RemotePassword": cifrado("clave"),
        "Normalization": "smart",
    });
    std::fs::write(dir.join("settings.json"), ajustes.to_string()).unwrap();
    // SAFETY: la prueba aún no ha creado hilos que miren el entorno
    unsafe { std::env::set_var("ECHOPLEX_DATA", &dir) };
    assert_eq!(datos_de_prueba(), dir);

    let falsa = tarjeta::Falsa::nueva(1.5);
    let avisos: Arc<Mutex<Vec<Aviso>>> = Arc::default();
    let sitios = red::Sites {
        drive: u.clone(),
        drive_download: u.clone(),
        onedrive_api: u.clone(),
        onedrive_token: u.clone(),
        deezer: format!("{u}/deezer"),
        itunes: format!("{u}/itunes"),
        lrclib: format!("{u}/lrclib"),
        lastfm: format!("{u}/lastfm/"),
        listenbrainz: format!("{u}/lb/"),
        releases: format!("{u}/releases"),
        assets: format!("{u}/assets"),
        discord_pipe: tuberia,
        ..Default::default()
    };
    let o = Opciones { sitios, sistema: Some(Arc::new(falsa.clone())), escucha: [127, 0, 0, 1].into(), ..Opciones::nuevas((9, 9, 9)) };
    let a = avisos.clone();
    let casa = Casa::abrir(o, move |x| a.lock().unwrap().push(x)).unwrap();
    esperar("las dos canciones con sus etiquetas", 15, || {
        let b = casa.biblioteca();
        b.len() == 2 && (0..2).all(|i| b.artista(i).starts_with("Grupo") && b.cancion(i).segundos().is_some())
    });

    let enviadas = |titulo: &str| {
        let v = web.vistas.lock().unwrap();
        v.iter().filter(|l| l.contains("/lastfm") && l.contains("track.scrobble") && l.contains(titulo)).count()
    };
    let en_discord = |titulo: &str| discord.lock().unwrap().iter().any(|v| v["args"]["activity"].to_string().contains(titulo));
    let movil = |que: &str| format!("/rest/{que}{}u=prueba&p=clave&v=1.16.1&c=probador&f=json", if que.contains('?') { "&" } else { "?" });
    let json_de = |que: &str| -> Value { serde_json::from_slice(&pedir(puerto, &movil(que)).1).unwrap() };
    for (titulo, enviado) in [("La del PC", "La%20del%20PC"), ("La de lejos", "La%20de%20lejos")] {
        let b = casa.biblioteca();
        let i = (0..2).find(|&i| b.titulo(i) == titulo).unwrap();
        let ruta = b.ruta(i);
        let contexto = format!("folder:{}", b.ruta_carpeta(b.cancion(i).carpeta));
        drop(b);
        assert!(casa.sonar(&contexto, Some(i)));
        esperar("suena", 10, || casa.reproductor().estado().sonando && casa.reproductor().posicion() > 0.5);
        esperar("Discord", 20, || en_discord(titulo));
        esperar("cuenta en los datos", 25, || casa.con_usuario(|u| u.escucha(&ruta).is_some_and(|e| e.veces == 1)));
        esperar("llega a Last.fm", 10, || enviadas(enviado) + enviadas(&enviado.replace("%20", "+")) == 1);
        let cola = json_de("getPlayQueue");
        assert!(cola.to_string().contains(titulo), "{cola}");
        println!("{titulo}: datos, Last.fm, Discord y móvil");
    }
    casa.reproductor().pausar();

    // el móvil: las dos canciones, tal cual y en MP3
    for (titulo, original) in [("La del PC", &local), ("La de lejos", &*lejos)] {
        let r = json_de(&format!("search3?query={}", titulo.replace(' ', "%20")));
        let c = &r["subsonic-response"]["searchResult3"]["song"][0];
        assert_eq!(c["title"], titulo, "{r}");
        assert_eq!(c["playCount"], 1, "{c}");
        let id = c["id"].as_str().unwrap();
        let (h, tal_cual) = pedir(puerto, &movil(&format!("stream?id={id}&format=raw")));
        assert!(h.starts_with("HTTP/1.1 200") && tal_cual == *original, "{h}");
        for (kbps, canales) in [(64, 1), (96, 2)] {
            let (h, en_mp3) = pedir(puerto, &movil(&format!("stream?id={id}&maxBitRate={kbps}")));
            assert!(h.starts_with("HTTP/1.1 200") && h.contains("audio/mpeg"), "{h}");
            let f = base.join("convertida.mp3");
            std::fs::write(&f, &en_mp3).unwrap();
            let mut l = audio::decodificar::abrir(&audio::origen::Origen::archivo(&f), &Default::default()).unwrap();
            let mut n = 0;
            loop {
                let k = l.rellenar().unwrap().len();
                if k == 0 {
                    break;
                }
                l.consumir(k);
                n += k;
            }
            assert_eq!(l.formato().canales, canales);
            let segundos = n as f64 / l.formato().bytes_por_segundo() as f64;
            assert!((31.9..33.0).contains(&segundos) && en_mp3.len() < original.len() * 9 / 10, "{segundos} {}", en_mp3.len());
            println!("{titulo}: tal cual {} bytes, en MP3 a {kbps} kbps {} bytes ({segundos:.2} s)", tal_cual.len(), en_mp3.len());
        }
    }
    let r = json_de("search3?query=PC");
    let id = r["subsonic-response"]["searchResult3"]["song"][0]["coverArt"].as_str().unwrap().to_owned();
    let (h, portada) = pedir(puerto, &movil(&format!("getCoverArt?id={id}&size=100")));
    assert!(portada.starts_with(&[0xFF, 0xD8]), "{h}");
    assert_eq!(union_echoplex::imagenes::Imagen::abrir(&portada, 0).unwrap().ancho, 100);
    // una favorita puesta desde el móvil
    let id = r["subsonic-response"]["searchResult3"]["song"][0]["id"].as_str().unwrap().to_owned();
    json_de(&format!("star?id={id}"));
    let b = casa.biblioteca();
    assert_eq!((0..2).filter(|&i| b.cancion(i).es(datos::cancion::marca::FAVORITA)).map(|i| b.titulo(i)).collect::<Vec<_>>(), ["La del PC"]);
    assert!(avisos.lock().unwrap().iter().any(|a| matches!(a, Aviso::Usuario)));
    drop(b);

    // la ventana tiene cogido el reproductor hasta el final: aun así se guarda lo que sonaba, y sin esperar
    let cogido = casa.reproductor();
    let empieza = std::time::Instant::now();
    casa.cerrar();
    println!("cerrar: {} ms", empieza.elapsed().as_millis());
    drop(cogido);
    let u: Value = serde_json::from_slice(&std::fs::read(dir.join("userdata.json")).unwrap()).unwrap();
    let t = u.to_string();
    assert!(!t.contains(r"\\\\?\\"), "las rutas se guardan como en C#: {t}");
    assert!(t.contains("01 local.mp3") && t.contains("lejos.mp3"), "{t}");
    let a: Value = serde_json::from_slice(&std::fs::read(dir.join("settings.json")).unwrap()).unwrap();
    assert!(a["LastSong"].as_str().unwrap().ends_with("lejos.mp3"), "{a}");
    assert!(std::net::TcpListener::bind(("127.0.0.1", puerto)).is_ok(), "el puerto queda libre");
}
