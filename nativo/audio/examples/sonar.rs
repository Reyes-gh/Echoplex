//! Pruebas con la tarjeta de verdad, sin que se oiga nada: `sonar <carpeta de sonidos> [segundos]` (0: solo la exclusiva).
//!
//! La salida normal, a volumen cero (el de esta sesión: no toca el de Windows). La exclusiva solo con silencio digital, si
//! ningún otro programa está sonando, y sin tocar el volumen de la tarjeta.

use audio::controles::{Controles, EstadoControles};
use audio::dispositivo::*;
use audio::ecualizador::Ajustes;
use audio::evento::Evento;
use audio::origen::Origen;
use audio::reproductor::*;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::*;
use windows::Win32::System::WindowsProgramming::QueryProcessCycleTime;

/// WASAPI tal cual, apuntando lo que se abre y a qué ritmo pide. En exclusivo no toca el volumen de la tarjeta.
struct Vigilada(Arc<Mutex<Vec<String>>>);

impl Sistema for Vigilada {
    fn equipo(&self, id: Option<&str>) -> Result<Box<dyn Equipo>, FalloSalida> {
        Ok(Box::new(Aparato(Wasapi.equipo(id)?, self.0.clone())))
    }
    fn vigilar(&self, cambio: Box<dyn Fn() + Send + Sync>) -> Option<Box<dyn Send>> {
        Wasapi.vigilar(cambio)
    }
}

struct Aparato(Box<dyn Equipo>, Arc<Mutex<Vec<String>>>);

impl Equipo for Aparato {
    fn nombre(&self) -> String {
        self.0.nombre()
    }
    fn admite_exclusivo(&self, f: &FormatoSalida) -> Result<bool, FalloSalida> {
        let r = self.0.admite_exclusivo(f);
        self.1.lock().unwrap().push(format!("¿{} en {} bits, máscara {:#x}? {r:?}", f.validos, f.bits, f.mascara));
        r
    }
    fn abrir(&self, f: &FormatoSalida, exclusivo: bool) -> Result<Box<dyn Corriente>, FalloSalida> {
        let r = self.0.abrir(f, exclusivo);
        self.1.lock().unwrap().push(match &r {
            Ok(_) => format!("abierta: {} Hz, {} canales, {} bits{}", f.hz, f.canales, f.bits, if exclusivo { ", exclusivo" } else { "" }),
            Err(e) => format!("no se abre: {e}"),
        });
        Ok(Box::new(Hilo { c: r?, exclusivo, registro: self.1.clone(), vueltas: 0, bytes: 0, tarde: 0 }))
    }
}

struct Hilo {
    c: Box<dyn Corriente>,
    exclusivo: bool,
    registro: Arc<Mutex<Vec<String>>>,
    vueltas: u32,
    bytes: usize,
    tarde: u32,
}

impl Corriente for Hilo {
    fn esperar(&mut self, orden: &Evento) -> Result<(), FalloSalida> {
        self.vueltas += 1;
        self.c.esperar(orden)
    }
    fn servir(&mut self, llenar: &mut dyn FnMut(&mut [u8]) -> usize) -> Result<(), FalloSalida> {
        let (mut b, mut t) = (0, 0);
        let exclusivo = self.exclusivo;
        let r = self.c.servir(&mut |d| {
            let n = llenar(d);
            assert!(!exclusivo || d[..n].iter().all(|&x| x == 0), "en exclusivo, solo silencio");
            b += n;
            t += (n < d.len()) as u32;
            n
        });
        self.bytes += b;
        self.tarde += t;
        r
    }
    fn vacia(&mut self) -> Result<bool, FalloSalida> {
        self.c.vacia()
    }
    fn arrancar(&mut self) -> Result<(), FalloSalida> {
        self.c.arrancar()
    }
    fn parar(&mut self) {
        self.c.parar()
    }
    fn volumen(&mut self, volumen: f32, mudo: bool) {
        assert!(self.exclusivo || volumen == 0.0);
        if !self.exclusivo {
            self.c.volumen(volumen, mudo);
        }
    }
}

impl Drop for Hilo {
    fn drop(&mut self) {
        let t = format!("cerrada: {} vueltas, {} bytes, {} entregas cortas", self.vueltas, self.bytes, self.tarde);
        self.registro.lock().unwrap().push(t);
    }
}

