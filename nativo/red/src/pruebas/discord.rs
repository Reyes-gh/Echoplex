//! Discord, con una tubería falsa de otro nombre (la de verdad no se toca nunca).

use super::falso::{Falso, reply, serve};
use super::oro::{ALL, song};
use super::{Dir, sites, wait};

use crate::discord::{CoverBytes, NowPlaying, Show, Tuning, web_image_extension};
use crate::text::wide;
use crate::*;
use serde_json::{Value, json};
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::FromRawHandle;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE};
use windows::core::PCWSTR;

const MS: Duration = Duration::from_millis(1);

type Frames = Arc<Mutex<Vec<(u32, Value, Instant)>>>;

struct Pipe {
    prefix: String,
    frames: Frames,
}

/// `answer`: qué contesta a cada mensaje (un 2 cierra la conexión).
fn pipe(answer: impl Fn(u32, &Value) -> Vec<(u32, Value)> + Send + 'static) -> Pipe {
    static N: AtomicU32 = AtomicU32::new(0);
    let prefix = format!("echoplex-prueba-{}-{}-", std::process::id(), N.fetch_add(1, SeqCst));
    let frames: Frames = Arc::default();
    let (name, f) = (wide(&format!(r"\\.\pipe\{prefix}3")), frames.clone());
    let create = move || unsafe {
        let h = CreateNamedPipeW(PCWSTR(name.as_ptr()), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_TYPE_BYTE, 1, 65536, 65536, 0, None);
        assert!(!h.is_invalid());
        h.0 as usize
    };
    let mut h = create();
    std::thread::spawn(move || {
        loop {
            let _ = unsafe { ConnectNamedPipe(HANDLE(h as _), None) };
            let mut file = unsafe { File::from_raw_handle(h as _) };
            let mut head = [0; 8];
            'connection: while file.read_exact(&mut head).is_ok() {
                let word = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap());
                let mut body = vec![0; word(4) as usize];
                file.read_exact(&mut body).unwrap();
                let body: Value = serde_json::from_slice(&body).unwrap();
                f.lock().unwrap().push((word(0), body.clone(), Instant::now()));
                for (op, v) in answer(word(0), &body) {
                    let v = v.to_string();
                    // partido en dos, como puede llegar
                    let _ = file.write_all(&[&op.to_le_bytes()[..], &(v.len() as u32).to_le_bytes(), &v.as_bytes()[..3]].concat());
                    let _ = file.flush();
                    let _ = file.write_all(&v.as_bytes()[3..]);
                    if op == 2 {
                        break 'connection;
                    }
                }
            }
            f.lock().unwrap().push((99, Value::Null, Instant::now())); // se cerró
            drop(file);
            h = create();
        }
    });
    Pipe { prefix, frames }
}

fn ready(op: u32, _: &Value) -> Vec<(u32, Value)> {
    if op == 0 { vec![(1, json!({ "cmd": "DISPATCH", "evt": "READY", "data": { "user": { "username": "falso", "global_name": "Fulano" } } }))] } else { vec![] }
}

impl Pipe {
    fn count(&self, op: u32) -> usize {
        self.frames.lock().unwrap().iter().filter(|f| f.0 == op).count()
    }
    fn states(&self) -> Vec<Value> {
        self.frames.lock().unwrap().iter().filter(|f| f.0 == 1).map(|f| f.1.clone()).collect()
    }
    fn wait_states(&self, n: usize) -> Value {
        wait(&format!("{n} estados"), Duration::from_secs(8), || self.count(1) >= n);
        self.states()[n - 1]["args"].get("activity").cloned().unwrap_or_default()
    }
}

/// Internet para Discord: los iconos y Deezer.
fn web(icons: bool) -> Falso {
    serve(move |req, s| {
        if req.target.contains("Assets") {
            return reply(s, req, if icons { 200 } else { 404 }, "", b"");
        }
        let found = json!({ "data": [{ "title": "Disco Uno", "artist": { "name": "Grupo Falso" }, "cover_big": "https://img.test/bien.jpg" }] });
        let v = if req.target.contains("Disco%20Uno") { found } else { json!({ "data": [], "results": [] }) };
        reply(s, req, 200, "Content-Type: application/json\r\n", v.to_string().as_bytes())
    })
}

