//! WAV: lo que hay dentro ya es PCM; se lee tal cual, a trozos.

use super::{Error, Lector};
use crate::formato::Formato;
use crate::origen::{leer_todo, Flujo};
use std::io::{Seek, SeekFrom};

const TROZO: usize = 32 * 1024;

pub(super) struct Wav {
    flujo: Box<dyn Flujo>,
    /// Cómo están las muestras en el archivo (los WAV de 64 bits flotantes se entregan en 32).
    ancho: usize,
    formato: Formato,
    datos: u64,
    largo: u64,
    leido: u64,
    pos: u64,
    buf: Vec<u8>,
    hay: usize,
    usado: usize,
}

fn malo(m: &str) -> Error {
    Error::Ilegible(m.into())
}

impl Wav {
    pub fn nuevo(mut f: Box<dyn Flujo>) -> Result<Self, Error> {
        let io = |_| malo("no se pudo leer el WAV");
        let total = f.largo();
        let mut en = 12u64;
        let mut fmt: Option<(u16, u16, u32, u16, u16)> = None;
        loop {
            f.seek(SeekFrom::Start(en)).map_err(io)?;
            let mut h = [0u8; 8];
            if leer_todo(f.as_mut(), &mut h).map_err(io)? < 8 {
                return Err(malo("WAV sin audio"));
            }
            let largo = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as u64;
            en += 8;
            match &h[..4] {
                b"fmt " => {
                    let mut b = [0u8; 40];
                    let n = leer_todo(f.as_mut(), &mut b[..(largo as usize).min(40)]).map_err(io)?;
                    if n < 16 {
                        return Err(malo("WAV con la cabecera cortada"));
                    }
                    let u16_en = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
                    let mut etiqueta = u16_en(0);
                    if etiqueta == 0xFFFE && n >= 26 {
                        etiqueta = u16_en(24); // el formato de verdad, en los primeros bytes de su GUID
                    }
                    fmt = Some((etiqueta, u16_en(2), u32::from_le_bytes([b[4], b[5], b[6], b[7]]), u16_en(12), u16_en(14)));
                }
                b"data" => {
                    let Some((etiqueta, canales, hz, bloque, bits)) = fmt else { return Err(malo("WAV sin formato")) };
                    let flotante = match (etiqueta, bits) {
                        (1, 8 | 16 | 24 | 32) => false,
                        (3, 32 | 64) => true,
                        _ => return Err(malo("WAV comprimido")),
                    };
                    if canales == 0 || canales > 32 || hz == 0 || bloque as usize != canales as usize * bits as usize / 8 {
                        return Err(malo("WAV con la cabecera dañada"));
                    }
                    // grabaciones cortadas o de más de 4 GB: el tamaño anunciado no vale; manda el del archivo
                    let queda = total.saturating_sub(en);
                    let datos = if largo == 0 || largo == u32::MAX as u64 || largo > queda { queda } else { largo };
                    let datos = datos - datos % bloque as u64;
                    let ancho = bits as usize / 8;
                    let formato = Formato { hz, canales, bits: bits.min(32), flotante };
                    return Ok(Self {
                        largo: datos / ancho as u64 * (formato.bits as u64 / 8),
                        flujo: f,
                        ancho,
                        formato,
                        datos: en,
                        leido: 0,
                        pos: 0,
                        buf: Vec::new(),
                        hay: 0,
                        usado: 0,
                    });
                }
                _ => {}
            }
            en += largo + (largo & 1);
        }
    }

    /// Bytes de PCM entregado a bytes del archivo.
    fn en_archivo(&self, pcm: u64) -> u64 {
        pcm / (self.formato.bits as u64 / 8) * self.ancho as u64
    }
}

impl Lector for Wav {
    fn formato(&self) -> Formato {
        self.formato
    }
    fn largo(&self) -> u64 {
        self.largo
    }
    fn posicion(&self) -> u64 {
        self.pos
    }
    fn rellenar(&mut self) -> Result<&[u8], Error> {
        if self.usado >= self.hay {
            let trama = self.ancho * self.formato.canales as usize;
            let quedan = self.en_archivo(self.largo) - self.leido;
            let n = quedan.min((TROZO / trama).max(1) as u64 * trama as u64) as usize;
            if self.buf.len() < n {
                self.buf.resize(n, 0);
            }
            let n = match leer_todo(self.flujo.as_mut(), &mut self.buf[..n]) {
                Ok(n) => n / trama * trama,
                Err(_) if self.cortado() => return Err(Error::Cortado),
                Err(e) => return Err(Error::Ilegible(e.to_string())),
            };
            self.leido += n as u64;
            self.usado = 0;
            self.hay = n;
            if self.ancho == 8 {
                for i in 0..n / 8 {
                    let mut b = [0u8; 8];
                    b.copy_from_slice(&self.buf[i * 8..i * 8 + 8]);
                    let v = f64::from_le_bytes(b) as f32;
                    self.buf[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
                self.hay = n / 2;
            }
        }
        Ok(&self.buf[self.usado..self.hay])
    }
    fn consumir(&mut self, n: usize) {
        let n = n.min(self.hay - self.usado);
        self.usado += n;
        self.pos += n as u64;
    }
    fn saltar(&mut self, trama: u64) -> Result<bool, Error> {
        let pcm = (trama * self.formato.trama() as u64).min(self.largo);
        let en = self.en_archivo(pcm);
        self.flujo.seek(SeekFrom::Start(self.datos + en)).map_err(|e| Error::Ilegible(e.to_string()))?;
        (self.leido, self.pos, self.hay, self.usado) = (en, pcm, 0, 0);
        Ok(true)
    }
    fn cortado(&self) -> bool {
        self.flujo.corte().is_some_and(|c| c.roto())
    }
}
