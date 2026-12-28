//! El formato del audio decodificado y cómo se cuenta su tiempo (igual que en C#, para que todo cuadre al milisegundo).

/// PCM intercalado: entero de 8, 16, 24 o 32 bits, o coma flotante de 32.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Formato {
    pub hz: u32,
    pub canales: u16,
    pub bits: u16,
    pub flotante: bool,
}

impl Formato {
    /// Bytes de una trama (una muestra de cada canal).
    pub fn trama(&self) -> usize {
        self.canales as usize * self.bits as usize / 8
    }

    pub fn bytes_por_segundo(&self) -> u64 {
        self.hz as u64 * self.trama() as u64
    }

    /// «24 bits / 96 kHz», para enseñarlo.
    pub fn texto(&self) -> String {
        let decimas = (self.hz as f64 / 100.0).round() as u32;
        if decimas % 10 == 0 {
            format!("{} bits / {} kHz", self.bits, decimas / 10)
        } else {
            format!("{} bits / {},{} kHz", self.bits, decimas / 10, decimas % 10)
        }
    }
}

/// PCM entero (o ya flotante) a coma flotante de −1 a 1, sin pérdida: 16 y 24 bits caben enteros. Convierte las muestras que
/// quepan en los dos lados y devuelve cuántas.
pub fn a_flotante(formato: &Formato, src: &[u8], dst: &mut [f32]) -> usize {
    let ancho = formato.bits as usize / 8;
    let n = dst.len().min(src.len() / ancho.max(1));
    let (src, dst) = (&src[..n * ancho], &mut dst[..n]);
    match (formato.flotante, formato.bits) {
        (true, _) => {
            for (d, s) in dst.iter_mut().zip(src.chunks_exact(4)) {
                *d = f32::from_le_bytes([s[0], s[1], s[2], s[3]]);
            }
        }
        (_, 8) => {
            for (d, s) in dst.iter_mut().zip(src) {
                *d = (*s as f32 - 128.0) / 128.0;
            }
        }
        (_, 16) => {
            for (d, s) in dst.iter_mut().zip(src.chunks_exact(2)) {
                *d = i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0;
            }
        }
        (_, 24) => {
            for (d, s) in dst.iter_mut().zip(src.chunks_exact(3)) {
                *d = (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8388608.0;
            }
        }
        _ => {
            for (d, s) in dst.iter_mut().zip(src.chunks_exact(4)) {
                *d = (i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64 / 2147483648.0) as f32;
            }
        }
    }
    n
}

/// Copia muestras enteras a un contenedor más ancho, alineadas a la izquierda y rellenas con ceros (no altera la señal).
pub fn ensanchar(ancho_src: usize, ancho_dst: usize, src: &[u8], dst: &mut [u8]) -> usize {
    let n = (src.len() / ancho_src).min(dst.len() / ancho_dst);
    if ancho_src == ancho_dst {
        dst[..n * ancho_dst].copy_from_slice(&src[..n * ancho_src]);
        return n;
    }
    let hueco = ancho_dst - ancho_src;
    for (d, s) in dst.chunks_exact_mut(ancho_dst).zip(src.chunks_exact(ancho_src)).take(n) {
        d[..hueco].fill(0);
        d[hueco..].copy_from_slice(s);
    }
    n
}
