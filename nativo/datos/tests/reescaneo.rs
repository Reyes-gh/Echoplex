//! Lo que no se puede comparar con el C# archivo a archivo: volver a mirar el disco, las carpetas en línea y la cola de etiquetas.

use datos::biblioteca::{Biblioteca, Carga, NINGUNA, montar};
use datos::cancion::marca;
use datos::cola::{Cola, Toca};
use datos::en_linea::{EnLinea, Origen, SinLinea};
use datos::meta::{CacheEtiquetas, Meta};
use datos::{escaneo, portadas};
use std::io;
use std::path::PathBuf;

fn carpeta(nombre: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(nombre);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn poner(d: &std::path::Path, ruta: &str, bytes: &[u8]) {
    let f = d.join(ruta);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, bytes).unwrap();
}

fn cargar(raices: &[String], antes: Option<&Biblioteca>, cache: &CacheEtiquetas, linea: &dyn EnLinea, titulo: &str) -> Carga {
    let r = escaneo::recorrer(raices, linea, &mut |_| true).unwrap();
    montar(r, antes, cache, linea, &mut |_| Some(meta(titulo)))
}

fn nueva(c: Carga) -> (Biblioteca, Vec<u32>) {
    match c {
        Carga::Nueva { biblioteca, ahora } => (*biblioteca, ahora),
        Carga::Igual { .. } => panic!("tenía que haber cambiado"),
    }
}

fn meta(titulo: &str) -> Meta {
    Meta { titulo: Some(titulo.into()), artista: Some("Alguien".into()), album: Some("Disco".into()), ms: 60_000, version: 3, ..Default::default() }
}

#[test]
fn cambios_en_el_disco() {
    let d = carpeta("disco");
    for n in ["A/1.mp3", "A/2.mp3", "A/10.mp3", "B/x.flac"] {
        poner(&d, n, b"");
    }
    let raices = [d.to_string_lossy().into_owned()];
    let cache = CacheEtiquetas::nueva(&d.join("m.json").to_string_lossy());
    let (mut b, _) = nueva(cargar(&raices, None, &cache, &SinLinea, "no se lee al abrir"));
    assert_eq!((0..4).map(|i| b.titulo(i).to_owned()).collect::<Vec<_>>(), ["1", "2", "10", "x"]);

    // se leen todas por la cola, primero las de la página abierta
    let mut cola = Cola::default();
    cola.primero([3]);
    let mut leidas = Vec::new();
    while let Toca::Leer(i) = cola.siguiente(&b) {
        let m = meta(&format!("t{i}"));
        let c = b.cancion(i);
        cache.poner(&b.ruta(i), c.tam, c.modificada, m.clone());
        cola.leida(&mut b, i, Some(&m));
        leidas.push(i);
        assert!(leidas.len() <= 4);
    }
    assert_eq!(leidas, [3, 0, 1, 2]);
    b.aplicar_favoritas([b.ruta(2).to_uppercase().as_str()]);
    assert!(matches!(cargar(&raices, Some(&b), &cache, &SinLinea, "?"), Carga::Igual { .. }));

    // una menos, una editada con otro programa, una que llega y una carpeta que se va
    std::fs::remove_file(d.join("A/1.mp3")).unwrap();
    std::fs::remove_dir_all(d.join("B")).unwrap();
    poner(&d, "A/2.mp3", b"otra cosa");
    poner(&d, "A/3.mp3", b"");
    let (n, ahora) = nueva(cargar(&raices, Some(&b), &cache, &SinLinea, "leída ya"));
    assert_eq!((0..n.len() as u32).map(|i| n.titulo(i).to_owned()).collect::<Vec<_>>(), ["leída ya", "leída ya", "t2"]);
    assert_eq!(ahora, [NINGUNA, 0, 2, NINGUNA]);
    assert!(n.cancion(2).es(marca::FAVORITA) && !n.cancion(0).es(marca::FAVORITA));
    assert_eq!(n.buscar(&d.join(r"a\10.MP3").to_string_lossy()), Some(2));

    // el disco entero desconectado: sin canciones, y al volver, las mismas
    let otra = [d.join("no").to_string_lossy().into_owned()];
    let (v, ahora) = nueva(cargar(&otra, Some(&n), &cache, &SinLinea, "?"));
    assert!(v.is_empty() && v.presentes().is_empty() && ahora.iter().all(|x| *x == NINGUNA));
    let (n, _) = nueva(cargar(&raices, Some(&v), &cache, &SinLinea, "?"));
    assert_eq!(n.titulo(2), "t2");
}

