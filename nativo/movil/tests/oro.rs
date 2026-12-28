//! La misma tanda de peticiones que contestó el servidor de C# (`oro/oro.json`), contra este; se comparan byte a byte.
//! Solo se tapan las fechas de «ahora» y los identificadores de las listas creadas durante la prueba.
//! Se regenera con `<banco>\oro-movil\regenerar.sh`.

mod comun;

use movil::Servidor;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::Arc;

struct Respuesta {
    estado: u64,
    cabeceras: Vec<(String, String)>,
    cuerpo: Vec<u8>,
}

fn pedir(puerto: u16, c: &Value) -> Respuesta {
    let cuerpo = c["cuerpo"].as_str().unwrap_or("");
    let mut p = format!("{} {} HTTP/1.1\r\nHost: 127.0.0.1\r\nAccept-Encoding: identity\r\n", c["http"].as_str().unwrap(), c["url"].as_str().unwrap());
    if !cuerpo.is_empty() {
        p += &format!("Content-Length: {}\r\n", cuerpo.len());
    }
    for h in c["h"].as_array().unwrap() {
        p += &format!("{}: {}\r\n", h[0].as_str().unwrap(), h[1].as_str().unwrap());
    }
    p += "Connection: close\r\n\r\n";
    p += cuerpo;
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, puerto)).unwrap();
    s.write_all(p.as_bytes()).unwrap();
    let mut todo = Vec::new();
    s.read_to_end(&mut todo).unwrap();
    let fin = todo.windows(4).position(|w| w == b"\r\n\r\n").expect("sin cabecera");
    let cabeza = String::from_utf8_lossy(&todo[..fin]).into_owned();
    let mut lineas = cabeza.lines();
    let estado = lineas.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    let cabeceras = lineas.filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.into(), v.into())).collect();
    Respuesta { estado, cabeceras, cuerpo: todo.split_off(fin + 4) }
}

/// Tapa lo que cambia de una vez a otra.
fn tapar(b: &[u8], hecho: &str, listas: &[String]) -> Vec<u8> {
    let mut v = b.to_vec();
    let cifra = |x: &u8| x.is_ascii_digit();
    let mut i = 0;
    while i < v.len() {
        let resto = &v[i..];
        if resto.len() >= 24 && resto[..4].iter().all(cifra) && resto[4] == b'-' && resto[10] == b'T' && resto[23] == b'Z' {
            if &resto[..24] >= hecho.as_bytes() {
                v[i..i + 24].copy_from_slice(b"AHORA-------------------");
            }
            i += 24;
            continue;
        }
        if resto.starts_with(b"lastModified") {
            let mut j = i + 12;
            while j < v.len() && !cifra(&v[j]) {
                j += 1;
            }
            while j < v.len() && cifra(&v[j]) {
                v[j] = b'0';
                j += 1;
            }
            i = j;
            continue;
        }
        if resto.starts_with(b"pl-") && resto.len() >= 35 && resto[3..35].iter().all(u8::is_ascii_hexdigit) {
            if !listas.iter().any(|l| l.as_bytes() == &resto[3..35]) {
                v[i + 3..i + 35].fill(b'N');
            }
            i += 35;
            continue;
        }
        i += 1;
    }
    v
}

fn fnv(b: &[u8]) -> String {
    format!("{:016x}", b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &x| (h ^ u64::from(x)).wrapping_mul(0x100_0000_01b3)))
}

#[test]
fn como_el_de_csharp() {
    let falso = Arc::new(comun::Falso::new());
    let hecho = falso.estado["hecho"].as_str().unwrap().to_string();
    let listas: Vec<String> = falso.estado["listas"].as_array().unwrap().iter().map(|l| l["id"].as_str().unwrap().into()).collect();
    let ajustes = comun::ajustes(&falso.estado, std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("oro"));
    let servidor = Servidor::new(falso, ajustes);
    let puerto = servidor.arrancar(Ipv4Addr::LOCALHOST.into(), 0).unwrap();

    let casos: Vec<Value> = serde_json::from_str(include_str!("oro/oro.json")).unwrap();
    let mut distintas = Vec::new();
    for (n, c) in casos.iter().enumerate() {
        let r = pedir(puerto, c);
        let modo = c["modo"].as_str().unwrap();
        let cabeceras: Vec<(String, String)> =
            c["cabeceras"].as_array().unwrap().iter().map(|h| (h[0].as_str().unwrap().into(), h[1].as_str().unwrap().into())).collect();
        let largo = c["largo"].as_u64().unwrap() as usize;
        // una respuesta HEAD no lleva cuerpo
        let mut mal = String::new();
        if Some(r.estado) != c["estado"].as_u64() {
            mal = format!("estado {} en vez de {}", r.estado, c["estado"]);
        } else if modo == "estado" {
            if r.cabeceras.first() != cabeceras.first() {
                mal = "otro tipo".into();
            }
        } else if r.cabeceras != cabeceras {
            mal = format!("cabeceras {:?} en vez de {:?}", r.cabeceras, cabeceras);
        } else if r.cuerpo.len() != largo {
            mal = format!("{} bytes en vez de {largo}", r.cuerpo.len());
        } else if matches!(modo, "igual" | "sinhora" | "nuevas") {
            if let Some(suma) = c["fnv"].as_str() {
                if fnv(&r.cuerpo) != suma {
                    mal = "otros bytes".into();
                }
            } else if tapar(&r.cuerpo, &hecho, &listas) != tapar(&comun::base64(&c["b64"]), &hecho, &listas) {
                mal = "otro cuerpo".into();
            }
        }
        if !mal.is_empty() {
            let suyo = comun::base64(&c["b64"]);
            let de = tapar(&r.cuerpo, &hecho, &listas).iter().zip(tapar(&suyo, &hecho, &listas)).position(|(a, b)| *a != b).unwrap_or(0).saturating_sub(60);
            let trozo = |v: &[u8]| String::from_utf8_lossy(v.get(de..(de + 200).min(v.len())).unwrap_or(&[])).into_owned();
            distintas.push(format!("#{n} {} {}: {mal}\n  C#:   {}\n  Rust: {}", c["http"], c["url"], trozo(&suyo), trozo(&r.cuerpo)));
        }
    }
    println!("{} respuestas comparadas con las de C#, {} distintas", casos.len(), distintas.len());
    assert!(distintas.is_empty(), "{} distintas:\n{}", distintas.len(), distintas.iter().take(8).cloned().collect::<Vec<_>>().join("\n"));
}
