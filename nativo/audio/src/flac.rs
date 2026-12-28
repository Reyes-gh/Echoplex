//! El decodificador FLAC de Windows rechaza archivos con bloques de metadatos enormes (portadas incrustadas de varios MB).
//! Esto da un flujo con la cabecera sin esos bloques y el audio intacto, sin tocar el archivo. Al decodificador propio
//! también le conviene: así no carga la portada en memoria.

use crate::origen::{leer_todo, Corte, Flujo};
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Arc;

const PORTADA: u8 = 6;
const BLOQUE_MAX: usize = 256 * 1024;

/// El flujo saneado, o el mismo (vuelto al principio) si no necesita cambios o no se entiende.
pub fn sanear(mut flujo: Box<dyn Flujo>) -> io::Result<Box<dyn Flujo>> {
    let cabecera = leer_cabecera(flujo.as_mut())?;
    match cabecera {
        Some(cabeza) => {
            let inicio = flujo.stream_position()?;
            let resto = flujo.largo().saturating_sub(inicio);
            Ok(Box::new(Concatenado { largo: cabeza.len() as u64 + resto, cabeza, flujo, inicio, pos: 0, colocado: true }))
        }
        None => {
            flujo.seek(SeekFrom::Start(0))?;
            Ok(flujo)
        }
    }
}

/// La cabecera nueva, con el flujo al principio del audio; None si no hace falta.
fn leer_cabecera(f: &mut dyn Flujo) -> io::Result<Option<Vec<u8>>> {
    let mut magia = [0u8; 4];
    if leer_todo(f, &mut magia)? != 4 || &magia != b"fLaC" {
        return Ok(None);
    }
    let mut salida = magia.to_vec();
    let mut ultimo_en = None;
    let mut primero = None;
    let mut cambiada = false;
    loop {
        let mut h = [0u8; 4];
        if leer_todo(f, &mut h)? != 4 {
            return Ok(None);
        }
        let (ultimo, tipo) = (h[0] & 0x80 != 0, h[0] & 0x7F);
        let largo = u32::from_be_bytes([0, h[1], h[2], h[3]]) as usize;
        if tipo == PORTADA || (tipo != 0 && largo > BLOQUE_MAX) {
            f.seek(SeekFrom::Current(largo as i64))?;
            cambiada = true;
        } else {
            ultimo_en = Some(salida.len());
            primero.get_or_insert(tipo);
            salida.extend_from_slice(&[tipo, h[1], h[2], h[3]]);
            let desde = salida.len();
            salida.resize(desde + largo, 0);
            if leer_todo(f, &mut salida[desde..])? != largo {
                return Ok(None);
            }
        }
        if ultimo {
            break;
        }
    }
    let (Some(ultimo), Some(0), true) = (ultimo_en, primero, cambiada) else {
        return Ok(None);
    };
    salida[ultimo] |= 0x80;
    Ok(Some(salida))
}

/// Cabecera en memoria + resto del flujo desde un punto.
struct Concatenado {
    cabeza: Vec<u8>,
    flujo: Box<dyn Flujo>,
    inicio: u64,
    largo: u64,
    pos: u64,
    /// ¿El flujo ya está en el byte que toca? (ahorra un salto por lectura)
    colocado: bool,
}

impl Read for Concatenado {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let cabeza = self.cabeza.len() as u64;
        if self.pos < cabeza {
            let resto = &self.cabeza[self.pos as usize..];
            let n = resto.len().min(buf.len());
            buf[..n].copy_from_slice(&resto[..n]);
            self.pos += n as u64;
            return Ok(n);
        }
        if !self.colocado {
            self.flujo.seek(SeekFrom::Start(self.inicio + self.pos - cabeza))?;
            self.colocado = true;
        }
        let n = self.flujo.read(buf)?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Concatenado {
    fn seek(&mut self, a: SeekFrom) -> io::Result<u64> {
        let nueva = match a {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::Current(d) => self.pos as i64 + d,
            SeekFrom::End(d) => self.largo as i64 + d,
        }
        .clamp(0, self.largo as i64) as u64;
        // leyendo la cabecera el flujo sigue en el principio del audio, así que ahí también vale
        if nueva != self.pos {
            self.colocado = false;
        }
        self.pos = nueva;
        Ok(nueva)
    }
}

impl Flujo for Concatenado {
    fn largo(&self) -> u64 {
        self.largo
    }
    fn corte(&self) -> Option<Arc<dyn Corte>> {
        self.flujo.corte()
    }
}
