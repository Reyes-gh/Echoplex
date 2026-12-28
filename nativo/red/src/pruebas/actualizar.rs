//! Actualizar, con un zip y una carpeta de programa inventados.

use super::falso::{reply, serve};
use super::{Dir, net};
use crate::text::{hex, sha256};
use crate::update::{file_version, parse_version};
use crate::*;
use serde_json::json;
use std::os::windows::fs::OpenOptionsExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

/// Un zip como los de verdad (con deflate o sin comprimir).
pub fn make_zip(files: &[(&str, &[u8])], packed: bool) -> Vec<u8> {
    let (mut out, mut index) = (Vec::new(), Vec::new());
    for (name, data) in files {
        let at = out.len() as u32;
        let body = if packed { miniz_oxide::deflate::compress_to_vec(data, 6) } else { data.to_vec() };
        let mut common = vec![20, 0, 0, 8, if packed { 8 } else { 0 }, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        for v in [body.len(), data.len()] {
            common.extend_from_slice(&(v as u32).to_le_bytes());
        }
        common.extend_from_slice(&(name.len() as u16).to_le_bytes());
        common.extend_from_slice(&[0, 0]);
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&common);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&body);
        index.extend_from_slice(b"PK\x01\x02\x14\0");
        index.extend_from_slice(&common);
        index.extend_from_slice(&[0; 10]);
        index.extend_from_slice(&at.to_le_bytes());
        index.extend_from_slice(name.as_bytes());
    }
    let at = out.len() as u32;
    out.extend_from_slice(&index);
    out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    for v in [files.len() as u16; 2] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&(index.len() as u32).to_le_bytes());
    out.extend_from_slice(&at.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

fn windows(file: &str) -> String {
    format!(r"{}\System32\{file}", std::env::var("SystemRoot").unwrap())
}

#[test]
fn zip() {
    let dir = Dir::new();
    let zip = dir.0.join("x.zip");
    let big = super::falso::data(300_000);
    for packed in [true, false] {
        let out = dir.0.join(format!("fuera{packed}"));
        std::fs::write(&zip, make_zip(&[("a.txt", b"hola"), ("es/", b""), ("es/b.dll", &big), ("vacio", b"")], packed)).unwrap();
        crate::zip::extract(&zip, &out).unwrap();
        assert!(std::fs::read(out.join("es/b.dll")).unwrap() == big && std::fs::read(out.join("vacio")).unwrap().is_empty());
    }
    for name in ["../fuera.txt", "a/../../x", "C:/x", "/x", "a:b", "nul.", "a//b"] {
        std::fs::write(&zip, make_zip(&[(name, b"mal")], true)).unwrap();
        assert!(crate::zip::extract(&zip, &dir.0.join("malo")).is_err(), "{name}");
    }
    let whole = make_zip(&[("a.txt", &big)], true);
    for cut in [0, 10, whole.len() / 2, whole.len() - 30] {
        std::fs::write(&zip, &whole[..cut]).unwrap();
        assert!(crate::zip::extract(&zip, &dir.0.join("cortado")).is_err());
    }
    let mut broken = whole;
    broken[1000..3000].fill(0xFF);
    std::fs::write(&zip, broken).unwrap();
    assert!(crate::zip::extract(&zip, &dir.0.join("roto")).is_err());
}

#[test]
fn versiones() {
    assert_eq!(parse_version("v2.0.6"), Some((2, 0, 6)));
    assert_eq!(parse_version("2.1"), Some((2, 1, 0)));
    assert_eq!(parse_version("2.0.6.1"), Some((2, 0, 6)));
    assert!(["2", "v", "2.x", "", "2.0.6-beta", "1.2.3.4.5"].iter().all(|t| parse_version(t).is_none()));
}

#[test]
fn buscar_e_instalar() {
    let new_exe = windows("where.exe");
    // de una copia: el de Windows contesta con la versión de sus textos traducidos, que están aparte
    let copy = Dir::new();
    std::fs::copy(&new_exe, copy.0.join("x.exe")).unwrap();
    let v = file_version(&copy.0.join("x.exe")).unwrap();
    let tag = format!("v{}.{}.{}", v.0, v.1, v.2);
    let exe = std::fs::read(&new_exe).unwrap();
    let zip = make_zip(&[("Echoplex.exe", &exe), ("es/textos.dll", b"nuevo"), ("LEEME.txt", b"n")], true);
    let digest = Arc::new(Mutex::new(format!("sha256:{}", hex(&sha256(&zip)).to_uppercase())));
    let (d2, t2) = (digest.clone(), Arc::new(Mutex::new(tag.clone())));
    let t3 = t2.clone();
    let f = serve(move |req, s| {
        let port = s.local_addr().unwrap().port();
        if req.target == "/zip" {
            return reply(s, req, 200, "", &zip);
        }
        let asset = |n: &str| json!({ "name": n, "browser_download_url": format!("http://127.0.0.1:{port}/zip"), "digest": *d2.lock().unwrap() });
        let name = format!("Echoplex-1-win-x64{}.zip", "");
        let body = json!({ "tag_name": *t3.lock().unwrap(), "assets": [asset("Echoplex-1-portable-win-x64.zip"), asset("otra.zip"), asset(&name)] });
        reply(s, req, 200, "Content-Type: application/json\r\n", body.to_string().as_bytes())
    });
    let (data, app) = (Dir::new(), Dir::new());
    let up = UpdateService::new(net(&data, f.port), Some(app.0.clone()));
    let ct = Cancel::new();
    let state = |t: &str| {
        *t2.lock().unwrap() = t.into();
        up.check(&ct).unwrap()
    };
    assert_eq!(state("v2.0.5").message, "Tienes la última versión (2.0.5)");
    assert_eq!(state("beta").state, UpdateState::Failed);
    let found = state(&tag);
    assert_eq!(found.state, UpdateState::Available, "{found:?}");
    let release = found.release.unwrap();

    // el programa que hay, en marcha
    let write = |n: &str, b: &[u8]| {
        std::fs::create_dir_all(app.0.join(n).parent().unwrap()).unwrap();
        std::fs::write(app.0.join(n), b).unwrap();
    };
    let old = std::fs::read(windows("ping.exe")).unwrap();
    write("Echoplex.exe", &old);
    write("es/textos.dll", b"viejo");
    write("mio.txt", b"mio");
    let mut running = Command::new(app.0.join("Echoplex.exe")).args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();

    // huella que no coincide: no se toca nada
    let bad = ReleaseInfo { digest: Some("sha256:00".into()), ..release.clone() };
    assert!(up.install(&bad, &ct).unwrap().message.contains("no coincide con la huella"));
    let other = ReleaseInfo { version: (99, 0, 0), ..release.clone() };
    assert!(up.install(&other, &ct).unwrap().message.starts_with("El zip dice ser la versión 99.0.0 pero contiene la"));
    // un archivo que no se puede cambiar (una carpeta con su nombre): marcha atrás
    std::fs::create_dir_all(app.0.join("LEEME.txt/x")).unwrap();
    let r = up.install(&release, &ct).unwrap();
    assert!(r.message.starts_with("No se pudo instalar"), "{r:?}");
    assert!(std::fs::read(app.0.join("Echoplex.exe")).unwrap() == old && std::fs::read(app.0.join("es/textos.dll")).unwrap() == b"viejo");
    assert!(!app.0.join("Echoplex.exe.old").exists());
    std::fs::remove_dir_all(app.0.join("LEEME.txt")).unwrap();

    let r = up.install(&release, &ct).unwrap();
    assert_eq!((r.state, r.message), (UpdateState::Installed, format!("Echoplex {} instalado: se usará al reiniciar", &tag[1..])));
    assert!(std::fs::read(app.0.join("Echoplex.exe")).unwrap() == exe && std::fs::read(app.0.join("es/textos.dll")).unwrap() == b"nuevo");
    assert!(!data.0.join("updates").exists());
    // con el viejo aún abierto, su .old se queda para la próxima
    UpdateService::cleanup_old_files(Some(&app.0));
    assert!(app.0.join("Echoplex.exe.old").exists() && !app.0.join("es/textos.dll.old").exists());
    running.kill().unwrap();
    running.wait().unwrap();
    super::wait("limpieza", std::time::Duration::from_secs(5), || {
        UpdateService::cleanup_old_files(Some(&app.0));
        !app.0.join("Echoplex.exe.old").exists() && !app.0.join("echoplex-old.txt").exists()
    });
    // sin lista: solo los que son de una actualización
    for n in ["Echoplex.dll", "Echoplex.dll.old", "sola.dll.old", "mio.txt.old", "es/x.resources.dll", "es/x.resources.dll.old"] {
        write(n, b"x");
    }
    UpdateService::cleanup_old_files(Some(&app.0));
    let left = |n: &str| app.0.join(n).exists();
    assert!(!left("Echoplex.dll.old") && !left("es/x.resources.dll.old") && left("sola.dll.old") && left("mio.txt.old") && left("mio.txt"));
}

/// Al llegar desde una versión de .NET sobran los archivos que traía; lo que no era suyo se queda.
#[test]
fn restos_de_net() {
    let app = Dir::new();
    let write = |n: &str| std::fs::write(app.0.join(n), b"x").unwrap();
    let left = |n: &str| app.0.join(n).exists();
    let net = ["Echoplex.dll", "Echoplex.deps.json", "NAudio.Core.dll", "TagLibSharp.dll", "QRCoder.dll"];
    net.iter().chain(&["Echoplex.exe", "Echoplex.exe.old", "mio.dll"]).for_each(|n| write(n));
    // sin haber actualizado no se borra nada
    UpdateService::cleanup_old_files(Some(&app.0));
    assert!(net.iter().all(|n| left(n)));
    std::fs::write(app.0.join("Echoplex.exe.old"), b"x").unwrap();
    std::fs::write(app.0.join("echoplex-old.txt"), "Echoplex.exe.old\r\n").unwrap();
    // una en uso: se queda, con la lista, para la próxima
    let busy = std::fs::OpenOptions::new().read(true).share_mode(1).open(app.0.join("QRCoder.dll")).unwrap();
    UpdateService::cleanup_old_files(Some(&app.0));
    assert!(left("QRCoder.dll") && left("echoplex-old.txt") && !left("Echoplex.exe.old") && !left("Echoplex.dll"));
    drop(busy);
    UpdateService::cleanup_old_files(Some(&app.0));
    assert!(!net.iter().any(|n| left(n)) && !left("echoplex-old.txt") && left("Echoplex.exe") && left("mio.dll"));
}
