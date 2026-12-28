//! Las animaciones de las transiciones como datos (sin pintar): quien las usa aplica `valor(t)` a sus capas. El orden
//! de las transformaciones es escala, giro y traslación, alrededor del centro. Desenfoque en radio de WPF (ver `sigma`).
use crate::curvas::Curva::{self, *};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Estilo {
    Difusa,
    Vortice,
    Estallido,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Propiedad {
    Opacidad,
    Desenfoque,
    EscalaX,
    EscalaY,
    Angulo,
    X,
    Y,
}
use Propiedad::*;

#[derive(Clone, Copy, Debug)]
pub struct Anim {
    pub propiedad: Propiedad,
    pub de: f64,
    pub a: f64,
    pub retraso_ms: f64,
    pub duracion_ms: f64,
    pub curva: Curva,
}

impl Anim {
    /// El valor a los t ms de empezar (antes del retraso, el de partida).
    pub fn valor(&self, t: f64) -> f64 {
        self.de + (self.a - self.de) * self.curva.en((t - self.retraso_ms) / self.duracion_ms)
    }

    pub fn fin(&self) -> f64 {
        self.retraso_ms + self.duracion_ms
    }
}

fn anim(propiedad: Propiedad, de: f64, a: f64, retraso_ms: f64, duracion_ms: f64, curva: Curva) -> Anim {
    Anim { propiedad, de, a, retraso_ms, duracion_ms, curva }
}

struct Azar(u64);

impl Azar {
    fn sig(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Al azar, nunca el mismo dos veces seguidas.
pub fn estilo_siguiente(anterior: Estilo, semilla: u64) -> Estilo {
    let v: Vec<_> = [Estilo::Difusa, Estilo::Vortice, Estilo::Estallido].into_iter().filter(|&e| e != anterior).collect();
    v[(Azar(semilla).sig() * 2.0) as usize]
}

/// Uno de los 7×5 trozos: su columna y fila, y sus animaciones.
#[derive(Clone, Debug)]
pub struct Trozo {
    pub columna: u32,
    pub fila: u32,
    pub anims: [Anim; 6],
}

pub const COLUMNAS: u32 = 7;
pub const FILAS: u32 = 5;

#[derive(Clone, Debug)]
pub struct Transicion {
    /// La captura de la página vieja (en el estallido, el desenfoque de la capa de trozos).
    pub salida: Vec<Anim>,
    /// La página nueva.
    pub entrada: Vec<Anim>,
    /// Solo en el estallido.
    pub trozos: Vec<Trozo>,
}

/// La transición entre páginas sobre una zona de ancho×alto. `None` = sin página vieja (entrada corta).
pub fn transicion(estilo: Option<Estilo>, semilla: u64, ancho: f64, alto: f64) -> Transicion {
    let mut r = Azar(semilla);
    let angulo = r.sig() * std::f64::consts::TAU;
    let alcance = 14.0 + r.sig() * 14.0;
    let (dx, dy) = (angulo.cos() * alcance, angulo.sin() * alcance * 0.7);
    let difuso = 26.0 + r.sig() * 14.0;
    let giro = if r.sig() < 0.5 { -1.0 } else { 1.0 } * (9.0 + r.sig() * 9.0);
    let mut salida = Vec::new();
    let mut trozos = Vec::new();
    match estilo {
        Some(Estilo::Difusa) => {
            let crece = 1.035 + r.sig() * 0.03;
            for (p, de, a) in [(Opacidad, 1.0, 0.0), (Desenfoque, 0.0, difuso), (EscalaX, 1.0, crece), (EscalaY, 1.0, crece), (Angulo, 0.0, (r.sig() - 0.5) * 1.6), (X, 0.0, dx), (Y, 0.0, dy)] {
                salida.push(anim(p, de, a, 0.0, 440.0, SenoSalida));
            }
        }
        Some(Estilo::Vortice) => {
            for (p, de, a) in [(Opacidad, 1.0, 0.0), (Desenfoque, 0.0, difuso), (EscalaX, 1.0, 0.58), (EscalaY, 1.0, 0.58), (Angulo, 0.0, giro)] {
                salida.push(anim(p, de, a, 0.0, 520.0, CubicaEntrada));
            }
        }
        Some(Estilo::Estallido) => {
            let (tw, th) = (ancho / COLUMNAS as f64, alto / FILAS as f64);
            let origen = (ancho * (0.3 + r.sig() * 0.4), alto * (0.25 + r.sig() * 0.4));
            let mut largo = 0f64;
            for fila in 0..FILAS {
                for columna in 0..COLUMNAS {
                    let (mut x, mut y) = ((columna as f64 + 0.5) * tw - origen.0, (fila as f64 + 0.5) * th - origen.1);
                    let lejos = x.hypot(y);
                    if lejos < 1.0 {
                        (x, y) = (0.0, -1.0);
                    }
                    let n = x.hypot(y);
                    let (x, y) = (x / n + (r.sig() - 0.5) * 0.7, y / n + (r.sig() - 0.5) * 0.7);
                    let dist = 90.0 + r.sig() * 230.0;
                    let ret = lejos / ancho.max(alto) * 140.0 + r.sig() * 50.0;
                    let t = 560.0 + r.sig() * 220.0;
                    largo = largo.max(ret + t);
                    let gira = (r.sig() - 0.5) * 90.0;
                    let encoge = 0.45 + r.sig() * 0.35;
                    let a = |p, de, a, c| anim(p, de, a, ret, t, c);
                    let anims = [a(X, 0.0, x * dist, CubicaSalida), a(Y, 0.0, y * dist + 60.0, CubicaSalida), a(Angulo, 0.0, gira, CubicaSalida), a(EscalaX, 1.0, encoge, CubicaSalida), a(EscalaY, 1.0, encoge, CubicaSalida), a(Opacidad, 1.0, 0.0, CubicaEntrada)];
                    trozos.push(Trozo { columna, fila, anims });
                }
            }
            salida.push(anim(Desenfoque, 0.0, 10.0, 0.0, largo, CubicaEntrada));
        }
        None => {}
    }

    let cruce = estilo.is_some();
    let (de_x, de_y, escala, gira) = match estilo {
        None => (0.0, 12.0, 1.0, 0.0),
        Some(Estilo::Vortice) => (0.0, 0.0, 1.1, -giro * 0.35),
        Some(Estilo::Estallido) => (0.0, 46.0, 0.93, 0.0),
        Some(Estilo::Difusa) => (-dx * 0.6, -dy * 0.6 + 8.0, 0.965, 0.0),
    };
    let borroso = if cruce { difuso * 0.85 } else { 8.0 };
    let dura = if cruce { 620.0 } else { 300.0 };
    let ret = match estilo {
        None => 0.0,
        Some(Estilo::Estallido) => 120.0,
        _ => 50.0,
    };
    let asienta = if estilo == Some(Estilo::Estallido) { Atras(0.3) } else { ExpoSalida };
    let entrada = vec![
        anim(Opacidad, 0.0, 1.0, ret, if cruce { 460.0 } else { 260.0 }, SenoSalida),
        anim(Desenfoque, borroso, 0.0, ret, if cruce { 680.0 } else { dura }, if cruce { CubicaSalida } else { ExpoSalida }),
        anim(EscalaX, escala, 1.0, ret, dura, asienta),
        anim(EscalaY, escala, 1.0, ret, dura, asienta),
        anim(Angulo, gira, 0.0, ret, dura, ExpoSalida),
        anim(X, de_x, 0.0, ret, dura, ExpoSalida),
        anim(Y, de_y, 0.0, ret, dura, asienta),
    ];
    Transicion { salida, entrada, trozos }
}

/// El destello de la portada de cabecera (1100 ms): la opacidad en dos tramos (usar el primero hasta su fin y luego el
/// segundo) y la escala. La portada va desenfocada (radio 45) en un cuadro de 512 con ella de 320 en el centro.
pub fn resplandor() -> [Anim; 4] {
    [
        anim(Opacidad, 0.0, 0.55, 0.0, 198.0, CubicaSalida),
        anim(Opacidad, 0.55, 0.0, 198.0, 902.0, SenoSalida),
        anim(EscalaX, 0.4, 3.4, 0.0, 1100.0, ExpoSalida),
        anim(EscalaY, 0.4, 3.4, 0.0, 1100.0, ExpoSalida),
    ]
}

/// La portada de la barra al cambiar de canción: la vuelta de carta (portada) y el anillo de luz (opacidad y escala).
pub fn volteo() -> ([Anim; 1], [Anim; 3]) {
    (
        [anim(EscalaX, 0.0, 1.0, 0.0, 520.0, Atras(0.45))],
        [anim(Opacidad, 0.9, 0.0, 0.0, 800.0, CubicaSalida), anim(EscalaX, 1.0, 1.7, 0.0, 800.0, CubicaSalida), anim(EscalaY, 1.0, 1.7, 0.0, 800.0, CubicaSalida)],
    )
}