#[test]
fn se_puede_cancelar() {
    let d = carpeta("cancelar");
    poner(&d, "a/1.mp3", b"");
    assert!(escaneo::recorrer(&[d.to_string_lossy().into_owned()], &SinLinea, &mut |_| false).is_none());
}

/// Una nube de mentira con dos canciones y una carátula.
struct Nube {
    conectada: bool,
}
const RAIZ: &str = r"D:\datos\online\n1";

impl EnLinea for Nube {
    fn es(&self, r: &str) -> bool {
        r.starts_with(RAIZ)
    }
    fn es_raiz(&self, r: &str) -> bool {
        r == RAIZ
    }
    fn nombre_raiz(&self, _: &str) -> Option<String> {
        Some("Mi nube".into())
    }
    fn conectada(&self, _: &str) -> bool {
        self.conectada
    }
    fn audios(&self, _: &str) -> Vec<String> {
        if self.conectada { vec![format!(r"{RAIZ}\Disco\02 - Dos.mp3"), format!(r"{RAIZ}\Disco\01 - Uno.mp3")] } else { Vec::new() }
    }
    fn imagenes(&self, c: &str) -> Vec<String> {
        if c.ends_with("Disco") { vec![format!(r"{RAIZ}\Disco\cover.jpg")] } else { Vec::new() }
    }
    fn subcarpetas(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
    fn letra(&self, _: &str) -> Option<String> {
        None
    }
    fn leer_todo(&self, r: &str) -> Option<Vec<u8>> {
        r.ends_with(".jpg").then(|| vec![1, 2, 3])
    }
    fn abrir(&self, _: &str) -> io::Result<Box<dyn Origen>> {
        let mut v = vec![0u8; 40 + 417 * 4];
        v[..10].copy_from_slice(b"ID3\x03\0\0\0\0\0\x1e");
        v[10..30].copy_from_slice(b"TIT2\0\0\0\x0a\0\0\0Desde red");
        for t in v[40..].chunks_mut(417) {
            t[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0]);
        }
        Ok(Box::new(io::Cursor::new(v)))
    }
    fn url(&self, r: &str) -> Option<String> {
        Some(format!("https://ejemplo.test/{}", datos::rutas::nombre(r)))
    }
}

#[test]
fn en_linea() {
    let raices = [RAIZ.to_owned()];
    let cache = CacheEtiquetas::nueva(&carpeta("linea").join("m.json").to_string_lossy());
    let nube = Nube { conectada: true };
    let (mut b, _) = nueva(cargar(&raices, None, &cache, &nube, "?"));
    assert_eq!(b.len(), 2);
    assert_eq!((b.titulo(0), b.cancion(0).pista, b.nombre_visible(b.presentes()[0]).as_str()), ("Uno", 1, "Mi nube"));
    assert!(b.cancion(0).es(marca::EN_LINEA));
    let m = datos::etiquetas::de_ruta(&b.ruta(0), &nube).unwrap();
    b.aplicar(0, &m);
    assert_eq!(b.titulo(0), "Desde red");
    let dir = b.ruta_carpeta(b.cancion(0).carpeta);
    let p = portadas::Portadas::default().archivo(&dir, &nube).unwrap();
    assert_eq!(portadas::bytes(&b, &portadas::Candidata::Archivo(p), &nube), Some(vec![1, 2, 3]));
    let lista = datos::listas::a_m3u(&b, &[0, 1], &nube);
    assert!(lista.contains("\r\nhttps://ejemplo.test/01 - Uno.mp3\r\n"));
    assert_eq!(datos::listas::de_m3u(&b, r"D:\x\l.m3u8", lista.as_bytes(), &nube), (vec![0, 1], 0));

    // desconectada sigue en el árbol, sin canciones
    let (b, _) = nueva(cargar(&raices, Some(&b), &cache, &Nube { conectada: false }, "?"));
    assert!(b.is_empty() && b.presentes().len() == 1);
}
