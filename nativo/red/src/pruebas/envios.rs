//! Letras, BPM, Last.fm y ListenBrainz cuando los servicios fallan.

use super::falso::{reply, serve};
use super::oro::song;
use super::{Dir, net, wait};
use crate::cancel::lock;
use crate::*;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SEC: Duration = Duration::from_secs(1);

fn json_reply(s: &mut std::net::TcpStream, req: &super::falso::Req, status: u16, v: Value) -> bool {
    reply(s, req, status, "Content-Type: application/json\r\n", v.to_string().as_bytes())
}

#[derive(Clone, Default)]
struct Notes(Arc<Mutex<Vec<String>>>);
impl ScrobblerEvents for Notes {
    fn auth_lost(&self, s: Service) {
        lock(&self.0).push(format!("{s:?}"));
    }
}

fn accounts() -> Accounts {
    Accounts { lastfm_key: "k".into(), lastfm_secret: "s".into(), lastfm_session: "x".into(), listenbrainz_token: String::new() }
}

#[test]
fn reintentos_de_lastfm() {
    let mode = Arc::new(AtomicU32::new(500));
    let m = mode.clone();
    let f = serve(move |req, s| match m.load(SeqCst) {
        1 => json_reply(s, req, 200, json!({ "error": 9 })),
        2 => json_reply(s, req, 400, json!({ "error": 6, "message": "faltan datos" })),
        c => json_reply(s, req, c as u16, json!({})),
    });
    let dir = Dir::new();
    let notes = Notes::default();
    let mut sc = Scrobbler::create(net(&dir, f.port), accounts(), Box::new(notes.clone()));
    sc.retry = Duration::from_millis(100);
    let sc = Arc::new(sc);
    let listen = |t| Listen::of(&song(), t).unwrap();
    sc.scrobble(listen(1));
    sc.scrobble(listen(1)); // repetida: no cuenta
    wait("tres intentos", SEC * 3, || lock(&f.log).len() >= 3);
    assert_eq!((sc.pending_count(), sc.last_error().as_deref()), (1, Some("Last.fm: error 500")));
    // otro Echoplex que se abra ahora la encuentra en el disco
    assert_eq!(Scrobbler::create(net(&dir, f.port), accounts(), Box::new(Quiet)).pending_count(), 1);
    mode.store(200, SeqCst);
    wait("enviado", SEC * 4, || sc.pending_count() == 0 && sc.last_error().is_none());
    // muchas: en tandas de 50
    let before = lock(&f.log).len();
    mode.store(500, SeqCst);
    for t in 0..120 {
        sc.scrobble(listen(t));
    }
    mode.store(200, SeqCst);
    sc.flush();
    wait("tandas", SEC * 10, || sc.pending_count() == 0);
    let last = lock(&f.log).last().unwrap().matches("timestamp").count();
    assert_eq!(last, 20);
    assert!(lock(&f.log).len() - before >= 3);
    // datos que no quiere: fuera
    mode.store(2, SeqCst);
    sc.scrobble(listen(500));
    wait("rechazada", SEC * 3, || sc.pending_count() == 0);
    // permiso revocado: se avisa, no se insiste y no se pierde
    mode.store(1, SeqCst);
    sc.scrobble(listen(501));
    wait("aviso", SEC * 3, || !lock(&notes.0).is_empty());
    std::thread::sleep(Duration::from_millis(300));
    let n = lock(&f.log).len();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!((lock(&f.log).len() - n, sc.pending_count()), (0, 1));
    assert_eq!(sc.last_error().as_deref(), Some("Last.fm ya no acepta la conexión: vuelve a conectar."));
    sc.forget(Service::LastFm);
    assert_eq!(sc.pending_count(), 0);
    sc.stop();
}

#[test]
fn conectar_cuentas() {
    let f = serve(|req, s| {
        let t = &req.target;
        let ok = req.header("Authorization") == Some("Token bueno");
        match () {
            _ if t.contains("getToken") => json_reply(s, req, 200, json!({ "token": "abc" })),
            _ if t.contains("getSession") && t.contains("token=abc") => json_reply(s, req, 200, json!({ "session": { "key": "ses", "name": "falso" } })),
            _ if t.contains("getSession") && t.contains("token=nada") => json_reply(s, req, 403, json!({ "error": 14 })),
            _ if t.contains("getSession") => json_reply(s, req, 403, json!({ "error": 15 })),
            _ => json_reply(s, req, 200, json!({ "valid": ok, "user_name": "falso" })),
        }
    });
    let dir = Dir::new();
    let (n, ct) = (net(&dir, f.port), Cancel::new());
    assert_eq!(Scrobbler::lastfm_token(&n, "k", "s", &ct).unwrap(), "abc");
    assert_eq!(Scrobbler::lastfm_auth_url("k&", "abc"), "https://www.last.fm/api/auth/?api_key=k%26&token=abc");
    let session = |t| Scrobbler::lastfm_session(&n, "k", "s", t, &ct);
    assert_eq!(session("abc"), LastFmSession::Connected { session: "ses".into(), user: "falso".into() });
    assert_eq!(session("nada"), LastFmSession::Pending);
    assert_eq!(session("viejo"), LastFmSession::Failed("El permiso caducó: vuelve a pulsar Conectar.".into()));
    assert_eq!(Scrobbler::listenbrainz_validate(&n, "bueno", &ct).unwrap(), "falso");
    assert_eq!(Scrobbler::listenbrainz_validate(&n, "malo", &ct).unwrap_err(), "ListenBrainz no reconoce ese token.");
}

