//! El paquete fuera de casa con un GitHub y un nodo de mentira (todo en 127.0.0.1; no se descarga ni arranca Tailscale).

use movil::fuera::{Estado, Nodo, Paquete, direccion_fuera};
use red::Cancel;
use red::httplite::{Body, HttpLite, Response};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

/// Un zip con sus archivos comprimidos (sin CRC, que no se mira).
fn zip(archivos: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut z, mut central) = (Vec::new(), Vec::new());
    let n = |v: &mut Vec<u8>, x: usize, largo: usize| v.extend_from_slice(&x.to_le_bytes()[..largo]);
    for (nombre, datos) in archivos {
        let c = miniz_oxide::deflate::compress_to_vec(datos, 6);
        let local = z.len();
        z.extend_from_slice(b"PK\x03\x04\x14\0\0\0\x08\0\0\0\0\0\0\0\0\0");
        n(&mut z, c.len(), 4);
        n(&mut z, datos.len(), 4);
        n(&mut z, nombre.len(), 2);
        n(&mut z, 0, 2);
        z.extend_from_slice(nombre.as_bytes());
        z.extend_from_slice(&c);
        central.extend_from_slice(b"PK\x01\x02\x14\0\x14\0\0\0\x08\0\0\0\0\0\0\0\0\0");
        n(&mut central, c.len(), 4);
        n(&mut central, datos.len(), 4);
        n(&mut central, nombre.len(), 2);
        central.extend_from_slice(&[0; 12]);
        n(&mut central, local, 4);
        central.extend_from_slice(nombre.as_bytes());
    }
    let donde = z.len();
    z.extend_from_slice(&central);
    z.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    n(&mut z, archivos.len(), 2);
    n(&mut z, archivos.len(), 2);
    n(&mut z, central.len(), 4);
    n(&mut z, donde, 4);
    n(&mut z, 0, 2);
    z
}

fn sha256(d: &[u8]) -> String {
    let mut h = [0; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, d, &mut h).ok().unwrap() };
    h.iter().map(|b| format!("{b:02x}")).collect()
}

