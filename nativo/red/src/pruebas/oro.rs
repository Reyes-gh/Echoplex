//! Lo mismo que hace el C#, con las mismas entradas.

use super::{Dir, falso, net};
use crate::cancel::lock;
use crate::scrobbler::{lastfm_query, now_playing_params, scrobble_params};
use crate::text::{self, escape, html_decode, letters, lower, normalize, unescape};
use crate::*;
use crate::{bpm, covers, discord as dc, http, httplite, library, lyrics, onedrive, tailscale, url::Url};
use serde_json::{Value, json};
use std::sync::{Arc, LazyLock};

pub static ALL: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("oro.json")).unwrap());

fn golden(name: &str) -> &'static Value {
    let v = &ALL["oro"][name];
    assert!(!v.is_null(), "falta {name}");
    v
}

fn compare(name: &str, cases: &str, f: impl Fn(&Value) -> Value) {
    let (inputs, want) = (ALL["casos"][cases].as_array().unwrap(), golden(name).as_array().unwrap());
    assert_eq!(inputs.len(), want.len());
    let bad: Vec<String> =
        inputs.iter().zip(want).filter_map(|(i, w)| Some(f(i)).filter(|g| g != w).map(|g| format!("{name}({i}):\n   C# {w}\n rust {g}"))).collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

#[test]
fn textos() {
    let w = |name: &str, f: &dyn Fn(&str) -> String| compare(name, "palabras", |v| f(s(v)).into());
    w("escape", &escape);
    w("unescape", &unescape);
    w("html", &html_decode);
    w("lower", &lower);
    w("extension", &|x| text::extension(x).into());
    w("stem", &|x| text::file_stem(x).into());
    w("clean", &library::clean);
    w("hash", &|x| library::cover_name("", x));
    w("share", &onedrive::share_id);
    w("cachekey", &|x| lyrics::cache_key(&format!(r"X:\Música\{x}")));
    w("normalize", &normalize);
    w("basetitle", &covers::base_title);
    w("lsimplify", &lyrics::simplify);
    w("lnorm", &letters);
    w("bsimplify", &bpm::simplify);
    compare("dclean", "palabras", |v| json!(dc::clean(s(v))));
    w("fit", &dc::fit);
    assert_eq!(dc::fit(&"ñ🎵 ab ".repeat(30)), s(golden("fitlargo")));
}

#[test]
fn direcciones_ordenes_y_formularios() {
    compare("uris", "uris", |p| json!(Url::parse(s(&p[0])).unwrap().join(s(&p[1])).map(|u| u.to_string())));
    compare("principal", "artistas", |v| primary_artist(s(v)).into());
    compare("ordenes", "ordenes", |v| {
        let (exe, args) = dc::split_command(s(v));
        json!([exe, args, dc::absolute_paths(s(v))])
    });
    compare("extractos", "extractos", |v| dc::excerpt(s(v)).into());
    compare("urls", "urls", |v| json!([dc::is_image_url(s(v)), dc::discord_shows(s(v))]));
    compare("tailscale", "tailscale", |v| match tailscale::parse(s(v)) {
        Some(i) => json!([i.name, i.ip.map(|i| i.to_string()), i.running]),
        None => Value::Null,
    });
    compare("formularios", "formularios", |v| {
        let mut form = Vec::new();
        httplite::parse_form(s(v), &mut form);
        let mut all = json!({});
        for (k, v) in form {
            match all.get_mut(&k).and_then(Value::as_array_mut) {
                Some(l) => l.push(v.into()),
                None => all[k] = json!([v]),
            }
        }
        all
    });
}

#[test]
fn elegir_letra() {
    let want = golden("letras").as_array().unwrap();
    for (i, w) in want.iter().enumerate() {
        let pool = ALL["casos"]["pools"][i / 2].as_array().unwrap();
        let duration = (i % 2 == 0).then_some(180.0);
        let best = lyrics::best(pool, "Tema Falso", "Disco Uno", duration);
        let bad: Vec<usize> = pool.iter().filter_map(|r| r["syncedLyrics"].as_str()).map(|t| lyrics::impossible(&lyrics::events(t), duration)).collect();
        let got = json!([best.as_ref().and_then(|b| b.text.as_deref()), best.as_ref().map(|b| b.instrumental), bad]);
        assert_eq!(&got, w, "caso {i}");
    }
}

// ---------- con el servidor falso ----------

struct World {
    server: falso::Falso,
    net: Arc<Net>,
    dir: Dir,
    hosts: Vec<String>,
}

impl World {
    /// Las mismas páginas que vio el C#.
    fn new() -> World {
        let pages = ALL["casos"]["paginas"].as_object().unwrap();
        let mut hosts: Vec<String> = pages.keys().filter_map(|k| Some(k.strip_prefix("https://")?.split('/').next()?.to_owned())).collect();
        hosts.sort();
        hosts.dedup();
        let h2 = hosts.clone();
        let server = falso::serve(move |req, s| {
            let host = req.target[1..].split('/').next().unwrap_or("");
            let key = if h2.iter().any(|h| h == host) { format!("https:/{}", req.target) } else { format!("http://musica.test{}", req.target) };
            let Some(p) = pages.get(&key) else { return falso::reply(s, req, 404, "", b"") };
            let port = s.local_addr().unwrap().port();
            let body = p["body"].as_str().unwrap().replace("https://my.microsoft", &format!("http://127.0.0.2:{port}/my.microsoft"));
            let mut head = format!("Content-Type: {}\r\n", p["type"].as_str().unwrap());
            for (k, v) in p["headers"].as_object().unwrap() {
                head += &format!("{k}: {}\r\n", v.as_str().unwrap());
            }
            falso::reply(s, req, p["status"].as_u64().unwrap() as u16, &head, body.as_bytes())
        });
        let dir = Dir::new();
        World { net: net(&dir, server.port), server, dir, hosts }
    }

    /// Las direcciones del servidor falso, como las de verdad.
    fn real(&self, text: &str) -> String {
        let mut t = text.to_owned();
        for ip in ["127.0.0.1", "127.0.0.2"] {
            for h in &self.hosts {
                t = t.replace(&format!("http://{ip}:{}/{h}", self.server.port), &format!("https://{h}"));
            }
            t = t.replace(&format!("http://{ip}:{}/", self.server.port), "http://musica.test/");
        }
        t
    }

    fn real_value(&self, v: &Value) -> Value {
        serde_json::from_str(&self.real(&v.to_string())).unwrap()
    }

    /// Lo pedido desde la última vez.
    fn requests(&self, sort: bool) -> Vec<String> {
        let mut all: Vec<String> = lock(&self.server.log)
            .drain(..)
            .map(|l| {
                let (method, rest) = l.split_once(" /").unwrap();
                let known = self.hosts.iter().any(|h| rest.starts_with(&format!("{h}/")));
                format!("{method} {}{rest}", if known { "https://" } else { "http://musica.test/" })
            })
            .collect();
        if sort {
            all.sort();
        }
        all
    }
}

/// Las mismas peticiones; el JSON del cuerpo, por su contenido (el C# escribe «ñ» como «\u00F1»).
fn same_requests(got: &[String], want: &Value, what: &str) {
    let split = |r: &str| match r.split_once("\n\n") {
        Some((h, b)) => (h.to_owned(), serde_json::from_str(b).unwrap_or_else(|_| b.into())),
        None => (r.to_owned(), Value::Null),
    };
    let got: Vec<(String, Value)> = got.iter().map(|r| split(r)).collect();
    let want: Vec<(String, Value)> = want.as_array().unwrap().iter().map(|r| split(s(r))).collect();
    assert_eq!(got, want, "{what}");
}

#[test]
fn carpetas() {
    let w = World::new();
    let lib = OnlineLibrary::new(w.net.clone());
    let ct = Cancel::new();
    for case in golden("listados").as_array().unwrap() {
        let url = s(&case[0]);
        let ours = url.replace("http://musica.test", &format!("http://127.0.0.1:{}", w.server.port));
        let got = match lib.list(&ours, &|_, _| {}, &ct) {
            Ok(ix) => {
                let files: Vec<_> = ix.files.iter().map(|f| json!([f.path, f.url, f.web])).collect();
                let v = w.real_value(&json!({ "files": files, "folders": ix.folders, "delta": ix.delta }));
                if ix.delta.is_some() {
                    let src = OnlineSource { id: "prueba".into(), name: "Prueba".into(), url: ours, enabled: true };
                    lib.load(vec![src.clone()]);
                    assert!(lib.set_index(&src, ix));
                    let saved: Value = serde_json::from_slice(&std::fs::read(w.dir.0.join("online/prueba.json")).unwrap()).unwrap();
                    let (mut saved, mut want) = (w.real_value(&saved), golden("indice").clone());
                    saved["Updated"].take();
                    want["Updated"].take();
                    assert_eq!(saved, want);
                }
                v
            }
            Err(NetError::Message(m, _)) => m.into(),
            Err(_) => "ERROR".into(),
        };
        assert_eq!(got, case[1], "{url}");
        // OneDrive se lee con varias peticiones a la vez: el orden no cuenta
        let sort = url.contains("1drv.ms");
        let mut want = case[2].clone();
        if sort {
            want.as_array_mut().unwrap().sort_by(|a, b| s(a).cmp(s(b)));
        }
        same_requests(&w.requests(sort), &want, url);
    }
    let state: Value = serde_json::from_slice(&std::fs::read(w.dir.0.join("online/onedrive.json")).unwrap()).unwrap();
    assert_eq!(&state, golden("onedrive"));
}

#[test]
fn caratulas() {
    let w = World::new();
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let l = log.clone();
    let c = OnlineCovers::new(w.net.clone(), Box::new(move |t| lock(&l).push(t.to_owned())));
    for case in golden("caratulas").as_array().unwrap() {
        let found = c.find(s(&case[0]), s(&case[1]), s(&case[2]), &Cancel::new()).unwrap();
        assert_eq!(json!(found), case[3], "{case}");
        same_requests(&w.requests(false), &case[4], s(&case[1]));
    }
    assert_eq!(json!(*lock(&log)), *golden("caratulas_log"));
    let mut saved: Value = serde_json::from_slice(&std::fs::read(w.dir.0.join("discord-covers-online.json")).unwrap()).unwrap();
    let mut want = golden("caratulas_archivo").clone();
    for v in [&mut saved, &mut want] {
        for e in v.as_object_mut().unwrap().values_mut() {
            assert!(time::from_iso(s(&e["checked"])).is_some());
            e["checked"].take();
        }
    }
    assert_eq!(saved, want);
}

pub fn song() -> Song {
    Song {
        path: r"X:\Música\Grupo Falso\tema.mp3".into(),
        title: "Tema Falso".into(),
        artist: "Grupo Falso feat. Nadie".into(),
        album: "Disco Uno".into(),
        album_artist: "Varios Falsos".into(),
        duration: Some(180.0),
        track_number: 3,
        metadata_loaded: true,
        ..Default::default()
    }
}

#[test]
fn letras() {
    let w = World::new();
    let service = OnlineLyricsService::new(w.net.clone());
    let want = golden("letra");
    let got = service.find(&song(), &Cancel::new()).unwrap();
    assert_eq!(json!([got.text.as_deref(), got.instrumental, got.error, got.partial]), json!([want[0], want[1], want[2], want[3]]));
    same_requests(&w.requests(true), &want[4], "letras");
    let files: Vec<Value> = std::fs::read_dir(service.cache_dir())
        .unwrap()
        .flatten()
        // de qué entrada sale: la de C# no lo guardaba
        .filter(|e| e.path().extension().is_none_or(|x| x != "json"))
        .map(|e| json!([e.file_name().to_str(), std::fs::read_to_string(e.path()).unwrap()]))
        .collect();
    assert_eq!(json!(files), want[5]);
    // la segunda vez sale de la caché
    assert_eq!(service.find(&song(), &Cancel::new()).unwrap(), got);
    assert!(w.requests(false).is_empty());
    service.forget(&song());
    assert_eq!(std::fs::read_dir(service.cache_dir()).unwrap().count(), 0);
}

#[test]
fn bpm_de_deezer() {
    let w = World::new();
    let service = OnlineBpmService::create(w.net.clone());
    for case in golden("bpm").as_array().unwrap() {
        let got = service.lookup(s(&case[0]), "Grupo Falso", Some(180.0));
        assert_eq!(json!(got.ok()), case[1], "{case}");
        same_requests(&w.requests(false), &case[2], s(&case[0]));
    }
}

fn accounts() -> Accounts {
    Accounts { lastfm_key: "clave".into(), lastfm_secret: "secreto".into(), lastfm_session: "sesion".into(), listenbrainz_token: "ficha".into() }
}

fn listens() -> Vec<Listen> {
    let other = Song { title: "Ñ & Ü + ~*'()!".into(), artist: "Otro".into(), duration: Some(0.5), ..Default::default() };
    vec![Listen::of(&song(), 1_700_000_000).unwrap(), Listen::of(&other, 1_700_000_300).unwrap()]
}

#[test]
fn lastfm_y_listenbrainz() {
    let l = listens();
    assert_eq!(serde_json::to_value(&l).unwrap(), *golden("escuchas"));
    let p = [("b", "ñ"), ("a", "1"), ("format", "json"), ("B", "2"), ("track[10]", "x"), ("track[1]", "y")];
    assert_eq!(lastfm_sign(p, "secreto"), s(golden("firma")));

    // el C# ordena los parámetros según la cultura del PC al enviarlos (no al firmarlos): se comparan sin orden
    let sorted = |r: &str| {
        let (h, b) = r.split_once("\n\n").unwrap();
        let mut b: Vec<String> = b.split('&').map(str::to_owned).collect();
        b.sort();
        (h.to_owned(), b)
    };
    let w = World::new();
    std::fs::write(w.dir.0.join("scrobbles.json"), json!({ "LastFm": l, "ListenBrainz": l, "Futuro": 7 }).to_string()).unwrap();
    let sc = Scrobbler::new(w.net.clone(), accounts(), Box::new(Quiet));
    super::wait("envíos", std::time::Duration::from_secs(5), || sc.pending_count() == 0);
    let (got, want) = (w.requests(false), golden("envios"));
    assert_eq!(sorted(&got[0]), sorted(s(&want[0])));
    same_requests(&got[1..], &json!([want[1]]), "ListenBrainz");
    // lo que no conoce se conserva
    super::wait("guardado", std::time::Duration::from_secs(5), || {
        let left: Option<Value> = std::fs::read(w.dir.0.join("scrobbles.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
        left == Some(json!({ "LastFm": [], "ListenBrainz": [], "Futuro": 7 }))
    });
    sc.now_playing(&l[0]);
    super::wait("ahora", std::time::Duration::from_secs(5), || lock(&w.server.log).len() == 2);
    let (got, want) = (w.requests(true), golden("ahora"));
    same_requests(&got[..1], &json!([want[0]]), "ahora en ListenBrainz");
    assert_eq!(sorted(&got[1]), sorted(s(&want[1])));
    // las consultas sin cuerpo llevan lo mismo en la dirección
    let q = lastfm_query(scrobble_params(&accounts(), &l), "secreto", false);
    assert!(q.contains("&track[1]=%C3%91%20%26") && q.ends_with("&format=json"));
    assert_eq!(now_playing_params(&accounts(), &l[1]).len(), 5);

    for r in golden("resultados").as_array().unwrap() {
        let v = serde_json::from_str(s(&r[1])).unwrap_or_default();
        assert_eq!(scrobbler::lastfm_result(r[0].as_u64().unwrap() as u16, &v).name(), s(&r[2]), "{r}");
    }
}

#[test]
fn version_en_http() {
    assert_eq!(http::decode(vec![0xEF, 0xBB, 0xBF, b'a']), "a");
}