/// Una letra con los tiempos mal, subida en muchos discos, pierde contra las que ha hecho gente distinta y van a la vez.
#[test]
fn letra_a_destiempo() {
    let lrc = |f: &dyn Fn(usize) -> f64| (0..20).map(|i| (f(i), i)).map(|(t, i)| format!("[{:02}:{:05.2}] frase inventada {i}", (t / 60.0) as u32, t % 60.0)).collect::<Vec<_>>().join("\n");
    let hand = |i: usize, k: usize| 10.0 + i as f64 * 7.0 + ((i * k) % 9) as f64 * 0.12;
    let (one, two) = (lrc(&|i| hand(i, 5)), lrc(&|i| hand(i, 7)));
    let wrong = |d: f64| lrc(&|i| d + if i < 3 { 10.0 + i as f64 * 7.0 } else { 40.0 + i as f64 * 7.0 });
    let rec = |id: u32, album: &str, duration: f64, text: &str| json!({ "id": id, "trackName": "Tema Falso", "albumName": album, "duration": duration, "syncedLyrics": text });
    let bad = |id: u32| rec(id, "Disco Uno", 180.0, &wrong(id as f64 / 100.0));
    let choose = |pool: Vec<Value>| crate::lyrics::best(&pool, "Tema Falso", "Disco Uno", Some(180.0)).unwrap().text.unwrap().to_string();
    // la que confirma puede durar un poco más: basta con que lo haga como la elegida
    assert_eq!(choose(vec![bad(1), bad(2), bad(3), rec(4, "Otro", 181.5, &one), rec(5, "Otro más", 183.0, &two)]), one);
    // una sola contra ella no demuestra nada, y sus copias tampoco
    assert_eq!(choose(vec![bad(1), rec(4, "Otro", 181.5, &one), rec(5, "Otro más", 181.5, &one)]), wrong(0.01));
    // sin nada con qué comparar, como siempre
    assert_eq!(choose(vec![rec(4, "Otro", 180.0, &one), rec(5, "Disco Uno", 180.0, &two)]), two);
}

#[test]
fn letras_con_lrclib_saturado() {
    let turn = Arc::new(AtomicUsize::new(0));
    let (t2, peak, now) = (turn.clone(), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let p2 = peak.clone();
    let lrc = "[00:10.00] una\n[00:20.00] dos";
    let f = serve(move |req, s| {
        let at = now.fetch_add(1, SeqCst) + 1;
        p2.fetch_max(at, SeqCst);
        std::thread::sleep(Duration::from_millis(120));
        now.fetch_sub(1, SeqCst);
        let rec = json!({ "id": 1, "trackName": "Tema Falso", "albumName": "Disco Uno", "duration": 180, "syncedLyrics": lrc });
        match t2.load(SeqCst) {
            // la exacta, saturada del todo; las demás responden
            0 if req.target.contains("/get?") => reply(s, req, 503, "Retry-After: 60\r\n", b""),
            0 => json_reply(s, req, 200, json!([rec])),
            // caído
            1 => reply(s, req, 500, "", b""),
            _ if req.target.contains("/get?") => json_reply(s, req, 404, json!({})),
            _ => json_reply(s, req, 200, json!([])),
        }
    });
    let dir = Dir::new();
    let service = OnlineLyricsService::new(net(&dir, f.port));
    let ct = Cancel::new();
    // quien se cansa deja de esperar, pero la búsqueda sigue y sirve para el siguiente, sin repetirla
    let tired = Cancel::new();
    let (c2, clock) = (tired.clone(), Instant::now());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        c2.cancel();
    });
    assert!(matches!(service.find(&song(), &tired), Err(NetError::Cancelled)));
    assert!(clock.elapsed() < Duration::from_millis(110));
    let r = service.find(&song(), &ct).unwrap();
    assert_eq!((r.text.as_deref(), r.partial), (Some(lrc), true));
    assert_eq!((lock(&f.log).len(), peak.load(SeqCst)), (6, 3)); // de tres en tres como mucho
    // no era definitiva: se vuelve a buscar, y si todo falla vale la que había
    turn.store(1, SeqCst);
    assert_eq!(service.find(&song(), &ct).unwrap().text.as_deref(), Some(lrc));
    // sin nada guardado, se dice que no se pudo
    service.forget(&song());
    assert_eq!(service.find(&song(), &ct).unwrap().error, Some("No se pudo conectar con LRCLIB"));
    assert_eq!(service.next_lookup(&song()), None);
    // no la tiene: se apunta para una semana
    turn.store(2, SeqCst);
    assert_eq!(service.find(&song(), &ct).unwrap(), OnlineLyrics::default());
    let days = (service.next_lookup(&song()).unwrap() - time::unix_seconds(time::now())) as f64 / 86_400.0;
    assert!((6.9..7.1).contains(&days));
    let n = lock(&f.log).len();
    service.find(&song(), &ct).unwrap();
    assert_eq!(lock(&f.log).len(), n);
}

