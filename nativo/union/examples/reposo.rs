//! Lo que gasta la casa sin hacer nada, con una biblioteca inventada.
//!   ECHOPLEX_DATA=<base>\datos reposo crear 10000     la inventa en <base>\musica
//!   ECHOPLEX_DATA=<base>\datos reposo medir [movil]   la abre, espera a que acabe y mide 20 s
#[path = "../tests/comun/mod.rs"]
mod comun;
#[path = "../../audio/tests/comun/mod.rs"]
mod tarjeta;

use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use union_echoplex::{Aviso, Casa, Opciones};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;

fn cpu_ms() -> f64 {
    let mut t = [FILETIME::default(); 4];
    let [a, b, c, d] = &mut t;
    unsafe { GetProcessTimes(GetCurrentProcess(), a, b, c, d).unwrap() };
    t[2..].iter().map(|x| ((x.dwHighDateTime as u64) << 32 | x.dwLowDateTime as u64) as f64 / 1e4).sum()
}

fn hilos() -> usize {
    unsafe {
        let s = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).unwrap();
        let mut e = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
        let (yo, mut n) = (GetCurrentProcessId(), 0);
        let mut r = Thread32First(s, &mut e);
        while r.is_ok() {
            n += (e.th32OwnerProcessID == yo) as usize;
            r = Thread32Next(s, &mut e);
        }
        n
    }
}

fn mb() -> (f64, f64) {
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as *mut _, size_of_val(&m) as u32).unwrap() };
    (m.PrivateUsage as f64 / 1048576.0, m.PeakPagefileUsage as f64 / 1048576.0)
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let que = a.first().map_or("", |s| s);
    if que == "crear" {
        let dir = PathBuf::from(std::env::var("ECHOPLEX_DATA").expect("falta ECHOPLEX_DATA"));
        assert!(!dir.join("settings.json").exists(), "ahí ya hay unos datos");
        let musica = dir.parent().unwrap().join("musica");
        let n: usize = a[1].parse().unwrap();
        let sonido = comun::mp3("", "", "", 1.0);
        let sonido = &sonido[sonido.windows(2).position(|w| w[0] == 0xFF && w[1] & 0xE0 == 0xE0).unwrap()..];
        for i in 0..n {
            let (artista, album) = (format!("Artista {}", i / 100), format!("Álbum {}", i / 10));
            let d = musica.join(&artista).join(&album);
            std::fs::create_dir_all(&d).unwrap();
            let mut f = comun::cabecera_id3(&format!("Canción número {i}"), &artista, &album);
            f.extend_from_slice(sonido);
            std::fs::write(d.join(format!("{:02} Canción número {i}.mp3", i % 10 + 1)), f).unwrap();
        }
        std::fs::create_dir_all(&dir).unwrap();
        let s = json!({ "MusicRoots": [musica], "BpmFromDeezer": false, "BpmFromAudio": false, "RemoteUser": "prueba" });
        std::fs::write(dir.join("settings.json"), s.to_string()).unwrap();
        return println!("{n} canciones");
    }
    assert_eq!(que, "medir", "crear N o medir");
    comun::datos_de_prueba();
    println!("vacío: {} hilos, {:.1} MB", hilos(), mb().0);
    let t = Instant::now();
    let (avisa, avisos) = std::sync::mpsc::channel();
    let avisa = std::sync::Mutex::new(avisa);
    let sistema = Arc::new(tarjeta::Falsa::nueva(1.0));
    let o = Opciones { sitios: comun::sin_internet(), sistema: Some(sistema), escucha: [127, 0, 0, 1].into(), ..Opciones::nuevas((9, 9, 9)) };
    let casa = Casa::abrir(o, move |x| drop(avisa.lock().unwrap().send(x))).unwrap();
    println!("abrir vuelve en {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    let movil = a.get(1).is_some_and(|m| m == "movil");
    casa.cambiar_ajustes(|a| (a.remote_enabled, a.discord_presence, a.remote_port) = (movil, movil, 14040));
    while !matches!(avisos.recv().unwrap(), Aviso::Biblioteca { .. }) {}
    println!("biblioteca de {} en {:.0} ms", casa.biblioteca().len(), t.elapsed().as_secs_f64() * 1e3);
    let leidas = || {
        let b = casa.biblioteca();
        b.canciones.iter().all(|c| !c.por_leer())
    };
    while !leidas() {
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("etiquetas leídas a los {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    if movil {
        comun::pedir(14040, &format!("/rest/getAlbumList2?type=newest&size=10&u=prueba&p={}&v=1.16.1&c=probador&f=json", casa.contrasena_movil()));
    }
    // que se guarde lo que haya y se vayan los hilos de paso
    std::thread::sleep(Duration::from_secs(50));
    let h = hilos();
    let c = cpu_ms();
    std::thread::sleep(Duration::from_secs(20));
    let c = cpu_ms() - c;
    let (privada, pico) = mb();
    println!("en reposo: {h} hilos, {:.1} ms de CPU en 20 s, {privada:.1} MB privados (pico {pico:.1})", c);
    let t = Instant::now();
    casa.cerrar();
    println!("cerrar: {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
}
