//! De dónde salen las imágenes: los dibujos del programa van dentro del .exe, y las carátulas las da la biblioteca (desde otros hilos).
use datos::rutas;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use union_echoplex::imagenes::Imagen;
use union_echoplex::{Nucleo, Portada};

/// Las que ya se sabe que no tienen carátula, y si hay alguna nueva desde la última vez que se miró.
#[derive(Default)]
pub struct Sin {
    pub claves: HashSet<String>,
    pub nuevas: bool,
}

macro_rules! dibujos { ($($n:literal),*) => { fn dibujo(k: &str) -> Option<&'static [u8]> { $(if k.ends_with(concat!("/", $n)) { return Some(include_bytes!(concat!("../../../Assets/", $n))); })* None } } }
dibujos!("echoplex-logo.png", "echoplex-logo-light.png", "echoplex.png", "note.png", "reyes-mark.png");

pub fn que(k: &str) -> Option<(Portada, u32)> {
    let (tipo, resto) = (k.chars().next()?, k.get(1..)?);
    let (px, ruta) = resto.split_once(':')?;
    let px = px.parse().ok()?;
    Some((match tipo { 's' => Portada::Cancion(ruta.into()), 'f' => Portada::Carpeta(ruta.into()), 'p' => Portada::Lista(ruta.into()), _ => return None }, px))
}
/// Lo mismo sin el tamaño.
pub fn sin_medida(k: &str) -> String {
    k.split_once(':').map_or(k.into(), |(a, b)| format!("{}:{b}", &a[..1]))
}

pub fn bytes(n: Arc<Nucleo>, sin: Arc<Mutex<Sin>>, avisa: impl Fn() + Send + Sync + 'static) -> motor::ventana::Bytes {
    Arc::new(move |k: &str| {
        if let Some(b) = dibujo(k) {
            return Some(b.into());
        }
        if let Some(k) = k.strip_prefix('b') {
            let (que, _) = que(k)?;
            return n.imagen(&que, 160).map(|i| a_bmp(&difumina(&i)));
        }
        let (que, px) = que(k)?;
        match n.imagen(&que, px) {
            Some(i) => Some(a_bmp(&i)),
            None => {
                let mut s = sin.lock().unwrap();
                if s.claves.insert(sin_medida(k)) && !std::mem::replace(&mut s.nuevas, true) {
                    drop(s);
                    avisa();
                }
                None
            }
        }
    })
}

/// La portada muy borrosa, para el fondo de la vista completa: 96 × 96, con el borde estirado para que no se aclare en las esquinas.
fn difumina(i: &Imagen) -> Imagen {
    const N: usize = 96;
    const BORDE: usize = 16;
    const LADO: usize = N + BORDE * 2;
    // el radio 14 de WPF es una campana de desviación 14 / 3
    let peso: Vec<f32> = (-14i32..=14).map(|x| (-(x * x) as f32 / (2.0 * (14.0f32 / 3.0).powi(2))).exp()).collect();
    let suma: f32 = peso.iter().sum();
    let (w, h) = (i.ancho as usize, i.alto as usize);
    let mut v = vec![0f32; LADO * LADO * 3];
    for y in 0..LADO {
        for x in 0..LADO {
            let p = (y * h / LADO * w + x * w / LADO) * 3;
            for c in 0..3 { v[(y * LADO + x) * 3 + c] = i.pixeles[p + c] as f32 }
        }
    }
    // primero a lo ancho y luego a lo alto
    for paso in [3, LADO * 3] {
        let mut s = vec![0f32; v.len()];
        for y in 0..LADO {
            for x in 0..LADO {
                let (aqui, k) = ((y * LADO + x) * 3, if paso == 3 { x } else { y } as i32);
                for (d, q) in (-14i32..=14).zip(&peso) {
                    let otro = (aqui as i64 + ((k + d).clamp(0, LADO as i32 - 1) - k) as i64 * paso as i64) as usize;
                    for c in 0..3 { s[aqui + c] += v[otro + c] * q / suma }
                }
            }
        }
        v = s;
    }
    let pixeles: Vec<u8> = (0..N * N).flat_map(|k| { let p = ((k / N + BORDE) * LADO + k % N + BORDE) * 3; [v[p], v[p + 1], v[p + 2]] }).map(|x| (x + 0.5) as u8).collect();
    Imagen { ancho: N as u32, alto: N as u32, pixeles }
}

/// Un BMP: ya está abierta y encogida, no hay que volver a comprimirla.
fn a_bmp(i: &Imagen) -> Arc<[u8]> {
    let (w, h) = (i.ancho as usize, i.alto as usize);
    let fila = (w * 3).next_multiple_of(4);
    let mut v = Vec::with_capacity(54 + fila * h);
    v.extend(b"BM");
    v.extend(((54 + fila * h) as u32).to_le_bytes());
    v.extend([0; 4]);
    for x in [54u32, 40, i.ancho] {
        v.extend(x.to_le_bytes());
    }
    v.extend((-(i.alto as i32)).to_le_bytes());
    v.extend([1, 0, 24, 0]);
    v.extend([0; 24]);
    for y in 0..h {
        v.extend(&i.pixeles[y * w * 3..(y + 1) * w * 3]);
        v.resize(54 + fila * (y + 1), 0);
    }
    v.into()
}

/// Los tres colores de una carátula, para las luces del fondo.
pub fn colores(n: &Nucleo, k: &str) -> Option<[u32; 3]> {
    let (que, _) = que(k)?;
    let i = n.imagen(&que, 96)?;
    let mut v = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32 {
        for x in 0..32 {
            let p = ((y * i.alto as usize / 32) * i.ancho as usize + x * i.ancho as usize / 32) * 3;
            v.extend_from_slice(&i.pixeles[p..p + 3]);
            v.push(255);
        }
    }
    Some(datos::paleta::extraer(&v))
}

pub fn nombre(ruta: &str) -> &str {
    rutas::nombre(ruta)
}