#[test]
fn de_que_cancion_es_la_letra() {
    let lrc = "[00:10.00] una\n[00:20.00] dos";
    let f = serve(move |req, s| {
        let rec = json!({ "id": 7, "trackName": "Tema Falso", "artistName": "Grupo", "albumName": "Disco Uno", "duration": 180, "syncedLyrics": lrc });
        if req.target.contains("/get?") { json_reply(s, req, 404, json!({})) } else { json_reply(s, req, 200, json!([rec])) }
    });
    let dir = Dir::new();
    let service = OnlineLyricsService::new(net(&dir, f.port));
    let ct = Cancel::new();
    let want = Some(crate::Entry { id: 7, title: "Tema Falso".into(), artist: "Grupo".into(), album: "Disco Uno".into(), duration: Some(180.0) });
    assert_eq!(service.find(&song(), &ct).unwrap().entry, want);
    // lo dice también la guardada, sin volver a preguntar
    let n = lock(&f.log).len();
    assert_eq!(service.find(&song(), &ct).unwrap().entry, want);
    assert_eq!(lock(&f.log).len(), n);
    // una guardada por una versión anterior no lo dice: se busca cuál es, y queda apuntado
    for x in std::fs::read_dir(service.cache_dir()).unwrap().flatten().filter(|x| x.path().extension().is_some_and(|e| e == "json")) {
        std::fs::remove_file(x.path()).unwrap();
    }
    assert_eq!(service.find(&song(), &ct).unwrap().entry, None);
    assert_eq!(service.identify(&song(), "[00:01.00] otra"), None);
    assert_eq!(service.identify(&song(), lrc), want);
    assert_eq!(service.find(&song(), &ct).unwrap().entry, want);
    service.forget(&song());
    assert_eq!(std::fs::read_dir(service.cache_dir()).unwrap().count(), 0);
}