fn cpu() -> f64 {
    let mut t = [Default::default(); 4];
    let [a, b, c, d] = &mut t;
    unsafe { GetProcessTimes(GetCurrentProcess(), a, b, c, d).unwrap() };
    [t[2], t[3]].iter().map(|f| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7).sum()
}

fn ciclos() -> u64 {
    let mut n = 0;
    unsafe { QueryProcessCycleTime(GetCurrentProcess(), &mut n).unwrap() };
    n
}

/// (privada, en uso, pico en uso), en MB.
fn memoria() -> (f64, f64, f64) {
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let n = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as *mut _, n).unwrap() };
    let mb = |x: usize| x as f64 / 1048576.0;
    (mb(m.PrivateUsage), mb(m.WorkingSetSize), mb(m.PeakWorkingSetSize))
}

fn medir(que: &str, t: Duration) {
    let (c, y, t0) = (cpu(), ciclos(), Instant::now());
    std::thread::sleep(t);
    let s = t0.elapsed().as_secs_f64();
    let (p, w, pico) = memoria();
    let mc = (ciclos() - y) as f64 / 1e6 / s;
    println!("{que}: {:.3} % de un núcleo, {mc:.2} Mciclos/s; {p:.1} MB privados, {w:.1} MB en uso (pico {pico:.1})", (cpu() - c) / s * 100.0);
}

/// ¿Hay otro programa sonando ahora?
fn alguien_suena() -> bool {
    use windows::core::Interface;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::*;
    let mirar = || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let ds = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut n = 0;
        for i in 0..ds.GetCount()? {
            let m: IAudioSessionManager2 = ds.Item(i)?.Activate(CLSCTX_ALL, None)?;
            let l = m.GetSessionEnumerator()?;
            for j in 0..l.GetCount()? {
                let s: IAudioSessionControl2 = l.GetSession(j)?.cast()?;
                n += (s.GetState()? == AudioSessionStateActive && s.GetProcessId().unwrap_or(0) != std::process::id()) as u32;
            }
        }
        Ok::<_, windows::core::Error>(n)
    };
    mirar().map_or(true, |n| n > 0)
}

struct Lista(Vec<PathBuf>);

impl Biblioteca for Lista {
    fn cancion(&self, id: Id) -> Option<Cancion> {
        Some(Cancion {
            id,
            origen: Origen::archivo(self.0.get(id as usize)?),
            titulo: "Prueba".into(),
            artista: "Prueba".into(),
            album: String::new(),
            duracion: None,
            ganancia_db: -3.0,
            medir_tempo: false,
            clave_album: id,
            disco: 0,
            pista: 0,
            texto_carga: None,
        })
    }
}

