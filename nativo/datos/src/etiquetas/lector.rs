//! Lectura por trozos: una ventana de 16 KB que se mueve, para que mirar cuarenta campos seguidos sea una sola petición al
//! disco (o a la nube) y saltarse una carátula no la lea.

use super::{Fallo, Sale};
use crate::en_linea::Origen;
use std::io::{self, Read, SeekFrom};

const VENTANA: usize = 16 * 1024;

pub struct Lector<'a> {
    origen: &'a mut dyn Origen,
    pub largo: u64,
    ventana: Vec<u8>,
    ini: u64,
    pub tecnica: super::Tecnica,
}

impl<'a> Lector<'a> {
    pub fn nuevo(origen: &'a mut dyn Origen) -> io::Result<Self> {
        let largo = origen.seek(SeekFrom::End(0))?;
        Ok(Self { origen, largo, ventana: Vec::new(), ini: 0, tecnica: Default::default() })
    }

    /// Hasta `n` bytes desde `pos`: menos si el archivo se acaba antes.
    pub fn ver(&mut self, pos: u64, n: usize) -> Sale<&[u8]> {
        let n = n.min(self.largo.saturating_sub(pos).min(usize::MAX as u64) as usize);
        let dentro = pos >= self.ini && pos + n as u64 <= self.ini + self.ventana.len() as u64;
        if !dentro {
            let pide = n.max(VENTANA).min((self.largo.saturating_sub(pos)) as usize);
            self.ventana.clear();
            self.ini = pos;
            self.origen.seek(SeekFrom::Start(pos))?;
            // de poco en poco: un tamaño inventado no reserva memoria que no se vaya a llenar
            (&mut *self.origen).take(pide as u64).read_to_end(&mut self.ventana)?;
        }
        let a = (pos - self.ini) as usize;
        Ok(self.ventana.get(a..(a + n).min(self.ventana.len())).unwrap_or(&[]))
    }

    /// Justo `n` bytes; si no los hay, el archivo está cortado.
    pub fn justo(&mut self, pos: u64, n: usize) -> Sale<&[u8]> {
        let b = self.ver(pos, n)?;
        if b.len() == n { Ok(b) } else { Err(Fallo::Danado) }
    }

    pub fn copia(&mut self, pos: u64, n: usize) -> Sale<Vec<u8>> {
        let v = self.ver(pos, n)?.to_vec();
        // una carátula de 10 MB no se queda ocupando la ventana
        if self.ventana.capacity() > 16 * VENTANA {
            self.ventana = Vec::new();
        }
        Ok(v)
    }

    /// Dónde está `que`, desde `pos` hacia delante.
    pub fn buscar(&mut self, que: &[u8], mut pos: u64) -> Sale<Option<u64>> {
        while pos + que.len() as u64 <= self.largo {
            let b = self.ver(pos, VENTANA)?;
            if let Some(i) = b.windows(que.len()).position(|w| w == que) {
                return Ok(Some(pos + i as u64));
            }
            if b.len() < que.len() {
                break;
            }
            pos += (b.len() - que.len() + 1) as u64;
        }
        Ok(None)
    }

    /// Dónde está el último `que` del archivo.
    pub fn buscar_final(&mut self, que: &[u8]) -> Sale<Option<u64>> {
        let mut fin = self.largo;
        while fin >= que.len() as u64 {
            let pos = fin.saturating_sub(VENTANA as u64);
            let b = self.ver(pos, (fin - pos) as usize)?;
            if let Some(i) = b.windows(que.len()).rposition(|w| w == que) {
                return Ok(Some(pos + i as u64));
            }
            if pos == 0 {
                break;
            }
            fin = pos + que.len() as u64 - 1;
        }
        Ok(None)
    }
}

/// Un trozo de etiquetas: del archivo (se lee según se mira) o ya en memoria (si hubo que recomponerlo).
pub enum Zona<'l, 'a> {
    Archivo { l: &'l mut Lector<'a>, ini: u64, largo: usize },
    Memoria(Vec<u8>),
}

impl<'l, 'a> Zona<'l, 'a> {
    pub fn de_archivo(l: &'l mut Lector<'a>, ini: u64, largo: usize) -> Self {
        let largo = (largo as u64).min(l.largo.saturating_sub(ini)) as usize;
        Self::Archivo { l, ini, largo }
    }

    pub fn largo(&self) -> usize {
        match self {
            Self::Archivo { largo, .. } => *largo,
            Self::Memoria(v) => v.len(),
        }
    }

    pub fn ver(&mut self, pos: usize, n: usize) -> Sale<&[u8]> {
        let n = n.min(self.largo().saturating_sub(pos));
        match self {
            Self::Archivo { l, ini, .. } => l.ver(*ini + pos as u64, n),
            Self::Memoria(v) => Ok(v.get(pos..pos + n).unwrap_or(&[])),
        }
    }

    pub fn justo(&mut self, pos: usize, n: usize) -> Sale<&[u8]> {
        let b = self.ver(pos, n)?;
        if b.len() == n { Ok(b) } else { Err(Fallo::Danado) }
    }
}

/// Número con el byte alto delante; de menos de 4 bytes, los que haya.
pub fn alto(b: &[u8]) -> u32 {
    b.iter().take(4).fold(0, |a, x| a << 8 | *x as u32)
}

/// Número con el byte bajo delante.
pub fn bajo(b: &[u8]) -> u32 {
    b.iter().take(4).rev().fold(0, |a, x| a << 8 | *x as u32)
}

pub fn bajo64(b: &[u8]) -> u64 {
    b.iter().take(8).rev().fold(0, |a, x| a << 8 | *x as u64)
}

pub fn alto64(b: &[u8]) -> u64 {
    b.iter().take(8).fold(0, |a, x| a << 8 | *x as u64)
}

/// Milisegundos de esos segundos, con el mismo redondeo que `TimeSpan`.
pub fn en_ms(segundos: f64) -> Sale<i64> {
    Ok(en_ticks(segundos)? / 10_000)
}

/// Décimas de microsegundo. Un disparate (dividir entre cero) es un archivo dañado, como en C#.
pub fn en_ticks(segundos: f64) -> Sale<i64> {
    let t = segundos * 1e7;
    if t.is_finite() && t.abs() < 9.2e18 { Ok(t as i64) } else { Err(Fallo::Danado) }
}