fn tuning(dir: &Dir) -> Tuning {
    Tuning { image_ok: Some(Box::new(|_| true)), app_data: dir.0.join("AppData"), retry_delay: 200 * MS, ..Default::default() }
}

fn presence(dir: &Dir, web: &Falso, pipe: &Pipe, covers: CoverBytes, tuning: Tuning) -> DiscordPresence {
    let net = Net::new(Config { sites: Sites { discord_pipe: pipe.prefix.clone(), ..sites(web.port) }, ..Config::new(&dir.0, (2, 0, 5)) });
    DiscordPresence::with(net, covers, Box::new(|_| {}), tuning).unwrap()
}

fn no_covers() -> CoverBytes {
    Arc::new(|_| None)
}

fn playing(song: &Arc<Song>, title: &str, position: f64) -> NowPlaying {
    NowPlaying { song: song.clone(), title: title.into(), artist: song.artist.clone(), album: song.album.clone(), playing: true, position, duration: song.duration.unwrap_or(0.0) }
}

/// Lo recibido, como lo habría mandado el C#: solo cambian la hora, el proceso y el «nonce».
fn same_activity(got: &Value, web: &Falso, case: usize) {
    let want = &ALL["oro"]["discord"][case]["args"]["activity"];
    let text = got.to_string().replace(&format!("http://127.0.0.1:{}/", web.port), "https://");
    let mut got: Value = serde_json::from_str(&text).unwrap();
    if let Some(t) = got.get_mut("timestamps") {
        let start = t["start"].as_i64().unwrap();
        assert!((time::unix_ms() - start) < 30_000);
        if let Some(end) = t.get("end").and_then(Value::as_i64) {
            t["end"] = json!(end - start + 1000);
        }
        t["start"] = json!(1000);
    }
    assert_eq!(&got, want, "caso {case}");
}

#[test]
fn estados_como_el_csharp() {
    let (dir, web1) = (Dir::new(), web(true));
    let p = pipe(ready);
    let d = presence(&dir, &web1, &p, no_covers(), tuning(&dir));
    let s1 = Arc::new(song());
    d.set_enabled(true);
    assert_eq!(d.status(), "Se conectará con Discord al reproducir");
    // preparada pero sin sonar: no se anuncia
    d.update(Some(NowPlaying { playing: false, ..playing(&s1, "Tema  Falso", 0.0) }));
    std::thread::sleep(600 * MS);
    assert_eq!(p.count(0), 0);
    d.update(Some(playing(&s1, "Tema  Falso", 10.0)));
    same_activity(&p.wait_states(1), &web1, 0);
    let first = &p.frames.lock().unwrap()[0].1.clone();
    assert_eq!(first, &json!({ "v": 1, "client_id": "1556108452797878272" }));
    let sent = &p.states()[0];
    assert_eq!((sent["cmd"].as_str(), sent["args"]["pid"].as_u64()), (Some("SET_ACTIVITY"), Some(std::process::id().into())));
    assert_eq!(d.status(), "Conectado a Discord como Fulano");
    // el avance normal no manda nada
    d.update(Some(playing(&s1, "Tema  Falso", 10.7)));
    std::thread::sleep(700 * MS);
    assert_eq!(p.count(1), 1);
    d.set_show(Show::Title);
    d.update(Some(NowPlaying { playing: false, ..playing(&s1, "Tema  Falso", 11.0) }));
    wait("en pausa", Duration::from_secs(5), || p.states().last().unwrap()["args"]["activity"].get("timestamps").is_none());
    same_activity(&p.states().last().unwrap()["args"]["activity"], &web1, 1);
    // desactivado: se quita y se cierra
    d.set_enabled(false);
    wait("cierre", Duration::from_secs(5), || p.count(99) == 1);
    assert!(p.states().last().unwrap()["args"].get("activity").is_none());
    let log = std::fs::read_to_string(dir.0.join("discord.log")).unwrap();
    assert!(log.contains("Conectado a Discord (Fulano)") && log.contains("Estado: Tema Falso — Grupo Falso feat. Nadie · carátula") && log.contains("Estado: quitado"));

    // sin iconos ni carátula ni artista
    let (dir, web2) = (Dir::new(), web(false));
    let p = pipe(ready);
    let d = presence(&dir, &web2, &p, no_covers(), tuning(&dir));
    let s2 = Arc::new(Song { path: r"X:\b.mp3".into(), title: "Ñ".into(), artist: "Otro".into(), metadata_loaded: true, ..Default::default() });
    d.set_enabled(true);
    d.update(Some(NowPlaying { artist: " ".into(), ..playing(&s2, "Ñ", 0.0) }));
    same_activity(&p.wait_states(1), &web2, 2);
}