fn hasta(que: &str, limite: u64, f: impl Fn() -> bool) -> f64 {
    let t = Instant::now();
    while !f() {
        if t.elapsed() > Duration::from_secs(limite) {
            println!("NO LLEGÓ: {que}");
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    t.elapsed().as_secs_f64() * 1000.0
}

fn main() {
    let mut args = std::env::args().skip(1);
    let carpeta = PathBuf::from(args.next().expect("carpeta de sonidos"));
    let segundos: f64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(20.0);
    let nombres = ["larga.flac", "larga.mp3", "silencio.wav", "corta1.wav", "corta2.wav"];
    // para lo exclusivo: silencio digital, y dos cortas para el enlace
    let silencio = |n: &str, s: u32| {
        let datos = s * 44100 * 4;
        let mut v = b"RIFF".to_vec();
        v.extend((36 + datos).to_le_bytes());
        v.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        v.extend(44100u32.to_le_bytes());
        v.extend((44100u32 * 4).to_le_bytes());
        v.extend(b"\x04\0\x10\0data");
        v.extend(datos.to_le_bytes());
        v.resize(44 + datos as usize, 0);
        std::fs::write(carpeta.join(n), v).unwrap();
    };
    silencio("silencio.wav", 3);
    silencio("corta1.wav", 2);
    silencio("corta2.wav", 2);
    let lista = Arc::new(Lista(nombres.iter().map(|n| carpeta.join(n)).collect()));

    println!("dispositivos: {}", dispositivos().len());
    medir("antes de crear el reproductor", Duration::from_millis(300));
    let registro = Arc::new(Mutex::new(Vec::new()));
    let (tx, avisos) = mpsc::channel();
    let r = Reproductor::con_sistema(lista, Arc::new(Vigilada(registro.clone())), move |a| drop(tx.send(a))).unwrap();
    r.poner_volumen(0.0);
    r.poner_radio_automatica(false);
    r.preparar_lista("p", "Prueba", vec![0], None);
    medir("sin abrir nada", Duration::from_secs(2));

    if segundos == 0.0 {
        // solo lo exclusivo: espera un rato a que nadie esté sonando
        let t = Instant::now();
        while alguien_suena() && t.elapsed() < Duration::from_secs(540) {
            std::thread::sleep(Duration::from_secs(5));
        }
        exclusivo(&r);
        drop(r);
        println!("{}", registro.lock().unwrap().join("\n"));
        return avisos.try_iter().for_each(|a| println!("{a:?}"));
    }
    for (id, nombre) in [(0, "FLAC"), (1, "MP3")] {
        r.sonar_lista("p", "Prueba", vec![id], None);
        let t = hasta("sonar", 5, || r.estado().actual == Some(id) && r.estado().sonando && r.posicion() > 0.0);
        println!("\n{nombre}: suena a los {t:.0} ms; {}", r.estado().salida.split(" · ").take(2).collect::<Vec<_>>().join(" · "));
        std::thread::sleep(Duration::from_secs(1));
        let (p, t0) = (r.posicion(), Instant::now());
        medir(&format!("{nombre} sonando {segundos} s"), Duration::from_secs_f64(segundos));
        println!("avanza {:.4} s por segundo", (r.posicion() - p) / t0.elapsed().as_secs_f64());
        if id == 0 {
            r.poner_ecualizador(&Ajustes { encendido: true, ganancias: [3.0; 15], margen_automatico: true, ..Default::default() });
            medir("con el ecualizador (15 bandas)", Duration::from_secs(5));
            r.poner_ecualizador(&Ajustes::default());
        }
        r.saltar(120.0);
        println!("salto a 120 s: {:.0} ms", hasta("saltar", 5, || r.posicion() > 120.0));
        r.saltar(30.0);
        println!("salto atrás a 30 s: {:.0} ms", hasta("saltar", 5, || r.posicion() > 30.0 && r.posicion() < 60.0));
        r.pausar();
        hasta("pausar", 5, || !r.estado().sonando);
        std::thread::sleep(Duration::from_millis(500));
        medir("en pausa", Duration::from_secs(5));
    }

    println!();
    exclusivo(&r);
    drop(r);
    println!("{}", registro.lock().unwrap().join("\n"));
    avisos.try_iter().filter(|a| matches!(a, Aviso::Fallo(..) | Aviso::Nota(_))).for_each(|a| println!("{a:?}"));
    std::thread::sleep(Duration::from_millis(300));
    medir("todo cerrado", Duration::from_secs(1));

    controles();
}

fn exclusivo(r: &Reproductor) {
    if alguien_suena() {
        println!("exclusivo: NO PROBADO, otro programa está sonando");
    } else {
        r.poner_exclusivo(true, None);
        r.sonar_lista("p", "Prueba", vec![2, 3, 4], None);
        hasta("la primera", 5, || r.estado().actual == Some(2) && (r.estado().sonando || r.estado().salida.starts_with("Salida normal")));
        println!("exclusivo: {}", r.estado().salida.split(" · ").take(2).collect::<Vec<_>>().join(" · "));
        hasta("la última", 12, || r.estado().actual == Some(4) && r.estado().sonando);
        hasta("el final", 6, || !r.estado().sonando);
    }
}

/// Los controles multimedia, con una ventana que no se enseña y sin decir nunca que suena.
fn controles() {
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let v = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("prueba"), WS_OVERLAPPED, 0, 0, 10, 10, None, None, None, None) };
    let Ok(v) = v else { return println!("controles: sin ventana") };
    let c = Controles::nuevos(v.0 as isize, |_| {});
    // un BMP de 1×1 como portada
    let mut bmp = b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x01\0\0\0\x01\0\0\0\x01\0\x18\0".to_vec();
    bmp.resize(58, 0);
    if let Some(c) = &c {
        c.cancion("Título", "Artista", "Álbum", Some(&bmp));
        c.estado(EstadoControles::Pausa);
    }
    println!("controles multimedia: {}", if c.is_some() { "enganchados" } else { "no disponibles" });
    drop(c);
    unsafe {
        let _ = DestroyWindow(v);
    }
}
