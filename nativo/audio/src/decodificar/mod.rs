//! Decodificar una canción a PCM. FLAC, MP3 y WAV los sabe leer Echoplex; todo lo demás (AAC, ALAC, WMA, Opus…), Media
//! Foundation, el de Windows. Cuál va primero en cada formato lo decide [`abrir`]; el otro es el respaldo.

#[doc(hidden)]
pub mod mf;
mod propio;
mod wav;

use crate::formato::Formato;
use crate::origen::{abrir_flujo, Flujo, Freno, Origen};
use std::fmt;
use std::io::{Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// No se pudo abrir el archivo (no está, sin permiso…).
    Abrir(String),
    /// Ningún decodificador lo entiende, o está dañado.
    Ilegible(String),
    /// Lo que haría falta es Media Foundation, y este Windows no lo trae (ediciones N).
    SinMediaFoundation,
    /// Se cortó la lectura (la red, o porque ya no hacía falta).
    Cortado,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Abrir(m) | Error::Ilegible(m) => f.write_str(m),
            Error::SinMediaFoundation => {
                f.write_str("a este Windows le falta el Paquete de características multimedia, necesario para este formato")
            }
            Error::Cortado => f.write_str("se cortó la lectura"),
        }
    }
}

impl std::error::Error for Error {}

/// Una canción abierta. Da el PCM a trozos, sin copiarlo de más: `rellenar` enseña lo siguiente y `consumir` avanza.
pub trait Lector: Send {
    fn formato(&self) -> Formato;
    /// Lo que se anuncia que dura, en bytes de PCM (puede no ser exacto).
    fn largo(&self) -> u64;
    /// Por dónde va, en bytes de PCM.
    fn posicion(&self) -> u64;
    /// Lo siguiente ya decodificado (vacío: se acabó).
    fn rellenar(&mut self) -> Result<&[u8], Error>;
    fn consumir(&mut self, bytes: usize);
    /// Salto exacto a una trama, si este decodificador lo sabe hacer de fiar. `Ok(false)`: no; hay que decodificar hasta ahí.
    fn saltar(&mut self, _trama: u64) -> Result<bool, Error> {
        Ok(false)
    }
    /// Se cortó la conexión: ya no es de fiar aunque no haya dado error.
    fn cortado(&self) -> bool {
        false
    }

    /// Duración en décimas de microsegundo (como la cuenta C#).
    fn duracion(&self) -> i64 {
        (self.largo() as f64 / self.formato().bytes_por_segundo() as f64 * 1e7) as i64
    }
}

/// Para probar cómo va en un Windows N: como si Media Foundation no existiera.
#[doc(hidden)]
pub static SIN_WINDOWS: AtomicBool = AtomicBool::new(false);
/// Para comparar: todo con Media Foundation, como en C#.
#[doc(hidden)]
pub static SOLO_WINDOWS: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Clase {
    Flac,
    Mp3,
    Wav,
    Otra,
}

/// Qué es por sus primeros bytes, y dónde empieza de verdad (tras las etiquetas ID3v2, que pueden llevar una portada enorme).
fn reconocer(f: &mut dyn Flujo) -> std::io::Result<(Clase, u64)> {
    let mut b = [0u8; 12];
    let mut inicio = 0u64;
    for _ in 0..4 {
        f.seek(SeekFrom::Start(inicio))?;
        if crate::origen::leer_todo(f, &mut b)? < 12 {
            return Ok((Clase::Otra, 0));
        }
        if &b[..3] != b"ID3" {
            break;
        }
        let largo = b[6..10].iter().fold(0u64, |a, x| a << 7 | (x & 0x7F) as u64);
        inicio += 10 + largo + if b[5] & 0x10 != 0 { 10 } else { 0 };
    }
    let clase = match &b {
        [b'f', b'L', b'a', b'C', ..] => Clase::Flac,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'A', b'V', b'E'] => Clase::Wav,
        // MPEG capa III: sincronía, versión y capa válidas (AAC suelto tiene capa 0)
        [0xFF, x, ..] if x & 0xE0 == 0xE0 && x & 0x18 != 0x08 && x & 0x06 == 0x02 => Clase::Mp3,
        _ => Clase::Otra,
    };
    Ok((clase, inicio))
}

fn error_abrir(e: std::io::Error) -> Error {
    Error::Abrir(e.to_string())
}

/// Abre una canción para reproducirla o medirla. Bloquea (disco, red): nunca desde la interfaz.
///
/// FLAC y WAV, primero con lo propio: el resultado es idéntico bit a bit, gasta menos y salta exacto sin decodificar desde el
/// principio. MP3, primero con Windows (que suene igual que siempre).
pub fn abrir(origen: &Origen, freno: &Freno) -> Result<Box<dyn Lector>, Error> {
    let abrir = || abrir_flujo(origen, freno).map(|(f, _)| f).map_err(error_abrir);
    let nombre = match origen {
        Origen::Archivo(r) => r.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        Origen::Flujo(a) => a.nombre().to_string(),
    };
    let mut flujo = abrir()?;
    let cortado = |f: &dyn Flujo| f.corte().is_some_and(|c| c.roto());
    let (clase, inicio) = match reconocer(flujo.as_mut()) {
        Ok(r) => r,
        Err(_) if cortado(flujo.as_ref()) => return Err(Error::Cortado),
        Err(e) => return Err(error_abrir(e)),
    };
    let propio = |flujo: Box<dyn Flujo>| -> Result<Box<dyn Lector>, Error> {
        Ok(match clase {
            Clase::Flac => Box::new(propio::Flac::nuevo(flujo, inicio)?),
            Clase::Mp3 => Box::new(propio::Mp3::nuevo(flujo, inicio)?),
            Clase::Wav => Box::new(wav::Wav::nuevo(flujo)?),
            Clase::Otra => return Err(Error::SinMediaFoundation),
        })
    };
    let windows = |mut flujo: Box<dyn Flujo>| -> Result<Box<dyn Lector>, Error> {
        if let Origen::Archivo(ruta) = origen {
            if clase != Clase::Flac {
                return Ok(Box::new(mf::LectorMf::de_archivo(ruta)?));
            }
        }
        flujo.seek(SeekFrom::Start(0)).map_err(error_abrir)?;
        if clase == Clase::Flac && inicio == 0 {
            flujo = crate::flac::sanear(flujo).map_err(error_abrir)?;
        }
        Ok(Box::new(mf::LectorMf::de_flujo(flujo, &nombre)?))
    };

    let primero_propio = matches!(clase, Clase::Flac | Clase::Wav) && !SOLO_WINDOWS.load(Ordering::Relaxed);
    let primero = if primero_propio { propio(flujo) } else { windows(flujo) };
    let fallo = match primero {
        Ok(l) => return Ok(l),
        Err(Error::Cortado) => return Err(Error::Cortado),
        Err(e) => e,
    };
    if freno.cancelado() {
        return Err(Error::Cortado);
    }
    if clase == Clase::Otra || SOLO_WINDOWS.load(Ordering::Relaxed) {
        return Err(fallo);
    }
    let segundo = if primero_propio { windows(abrir()?) } else { propio(abrir()?) };
    // si fallan los dos, el motivo que cuenta es el del primero (salvo que solo dijera que falta Media Foundation)
    segundo.map_err(|e| if fallo == Error::SinMediaFoundation { e } else { fallo })
}
