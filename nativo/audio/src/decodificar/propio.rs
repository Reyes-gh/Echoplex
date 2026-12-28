//! FLAC y MP3 con symphonia (Rust puro): el primero en FLAC, y el respaldo de Media Foundation en MP3.

use super::{Error, Lector};
use crate::formato::Formato;
use crate::origen::{Corte, Flujo};
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};
use symphonia_bundle_flac::{FlacDecoder, FlacReader};
use symphonia_bundle_mp3::{MpaDecoder, MpaReader};
use symphonia_core::audio::{Audio, GenericAudioBufferRef};
use symphonia_core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia_core::codecs::CodecParameters;
use symphonia_core::errors::Error as ErrorS;
use symphonia_core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, Track};
use symphonia_core::io::{MediaSource, MediaSourceStream};
use symphonia_core::units::Timestamp;

/// Un [`Flujo`] como lo quiere symphonia, empezando en `inicio` (lo de delante son etiquetas).
struct Fuente {
    // solo se usa con &mut (nunca espera): el cerrojo es porque symphonia pide que se pueda compartir entre hilos
    flujo: Mutex<Box<dyn Flujo>>,
    inicio: u64,
    largo: u64,
}

fn envenenado<T>(_: T) -> io::Error {
    io::ErrorKind::Other.into()
}

impl Read for Fuente {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.flujo.get_mut().map_err(envenenado)?.read(buf)
    }
}

impl Seek for Fuente {
    fn seek(&mut self, a: SeekFrom) -> io::Result<u64> {
        let a = match a {
            SeekFrom::Start(p) => SeekFrom::Start(p + self.inicio),
            otro => otro,
        };
        Ok(self.flujo.get_mut().map_err(envenenado)?.seek(a)?.saturating_sub(self.inicio))
    }
}

impl MediaSource for Fuente {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.largo)
    }
}

fn fuente(mut flujo: Box<dyn Flujo>, inicio: u64) -> Result<(MediaSourceStream<'static>, Option<Arc<dyn Corte>>), Error> {
    flujo.seek(SeekFrom::Start(inicio)).map_err(|e| Error::Abrir(e.to_string()))?;
    let corte = flujo.corte();
    let largo = flujo.largo().saturating_sub(inicio);
    let f = Fuente { flujo: Mutex::new(flujo), inicio, largo };
    Ok((MediaSourceStream::new(Box::new(f), Default::default()), corte))
}

fn traducir(e: ErrorS, corte: &Option<Arc<dyn Corte>>) -> Error {
    if corte.as_ref().is_some_and(|c| c.roto()) {
        return Error::Cortado;
    }
    Error::Ilegible(match e {
        ErrorS::IoError(e) => e.to_string(),
        otro => otro.to_string(),
    })
}

fn parametros(pista: Option<&Track>) -> Result<(&Track, &AudioCodecParameters), Error> {
    if let Some(t) = pista {
        if let Some(CodecParameters::Audio(p)) = &t.codec_params {
            return Ok((t, p));
        }
    }
    Err(Error::Ilegible("sin pista de audio".into()))
}

/// Lo común: pedir paquetes, decodificarlos y dejar el PCM intercalado en `pcm`.
struct Comun<L, D> {
    lector: L,
    deco: D,
    corte: Option<Arc<dyn Corte>>,
    formato: Formato,
    largo: u64,
    pos: u64,
    pcm: Vec<u8>,
    usado: usize,
    acabado: bool,
    /// Bytes de PCM que tirar (tras un salto, hasta la muestra exacta).
    tirar: u64,
    fallos: u32,
}

impl<L: FormatReader, D: AudioDecoder> Comun<L, D> {
    fn siguiente(&mut self) -> Result<(), Error> {
        self.pcm.clear();
        self.usado = 0;
        while !self.acabado && self.usado >= self.pcm.len() {
            let paquete = match self.lector.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.acabado = true;
                    break;
                }
                // archivo cortado: suena lo que hay
                Err(ErrorS::IoError(e)) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    if self.cortado() {
                        return Err(Error::Cortado);
                    }
                    self.acabado = true;
                    break;
                }
                Err(e) => return Err(traducir(e, &self.corte)),
            };
            match self.deco.decode(&paquete) {
                Ok(audio) => {
                    self.fallos = 0;
                    self.pcm.clear();
                    intercalar(&audio, &self.formato, &mut self.pcm)?;
                    self.usado = (self.tirar.min(self.pcm.len() as u64)) as usize;
                    self.tirar -= self.usado as u64;
                }
                // un trozo dañado se salta; si no para de fallar, no es un trozo
                Err(ErrorS::DecodeError(m)) => {
                    self.fallos += 1;
                    if self.fallos > 50 {
                        return Err(Error::Ilegible(m.into()));
                    }
                }
                Err(e) => return Err(traducir(e, &self.corte)),
            }
        }
        Ok(())
    }

    fn cortado(&self) -> bool {
        self.corte.as_ref().is_some_and(|c| c.roto())
    }

    fn saltar(&mut self, trama: u64) -> Result<bool, Error> {
        let bytes = self.formato.trama() as u64;
        let trama = trama.min(self.largo / bytes);
        let a = SeekTo::Timestamp { ts: Timestamp::new(trama as i64), track_id: 0 };
        let hecho = self.lector.seek(SeekMode::Accurate, a).map_err(|e| traducir(e, &self.corte))?;
        self.deco.reset();
        let llegada = hecho.actual_ts.get().max(0) as u64;
        if llegada > trama {
            return Err(Error::Ilegible("el salto cayó más allá".into()));
        }
        self.tirar = (trama - llegada) * bytes;
        self.pos = trama * bytes;
        self.pcm.clear();
        self.usado = 0;
        self.acabado = false;
        Ok(true)
    }
}

