//! Cuánto tarda y ocupa cargar la biblioteca de ECHOPLEX_DATA. Lo mismo que `oro.exe medir` con el C#.

use datos::ajustes::Ajustes;
use datos::en_linea::SinLinea;
use datos::meta::CacheEtiquetas;
use datos::usuario::DatosUsuario;
use datos::{biblioteca, busqueda, catalogo, escaneo, fechas::Fecha, paginas, rutas};
use std::time::Instant;

#[repr(C)]
#[derive(Default)]
struct Memoria {
    cb: u32,
    fallos: u32,
    pico: usize,
    ahora: usize,
    otros: [usize; 4],
    paginado: usize,
    pico_paginado: usize,
    privada: usize,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> isize;
    fn K32GetProcessMemoryInfo(p: isize, m: *mut Memoria, cb: u32) -> i32;
}

fn memoria() -> (f64, f64) {
    let mut m = Memoria { cb: size_of::<Memoria>() as u32, ..Default::default() };
    let cb = m.cb;
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, cb) };
    (m.privada as f64 / 1048576.0, m.pico as f64 / 1048576.0)
}

/// Las pruebas solo van con una copia de los datos: sin ella se leería la música de verdad de quien las lanza.
fn con_datos_de_prueba() -> bool {
    std::env::var("ECHOPLEX_DATA").is_ok_and(|d| std::path::Path::new(&d).join("settings.json").is_file())
}

fn main() {
    if !con_datos_de_prueba() {
        return eprintln!("falta ECHOPLEX_DATA con un settings.json");
    }
    let dir = datos::ajustes::carpeta_de_datos();
    let (a, _) = Ajustes::cargar(&dir);
    let (antes, _) = memoria();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let cache = CacheEtiquetas::nueva(&rutas::unir(&dir, "metadata.json"));
    let leer = &mut |p: &std::path::Path| datos::etiquetas::de_camino(p);
    let Some(r) = escaneo::recorrer(&a.music_roots, &SinLinea, &mut |_| true) else { return };
    let escaneo_ms = ms(t);
    let biblioteca::Carga::Nueva { biblioteca: b, .. } = biblioteca::montar(r, None, &cache, &SinLinea, leer) else { return };
    let cargar = ms(t);
    let (privada, pico) = memoria();
    let t = Instant::now();
    let Some(r) = escaneo::recorrer(&a.music_roots, &SinLinea, &mut |_| true) else { return };
    let igual = matches!(biblioteca::montar(r, Some(&b), &cache, &SinLinea, leer), biblioteca::Carga::Igual { .. });
    let otra = ms(t);
    let t = Instant::now();
    let (al, ar, ge) = (catalogo::albumes(&b), catalogo::artistas(&b), catalogo::generos(&b));
    let cat = ms(t);
    let t = Instant::now();
    let bu = busqueda::Buscador::nuevo(&b);
    let buscar = |q: &str| {
        let t = Instant::now();
        let r = bu.buscar(&b, &al, &ar, &[], &busqueda::Consulta::nueva(q), &|| true);
        std::hint::black_box(r);
        ms(t)
    };
    buscar("river cielo");
    let b1 = ms(t);
    let b2 = (0..10).map(|_| buscar("corazn")).fold(f64::MAX, f64::min);
    let todas: Vec<u32> = (0..b.len() as u32).collect();
    let t = Instant::now();
    paginas::arreglar(&b, &todas, "", Some((paginas::Columna::Titulo, false)));
    let ord = ms(t);
    let u = DatosUsuario::cargar(&dir);
    let t = Instant::now();
    paginas::inicio(&b, &u, &a, &al, Fecha::ahora());
    let ini = ms(t);
    println!(
        "Rust {} canciones · cargar {cargar:.1} ms (escaneo {escaneo_ms:.1}) · reescanear {otra:.1} ms (igual: {igual}) · catalogos {cat:.1} ms · buscar 1a {b1:.1} ms, otra {b2:.1} ms · ordenar {ord:.1} ms · Inicio {ini:.1} ms · datos vivos {:.1} MB · buscador {:.1} MB · privada +{:.1} MB (total {privada:.1}) · pico {pico:.1} MB",
        b.len(), b.bytes() as f64 / 1048576.0, bu.bytes() as f64 / 1048576.0, privada - antes,
    );
    std::hint::black_box((&ge, &b));
}
