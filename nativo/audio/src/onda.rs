//! La forma de onda de una canción (el volumen medio, RMS, de 800 trozos seguidos) para la barra de progreso. El medio y no
//! el pico: en los discos muy comprimidos el pico está casi siempre arriba y saldría plana. Se guarda en `waveforms\`, 800
//! bytes por canción, con el mismo nombre y formato que la versión en C#.

use std::path::{Path, PathBuf};

pub const TROZOS: usize = 800;

pub struct Onda {
    sumas: Vec<f64>,
    cuentas: Vec<u32>,
    canales: usize,
    por_trozo: f64,
    trama: u64,
    trozo: usize,
    /// Trama en la que empieza el trozo siguiente (para no dividir en cada una).
    cambio: u64,
}

impl Onda {
    /// `duracion`: décimas de microsegundo, la que anuncia el archivo.
    pub fn nueva(hz: u32, canales: u16, duracion: i64) -> Self {
        let tramas = ((duracion as f64 / 1e7 * hz as f64) as i64).max(1);
        let mut o = Self {
            sumas: vec![0.0; TROZOS],
            cuentas: vec![0; TROZOS],
            canales: canales.max(1) as usize,
            por_trozo: tramas as f64 / TROZOS as f64,
            trama: 0,
            trozo: 0,
            cambio: 0,
        };
        o.cambio = o.fin_de(0);
        o
    }

    /// Primera trama que ya no es del trozo `t`: la primera con floor(trama / por_trozo) > t.
    fn fin_de(&self, t: usize) -> u64 {
        if t + 1 >= TROZOS {
            return u64::MAX;
        }
        let mut f = ((t + 1) as f64 * self.por_trozo) as u64;
        while (f as f64 / self.por_trozo) < (t + 1) as f64 {
            f += 1;
        }
        while f > 0 && ((f - 1) as f64 / self.por_trozo) >= (t + 1) as f64 {
            f -= 1;
        }
        f
    }

    pub fn anadir(&mut self, muestras: &[f32]) {
        for t in muestras.chunks_exact(self.canales) {
            while self.trama >= self.cambio {
                self.trozo += 1;
                self.cambio = self.fin_de(self.trozo);
            }
            // el cuadrado, en 32 bits y sumado en 64 (como en C#)
            let v = t.iter().fold(0f64, |a, m| a + (m * m) as f64);
            self.sumas[self.trozo] += v / self.canales as f64;
            self.cuentas[self.trozo] += 1;
            self.trama += 1;
        }
    }

    /// De 0 a 255, lo más fuerte de la canción arriba.
    pub fn acabar(&self) -> Vec<u8> {
        let rms: Vec<f32> =
            self.sumas.iter().zip(&self.cuentas).map(|(s, &n)| if n > 0 { (s / n as f64).sqrt() as f32 } else { 0.0 }).collect();
        let max = rms.iter().fold(0f32, |a, &b| a.max(b));
        let escala = |v: f32| if max > 0.0 { v / max } else { v };
        rms.iter().map(|&v| (escala(v) * 255.0).round_ties_even().clamp(0.0, 255.0) as u8).collect()
    }
}

/// Dónde se guarda la de este archivo (tamaño en bytes y fecha de modificación en ticks de .NET).
pub fn ruta(datos: &Path, archivo: &str, bytes: i64, ticks: i64) -> PathBuf {
    let h = sha1(format!("rms|{archivo}|{bytes}|{ticks}").as_bytes());
    let nombre: String = h[..12].iter().map(|b| format!("{b:02x}")).collect();
    datos.join("waveforms").join(nombre + ".bin")
}

/// La guardada, si ya se calculó.
pub fn leer(datos: &Path, archivo: &str, bytes: i64, ticks: i64) -> Option<Vec<u8>> {
    std::fs::read(ruta(datos, archivo, bytes, ticks)).ok().filter(|b| !b.is_empty())
}

pub fn guardar(datos: &Path, archivo: &str, bytes: i64, ticks: i64, onda: &[u8]) -> std::io::Result<()> {
    crate::rutas::escribir(&ruta(datos, archivo, bytes, ticks), onda)
}

#[doc(hidden)]
pub fn sha1(datos: &[u8]) -> [u8; 20] {
    let mut h = [0x67452301u32, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut m = datos.to_vec();
    m.push(0x80);
    m.resize((m.len() + 8).div_ceil(64) * 64 - 8, 0);
    m.extend_from_slice(&(datos.len() as u64 * 8).to_be_bytes());
    for bloque in m.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (w, b) in w.iter_mut().zip(bloque.chunks_exact(4)) {
            *w = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, w) in w.iter().enumerate() {
            let (f, k) = match i / 20 {
                0 => ((b & c) | (!b & d), 0x5A827999),
                1 => (b ^ c ^ d, 0x6ED9EBA1),
                2 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*w);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (h, v) in h.iter_mut().zip([a, b, c, d, e]) {
            *h = h.wrapping_add(v);
        }
    }
    let mut r = [0u8; 20];
    r.chunks_exact_mut(4).zip(h).for_each(|(r, h)| r.copy_from_slice(&h.to_be_bytes()));
    r
}

#[cfg(test)]
mod pruebas {
    #[test]
    fn sha1_de_la_norma() {
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(&super::sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&super::sha1(&[b'a'; 119])), "ee971065aaa017e0632a8ca6c77bb3bf8b1dfc56");
    }
}