/// Las muestras de cada canal (alineadas a 32 bits, o flotantes), intercaladas con los bits del archivo.
fn intercalar(audio: &GenericAudioBufferRef<'_>, formato: &Formato, pcm: &mut Vec<u8>) -> Result<(), Error> {
    let canales = formato.canales as usize;
    let (tramas, planos) = (audio.frames(), audio.num_planes());
    if planos != canales {
        return Err(Error::Ilegible("el formato cambia a mitad de la canción".into()));
    }
    let ancho = formato.bits as usize / 8;
    pcm.resize(tramas * canales * ancho, 0);
    for ch in 0..canales {
        let destino = pcm.chunks_exact_mut(ancho).skip(ch).step_by(canales);
        match audio {
            GenericAudioBufferRef::S32(b) => {
                let Some(plano) = b.plane(ch) else { continue };
                if ancho == 2 {
                    destino.zip(plano).for_each(|(d, s)| d.copy_from_slice(&((s >> 16) as i16).to_le_bytes()));
                } else {
                    destino.zip(plano).for_each(|(d, s)| d.copy_from_slice(&s.to_le_bytes()[4 - ancho..]));
                }
            }
            // MP3: a 16 bits, como lo da Windows
            GenericAudioBufferRef::F32(b) => {
                let Some(plano) = b.plane(ch) else { continue };
                destino.zip(plano).for_each(|(d, s)| {
                    let v = (s * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
                    d[..2].copy_from_slice(&v.to_le_bytes());
                });
            }
            _ => return Err(Error::Ilegible("muestras no previstas".into())),
        }
    }
    Ok(())
}

pub(super) struct Flac(Comun<FlacReader<'static>, FlacDecoder>);
pub(super) struct Mp3(Comun<MpaReader<'static>, MpaDecoder>);

impl Flac {
    pub fn nuevo(flujo: Box<dyn Flujo>, inicio: u64) -> Result<Self, Error> {
        // sin la portada ni otros bloques enormes, que symphonia cargaría enteros
        let mut flujo = flujo;
        if inicio == 0 {
            flujo.seek(SeekFrom::Start(0)).map_err(|e| Error::Abrir(e.to_string()))?;
            flujo = crate::flac::sanear(flujo).map_err(|e| Error::Abrir(e.to_string()))?;
        }
        let (mss, corte) = fuente(flujo, inicio)?;
        let lector = FlacReader::try_new(mss, FormatOptions::default()).map_err(|e| traducir(e, &corte))?;
        let (pista, p) = parametros(lector.tracks().first())?;
        let (Some(hz), Some(canales), Some(bits)) = (p.sample_rate, p.channels.as_ref().map(|c| c.count()), p.bits_per_sample) else {
            return Err(Error::Ilegible("FLAC sin formato".into()));
        };
        let formato = Formato { hz, canales: canales as u16, bits: (bits.div_ceil(8) * 8).clamp(16, 32) as u16, flotante: false };
        let deco = FlacDecoder::try_new(p, &AudioDecoderOptions::default()).map_err(|e| traducir(e, &corte))?;
        let largo = pista.num_frames.unwrap_or(0) * formato.trama() as u64;
        Ok(Self(Comun { lector, deco, corte, formato, largo, pos: 0, pcm: Vec::new(), usado: 0, acabado: false, tirar: 0, fallos: 0 }))
    }
}

impl Mp3 {
    pub fn nuevo(flujo: Box<dyn Flujo>, inicio: u64) -> Result<Self, Error> {
        let (mss, corte) = fuente(flujo, inicio)?;
        let lector = MpaReader::try_new(mss, FormatOptions::default()).map_err(|e| traducir(e, &corte))?;
        let (pista, p) = parametros(lector.tracks().first())?;
        let (Some(hz), Some(canales)) = (p.sample_rate, p.channels.as_ref().map(|c| c.count())) else {
            return Err(Error::Ilegible("MP3 sin formato".into()));
        };
        let formato = Formato { hz, canales: canales as u16, bits: 16, flotante: false };
        let deco = MpaDecoder::try_new(p, &AudioDecoderOptions::default()).map_err(|e| traducir(e, &corte))?;
        let tramas = pista.num_frames.or(pista.duration.map(|d| d.get())).unwrap_or(0);
        let largo = tramas * formato.trama() as u64;
        Ok(Self(Comun { lector, deco, corte, formato, largo, pos: 0, pcm: Vec::new(), usado: 0, acabado: false, tirar: 0, fallos: 0 }))
    }
}

macro_rules! lector {
    ($t:ty, $salta:expr) => {
        impl Lector for $t {
            fn formato(&self) -> Formato {
                self.0.formato
            }
            fn largo(&self) -> u64 {
                self.0.largo
            }
            fn posicion(&self) -> u64 {
                self.0.pos
            }
            fn rellenar(&mut self) -> Result<&[u8], Error> {
                if self.0.usado >= self.0.pcm.len() {
                    self.0.siguiente()?;
                }
                Ok(&self.0.pcm[self.0.usado..])
            }
            fn consumir(&mut self, n: usize) {
                let n = n.min(self.0.pcm.len() - self.0.usado);
                self.0.usado += n;
                self.0.pos += n as u64;
            }
            fn saltar(&mut self, trama: u64) -> Result<bool, Error> {
                if $salta { self.0.saltar(trama) } else { Ok(false) }
            }
            fn cortado(&self) -> bool {
                self.0.cortado()
            }
        }
    };
}

lector!(Flac, true);
// en MP3 un paquete depende de los anteriores: tras un salto las primeras muestras no serían las mismas
lector!(Mp3, false);