fn limpia(nombre: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(nombre);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn descarga_y_nodo() {
    let dir = limpia("fuera");
    // el nodo de mentira se compila aquí mismo
    let exe = dir.join("nodo.exe");
    let fuente = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/nodo_falso.rs.in");
    let rustc = std::process::Command::new(std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into())).args(["--edition", "2021", "--crate-name", "nodo", "-o"]).arg(&exe).arg(fuente).status();
    assert!(rustc.unwrap().success());
    let exe = std::fs::read(exe).unwrap();

    // (zip, huella que se publica)
    let publicado = Arc::new(Mutex::new((Vec::<u8>::new(), String::new())));
    let puerto = Arc::new(Mutex::new(0));
    let (p, q) = (publicado.clone(), puerto.clone());
    let github = HttpLite::start(
        Ipv4Addr::LOCALHOST.into(),
        0,
        Arc::new(move |r| {
            let (zip, huella) = p.lock().unwrap().clone();
            match r.path.as_str() {
                "/releases/tags/v2.0.5" => Response::text(
                    200,
                    format!(
                        r#"{{"assets":[{{"name":"Echoplex-2.0.5-fuera-de-casa-windows.zip","size":{},"digest":"{huella}","browser_download_url":"http://127.0.0.1:{}/zip"}}]}}"#,
                        zip.len(),
                        q.lock().unwrap()
                    ),
                ),
                "/zip" => Response::new("application/zip", Body::Bytes(zip)),
                _ => Response::text(404, ""),
            }
        }),
    )
    .unwrap();
    *puerto.lock().unwrap() = github.port();
    let mut paquete = Paquete::new(dir.join("datos"), dir.join("programa"), "2.0.5");
    paquete.api = format!("http://127.0.0.1:{}", github.port());
    let ct = Cancel::new();
    let bajar = |z: Vec<u8>, huella: Option<&str>| {
        let h = huella.map_or_else(|| format!("sha256:{}", sha256(&z)), String::from);
        *publicado.lock().unwrap() = (z, h);
        let (pasos, cambios) = (Mutex::new(Vec::new()), Mutex::new(0));
        let r = paquete.descargar(&ct, &|x| pasos.lock().unwrap().push(x), &|| *cambios.lock().unwrap() += 1);
        (r, pasos.into_inner().unwrap(), cambios.into_inner().unwrap())
    };
    assert_eq!(bajar(zip(&[("echoplex-tailscale.exe", &exe)]), Some("sha256:00")).0.unwrap_err(), "La descarga no coincide con la huella publicada en GitHub; no se ha instalado.");
    assert_eq!(bajar(zip(&[("otro.txt", b"x")]), None).0.unwrap_err(), "El paquete no contiene echoplex-tailscale.exe.");
    assert!(bajar(zip(&[("../fuga.txt", b"x")]), None).0.unwrap_err().contains("dañado"));
    assert!(!dir.join("datos/paquetes/fuga.txt").exists() && paquete.ejecutable().is_none() && !paquete.anticuado());
    let (r, pasos, cambios) = bajar(zip(&[("echoplex-tailscale.exe", &exe), ("sub/leeme.txt", b"hola")]), None);
    assert!(r.is_ok() && cambios == 1 && pasos.last() == Some(&1.0), "{r:?}");
    assert_eq!(std::fs::read(paquete.carpeta().join("echoplex-tailscale.exe")).unwrap(), exe);
    assert!(!paquete.anticuado());
    paquete.version = "2.0.6".into();
    assert!(paquete.anticuado());
    assert_eq!(paquete.descargar(&ct, &|_| {}, &|| {}).unwrap_err(), "La versión 2.0.6 aún no está publicada en GitHub con el paquete.");

    // el proceso
    let (avisa, avisos) = mpsc::channel();
    let nodo = Nodo::new(move |e| _ = avisa.send(e));
    let esperar = |que: &dyn Fn(&Estado) -> bool| {
        let fin = Instant::now() + Duration::from_secs(10);
        loop {
            let e: Estado = avisos.recv_timeout(fin.saturating_duration_since(Instant::now())).expect("no llega el estado");
            if que(&e) {
                return e;
            }
        }
    };
    nodo.arrancar(&paquete, 4321, "echoplex-pc");
    let e = esperar(&|e| e.estado == "Running");
    assert_eq!((e.ip.as_deref(), e.dns.as_deref(), e.usuario.as_deref()), (Some("100.64.0.7"), Some("echoplex-pc"), Some("http://127.0.0.1:4321")));
    assert!(nodo.en_marcha());
    assert_eq!(direccion_fuera(&nodo, 4321, &ct), (Some("http://100.64.0.7:4321".into()), false));
    nodo.iniciar_sesion();
    assert_eq!(esperar(&|e| e.estado == "NeedsLogin").enlace.as_deref(), Some("http://127.0.0.1/entrar"));
    nodo.cerrar_sesion();
    assert_eq!(esperar(&|e| e.error.is_some()).estado, "NeedsLogin");
    // reiniciar espera al anterior
    nodo.arrancar(&paquete, 4322, "echoplex-pc");
    esperar(&|e| e.estado == "Running");
    nodo.parar();
    esperar(&|e| e.estado == "Stopped");
    nodo.esperar();
    assert!(!nodo.en_marcha());
    nodo.arrancar(&paquete, 1, "muere");
    assert_eq!(esperar(&|e| e.estado == "Error").error.as_deref(), Some("El Tailscale de Echoplex se ha cerrado"));
    // al que no hace caso se le mata a los 3 s
    nodo.arrancar(&paquete, 1, "sordo");
    esperar(&|e| e.estado == "Running");
    let t = Instant::now();
    nodo.parar();
    nodo.esperar();
    assert!(t.elapsed() >= Duration::from_secs(3) && t.elapsed() < Duration::from_secs(6));
    paquete.quitar();
    assert!(paquete.ejecutable().is_none());
    nodo.arrancar(&paquete, 1, "x");
    assert_eq!(esperar(&|e| e.estado == "Error").error.as_deref(), Some("Falta el paquete fuera de casa"));
}