#[test]
fn letra_de_una_direccion() {
    let down = Arc::new(AtomicU32::new(0));
    let d = down.clone();
    let f = serve(move |req, s| match req.target.as_str() {
        _ if d.load(SeqCst) == 1 => reply(s, req, 500, "", b""),
        t if t.ends_with("/a.lrc") => reply(s, req, 200, "Content-Type: text/plain\r\n", b"[00:01.00] hola"),
        t if t.ends_with("/api/get/12") => json_reply(s, req, 200, json!({ "id": 12, "syncedLyrics": "[00:02.00] dos", "plainLyrics": "dos" })),
        t if t.ends_with("/lista.json") => json_reply(s, req, 200, json!([{ "id": 1, "syncedLyrics": null, "plainLyrics": null }, { "id": 2, "plainLyrics": "sola" }])),
        t if t.ends_with("/web") => reply(s, req, 200, "Content-Type: text/html; charset=utf-8\r\n", b"<p>letra</p>"),
        t if t.ends_with("/foto") => reply(s, req, 200, "", b"\x89PNG\0\0"),
        t if t.ends_with("/vacia") => reply(s, req, 200, "", b"\r\n "),
        t if t.ends_with("/enorme") => reply(s, req, 200, "", &vec![b'a'; 300 << 10]),
        _ => reply(s, req, 404, "", b""),
    });
    let dir = Dir::new();
    let service = OnlineLyricsService::new(net(&dir, f.port));
    let at = |p: &str| format!("http://127.0.0.1:{}/{p}", f.port);
    let get = |u: &str, again: bool| service.from_url(u, again, &Cancel::new()).map(|b| String::from_utf8(b).unwrap());
    assert_eq!(get(&at("a.lrc"), false).unwrap(), "[00:01.00] hola");
    // la página de una canción en LRCLIB, con o sin https://
    for u in ["https://lrclib.net/tracks/12", " lrclib.net/tracks/12/ ", "https://www.lrclib.net/api/get/12?x=1"] {
        assert_eq!(get(u, true).unwrap(), "[00:02.00] dos", "{u}");
    }
    assert_eq!(get(&at("lista.json"), false).unwrap(), "sola");
    for (p, why) in [("web", "página web"), ("foto", "archivo de texto"), ("vacia", "ninguna letra"), ("nada", "error 404"), ("enorme", "demasiado grande")] {
        assert!(get(&at(p), false).unwrap_err().contains(why), "{p}");
        // lo que acaba de fallar no se vuelve a pedir solo
        let n = lock(&f.log).len();
        assert!(get(&at(p), false).unwrap_err().contains(why), "{p}");
        assert_eq!(lock(&f.log).len(), n, "{p}");
        assert!(get(&at(p), true).is_err() && lock(&f.log).len() > n, "{p}");
    }
    for u in ["", "hola", "ftp://x.test/a.lrc", "C:\\letras\\a.lrc"] {
        assert_eq!(get(u, false).unwrap_err(), "Eso no es una dirección web.", "{u}");
    }
    // guardada, no se vuelve a bajar; pidiéndolo sí, y si está caído lo dice
    down.store(1, SeqCst);
    let n = lock(&f.log).len();
    assert_eq!(get(&at("a.lrc"), false).unwrap(), "[00:01.00] hola");
    assert_eq!(lock(&f.log).len(), n);
    assert!(get(&at("a.lrc"), true).unwrap_err().contains("error 500"));
}

struct Library {
    songs: Vec<Song>,
    found: Mutex<Vec<(String, u32)>>,
}
impl BpmLibrary for Library {
    fn len(&self) -> usize {
        self.songs.len()
    }
    fn song(&self, i: usize) -> Option<Song> {
        self.songs.get(i).cloned()
    }
    fn found(&self, path: &str, bpm: u32) {
        lock(&self.found).push((path.into(), bpm));
    }
}

#[test]
fn bpm_en_segundo_plano() {
    let down = Arc::new(AtomicU32::new(1));
    let d = down.clone();
    let f = serve(move |req, s| {
        if d.load(SeqCst) == 1 {
            return json_reply(s, req, 200, json!({ "error": { "code": 4 } }));
        }
        match req.target.rsplit(['/', '=']).next().unwrap() {
            n if req.target.contains("/track/") => json_reply(s, req, 200, json!({ "bpm": 100 + n.parse::<u32>().unwrap() })),
            q => {
                let n: u32 = q.rsplit("%20").next().unwrap().parse().unwrap();
                json_reply(s, req, 200, json!({ "data": [{ "id": n, "title": format!("Tema {n}"), "artist": { "name": "Grupo" } }] }))
            }
        }
    });
    let dir = Dir::new();
    let song = |n: u32| Song { path: format!(r"X:\Ñ\{n}.MP3"), title: format!("Tema {n}"), artist: "Grupo".into(), metadata_loaded: n != 5, tag_bpm: u32::from(n == 6), ..Default::default() };
    let library = Arc::new(Library { songs: (1..=6).map(song).collect(), found: Mutex::default() });
    let mut b = OnlineBpmService::create(net(&dir, f.port));
    (b.pace, b.retry) = (Duration::from_millis(5), Duration::from_millis(100));
    let b = Arc::new(b);
    b.start(library.clone(), true);
    b.prioritize(vec![3]);
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(b.cached(r"x:\ñ\1.mp3"), 0);
    down.store(0, SeqCst); // vuelve
    wait("los cuatro", SEC * 5, || lock(&library.found).len() == 4);
    b.stop();
    wait("guardado", SEC * 2, || dir.0.join("bpm-online.json").exists());
    let saved: Value = serde_json::from_slice(&std::fs::read(dir.0.join("bpm-online.json")).unwrap()).unwrap();
    assert_eq!(saved.as_object().unwrap().len(), 4); // ni la que aún no tiene etiquetas ni la que ya trae el suyo
    assert_eq!(saved[r"x:\ñ\2.mp3"]["B"], 102);
    // al volver a abrir no se pregunta otra vez
    let n = lock(&f.log).len();
    let b = OnlineBpmService::new(net(&dir, f.port));
    b.start(library, true);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!((b.cached(r"X:\Ñ\3.mp3"), lock(&f.log).len()), (103, n));
    b.set_enabled(false);
    assert_eq!(b.cached(r"X:\Ñ\3.mp3"), 0);
}