#[test]
fn rechazos_y_reconexion() {
    let (dir, web) = (Dir::new(), web(true));
    let turn = AtomicU32::new(0);
    let p = pipe(move |op, v| {
        if op != 1 {
            return ready(op, v);
        }
        let error = |m: &str| (1, json!({ "evt": "ERROR", "data": { "message": m } }));
        match turn.fetch_add(1, SeqCst) {
            0 => vec![(3, json!({ "hola": 1 })), error("child \"activity\" fails")],
            1 => vec![(1, json!({ "evt": null }))],
            2 => vec![(2, json!({ "code": 1000 }))],
            _ => vec![],
        }
    });
    let d = presence(&dir, &web, &p, no_covers(), tuning(&dir));
    d.set_show(Show::App);
    let s = Arc::new(Song { path: r"X:\Tema.mp3".into(), artist: "Otro".into(), album: "z".repeat(200), duration: Some(5.0), ..song() });
    d.set_enabled(true);
    d.update(Some(playing(&s, "", 0.0)));
    // rechazado: otra vez, sin lo más nuevo
    let plain = p.wait_states(2);
    assert!(plain.get("buttons").is_none() && plain.get("status_display_type").is_none());
    assert_eq!(plain["details"], "Tema"); // sin título, el nombre del archivo
    assert_eq!(p.frames.lock().unwrap().iter().find(|f| f.0 == 4).unwrap().1, json!({ "hola": 1 })); // PING → PONG
    // Discord se cierra: se vuelve a conectar y se manda otra vez
    let s3 = Arc::new(Song { path: "3".into(), ..(*s).clone() });
    d.update(Some(playing(&s3, "Tres", 0.0)));
    p.wait_states(4);
    assert_eq!((p.count(0), p.count(99)), (2, 1));
    let states = p.states();
    assert_eq!(states[2]["args"]["activity"]["details"], states[3]["args"]["activity"]["details"]);
    // al soltarlo se corta todo
    drop(d);
    wait("cierre", Duration::from_secs(3), || p.count(99) == 2);
}

#[test]
fn limite_de_cambios_y_pausa() {
    let (dir, web) = (Dir::new(), web(true));
    let p = pipe(ready);
    let d = presence(&dir, &web, &p, no_covers(), Tuning { pause_keep: 1500 * MS, cover_wait: 100 * MS, ..tuning(&dir) });
    d.set_enabled(true);
    let s = Arc::new(song());
    let t = Instant::now();
    // pasar de canción deprisa: solo cuenta la última de cada tirón, y nunca más de 5 en 20 s
    for i in 0..60 {
        d.update(Some(playing(&s, &format!("Tema {i}"), 0.0)));
        std::thread::sleep(if i % 5 == 4 { 600 * MS } else { 20 * MS });
    }
    assert!(t.elapsed() > Duration::from_secs(8));
    let frames = p.frames.lock().unwrap().clone();
    let times: Vec<Instant> = frames.iter().filter(|f| f.0 == 1).map(|f| f.2).collect();
    assert_eq!(times.len(), 5);
    assert!(times.windows(2).all(|w| w[1] - w[0] > 950 * MS), "{times:?}");
    assert!(p.states().iter().all(|s| s["args"]["activity"]["details"].as_str().unwrap().ends_with(['4', '9'])));

    // en pausa se quita al rato
    let dir = Dir::new();
    let p = pipe(ready);
    let d = presence(&dir, &web, &p, no_covers(), Tuning { pause_keep: 1500 * MS, ..tuning(&dir) });
    d.set_enabled(true);
    d.update(Some(playing(&s, "Tema", 0.0)));
    p.wait_states(1);
    d.update(Some(NowPlaying { playing: false, ..playing(&s, "Tema", 0.0) }));
    assert!(p.wait_states(2).is_object());
    assert!(p.wait_states(3).is_null());
}

#[test]
fn caratula_que_tarda_y_se_renueva() {
    let (dir, web) = (Dir::new(), web(true));
    let p = pipe(ready);
    let up = Arc::new(AtomicBool::new(false));
    let u = up.clone();
    let t = Tuning { image_ok: Some(Box::new(move |_| u.load(SeqCst))), cover_recheck: 300 * MS, refresh_every: 1500 * MS, ..tuning(&dir) };
    let d = presence(&dir, &web, &p, no_covers(), t);
    d.set_enabled(true);
    d.update(Some(playing(&Arc::new(song()), "Tema", 0.0)));
    let image = |v: &Value| v["assets"]["large_image"].as_str().unwrap().to_owned();
    assert!(image(&p.wait_states(1)).ends_with("/echoplex-logo-light.png")); // aún no responde: el logo
    up.store(true, SeqCst);
    assert_eq!(image(&p.wait_states(2)), "https://img.test/bien.jpg?v=1");
    assert_eq!(image(&p.wait_states(3)), "https://img.test/bien.jpg?v=2"); // renovada
}

#[test]
fn caratulas_propias() {
    let (dir, web) = (Dir::new(), web(true));
    let p = pipe(ready);
    let png = b"\x89PNG\r\n\x1a\nfalsa".to_vec();
    let b = png.clone();
    let covers: CoverBytes = Arc::new(move |s| Some(if s.album == "De foobar" { b"\xFF\xD8\xFFotra".to_vec() } else { b.clone() }));
    // lo que ya subió foobar2000
    let rich = dir.0.join(r"AppData\foobar2000-v2\foo_discord_rich\images");
    std::fs::create_dir_all(&rich).unwrap();
    std::fs::write(rich.join("art_urls_1.json"), r#"{"DE FOOBAR":"https://img.test/foobar.jpg","mala":null}"#).unwrap();
    // un «programa de subida» que apunta lo que recibe
    let bat = dir.0.join("sube.cmd");
    let seen = dir.0.join("visto.txt");
    std::fs::write(&bat, format!("@echo off\r\nset /p f=\r\necho %f%>>\"{}\"\r\nif not exist \"%f%\" exit 1\r\necho aviso\r\necho https://img.test/subida.png\r\n", seen.display())).unwrap();
    let d = presence(&dir, &web, &p, covers, tuning(&dir));
    d.set_manual_covers(true);
    d.set_upload_command(Some(&format!("\"{}\"", bat.display())));
    assert!(d.can_upload());
    d.set_enabled(true);
    let s = Arc::new(song());
    d.update(Some(playing(&s, "Tema", 0.0)));
    assert_eq!(p.wait_states(1)["assets"]["large_image"], "https://img.test/subida.png");
    let other = Arc::new(Song { path: "2".into(), album: "De foobar".into(), ..song() });
    d.update(Some(playing(&other, "Dos", 0.0)));
    assert_eq!(p.wait_states(2)["assets"]["large_image"], "https://img.test/foobar.jpg");
    // guardadas por la huella de la imagen, con el formato del C#
    let saved: Value = serde_json::from_slice(&std::fs::read(dir.0.join("discord-covers.json")).unwrap()).unwrap();
    let key = text::hex(&text::sha256(&png)[..16]);
    assert_eq!(saved[&key], json!({ "album": "Disco Uno", "url": "https://img.test/subida.png", "original": true }));
    assert_eq!(saved.as_object().unwrap().len(), 2);
    let seen_text = || std::fs::read_to_string(&seen).unwrap();
    assert!(seen_text().trim().ends_with(&format!("echoplex_{}.png", &key[..16])) && seen_text().lines().count() == 1);
    // «volver a subir»: cada imagen distinta, una vez
    assert_eq!(d.refresh_covers(&[s.clone(), s.clone(), other.clone()]).unwrap(), (2, 0));
    assert_eq!(seen_text().lines().count(), 3);
    assert_eq!(std::fs::read_dir(dir.0.join("discord")).unwrap().count(), 0); // sin restos
    assert_eq!(web_image_extension(b"RIFF....WEBP"), Some(".webp"));
}
