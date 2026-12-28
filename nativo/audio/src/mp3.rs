//! El codificador MP3 que trae Windows (Media Foundation), usado a trozos: entra PCM de 16 bits y salen tramas MP3 según se
//! van haciendo, sin esperar a tener la canción entera. Así el móvil empieza a escuchar al momento.

use crate::decodificar::mf::mf;
use crate::decodificar::Error;
use std::mem::ManuallyDrop;
use windows::core::{Interface, GUID};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

/// CLSID_MP3ACMCodecWrapper.
const CODIFICADOR: GUID = GUID::from_u128(0x11103421_354c_4cca_a7a3_1aff9a5b6701);

/// Las tasas que admite MP3 (MPEG-1 capa III), en kbps.
pub const TASAS: [u32; 14] = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];

/// La mayor tasa válida que no pasa de lo pedido.
pub fn tasa_valida(kbps: u32) -> u32 {
    TASAS.iter().rev().copied().find(|&t| t <= kbps).unwrap_or(TASAS[0])
}

pub struct CodificadorMp3 {
    mft: IMFTransform,
    bytes_por_segundo: i64,
    pone_muestras: bool,
    salida: u32,
    tiempo: i64,
    kbps: u32,
}

// SAFETY: vale desde cualquier hilo MTA, y no se usa desde dos a la vez (todo pide &mut)
unsafe impl Send for CodificadorMp3 {}

fn error(e: windows::core::Error) -> Error {
    Error::Ilegible(format!("codificador MP3: {} (0x{:08X})", e.message().trim(), e.code().0))
}

impl CodificadorMp3 {
    /// `hz`: 32000, 44100 o 48000. `canales`: 1 o 2.
    pub fn nuevo(hz: u32, canales: u16, kbps: u32) -> Result<Self, Error> {
        let mf = mf().ok_or(Error::SinMediaFoundation)?;
        let kbps = tasa_valida(kbps);
        let crear = || unsafe {
            let mft: IMFTransform = CoCreateInstance(&CODIFICADOR, None, CLSCTX_INPROC_SERVER)?;
            // en los codificadores, primero la salida y luego la entrada
            mft.SetOutputType(0, &tipo_salida(mf, &mft, hz, canales as u32, kbps)?, 0)?;
            let bloque = canales as u32 * 2;
            let t = mf.crear_tipo()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, hz)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, canales as u32)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, bloque)?;
            t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, hz * bloque)?;
            t.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
            mft.SetInputType(0, &t, 0)?;
            let info = mft.GetOutputStreamInfo(0)?;
            let pone = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(Self {
                mft,
                bytes_por_segundo: (hz * bloque) as i64,
                pone_muestras: info.dwFlags & pone != 0,
                salida: info.cbSize.max(64 * 1024),
                tiempo: 0,
                kbps,
            })
        };
        crear().map_err(error)
    }

    pub fn kbps(&self) -> u32 {
        self.kbps
    }

    /// Codifica PCM intercalado de 16 bits; lo que ya salió en MP3 se añade a `mp3`.
    pub fn codificar(&mut self, pcm: &[u8], mp3: &mut Vec<u8>) -> Result<(), Error> {
        if pcm.is_empty() {
            return Ok(());
        }
        let muestra = self.entrada(pcm).map_err(error)?;
        loop {
            match unsafe { self.mft.ProcessInput(0, &muestra, 0) } {
                Ok(()) => break,
                // lleno: primero hay que sacar lo que tiene; si no sale nada, no hay arreglo
                Err(e) if e.code() == MF_E_NOTACCEPTING => {
                    let antes = mp3.len();
                    self.vaciar(mp3).map_err(error)?;
                    if mp3.len() == antes {
                        return Err(error(e));
                    }
                }
                Err(e) => return Err(error(e)),
            }
        }
        self.vaciar(mp3).map_err(error)
    }

    /// Fin de la canción: saca lo que queda dentro.
    pub fn acabar(&mut self, mp3: &mut Vec<u8>) -> Result<(), Error> {
        unsafe {
            self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0).map_err(error)?;
            self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0).map_err(error)?;
        }
        self.vaciar(mp3).map_err(error)
    }

    fn entrada(&mut self, pcm: &[u8]) -> windows::core::Result<IMFSample> {
        let mf = mf().ok_or_else(|| windows::core::Error::from(MF_E_PLATFORM_NOT_INITIALIZED))?;
        unsafe {
            let memoria = mf.crear_memoria(pcm.len() as u32)?;
            let mut p = std::ptr::null_mut();
            memoria.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr(), p, pcm.len());
            memoria.Unlock()?;
            memoria.SetCurrentLength(pcm.len() as u32)?;
            let muestra = mf.crear_muestra()?;
            muestra.AddBuffer(&memoria)?;
            let duracion = pcm.len() as i64 * 10_000_000 / self.bytes_por_segundo;
            muestra.SetSampleTime(self.tiempo)?;
            muestra.SetSampleDuration(duracion)?;
            self.tiempo += duracion;
            Ok(muestra)
        }
    }

    fn vaciar(&mut self, mp3: &mut Vec<u8>) -> windows::core::Result<()> {
        let mf = mf().ok_or_else(|| windows::core::Error::from(MF_E_PLATFORM_NOT_INITIALIZED))?;
        loop {
            unsafe {
                let mut muestra = None;
                if !self.pone_muestras {
                    let m = mf.crear_muestra()?;
                    m.AddBuffer(&mf.crear_memoria(self.salida)?)?;
                    muestra = Some(m);
                }
                let mut datos = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(muestra), ..Default::default() }];
                let mut estado = 0;
                let r = self.mft.ProcessOutput(0, &mut datos, &mut estado);
                let [d] = datos;
                let muestra = ManuallyDrop::into_inner(d.pSample);
                drop(ManuallyDrop::into_inner(d.pEvents));
                match r {
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    Err(e) => return Err(e),
                    Ok(()) => {}
                }
                let Some(muestra) = muestra else { return Ok(()) };
                let memoria = muestra.ConvertToContiguousBuffer()?;
                let (mut p, mut n) = (std::ptr::null_mut(), 0);
                memoria.Lock(&mut p, None, Some(&mut n))?;
                if !p.is_null() {
                    mp3.extend_from_slice(std::slice::from_raw_parts(p, n as usize));
                }
                memoria.Unlock()?;
            }
        }
    }
}

impl Drop for CodificadorMp3 {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        }
    }
}

/// De los tipos de salida que ofrece, el de esa tasa (o se pide a mano si no lo lista).
unsafe fn tipo_salida(
    mf: &crate::decodificar::mf::Mf,
    mft: &IMFTransform,
    hz: u32,
    canales: u32,
    kbps: u32,
) -> windows::core::Result<IMFMediaType> {
    for i in 0.. {
        let Ok(t) = mft.GetOutputAvailableType(0, i) else { break };
        let dato = |k: &GUID| t.GetUINT32(k).unwrap_or(0);
        if t.GetGUID(&MF_MT_SUBTYPE)? == MFAudioFormat_MP3
            && dato(&MF_MT_AUDIO_SAMPLES_PER_SECOND) == hz
            && dato(&MF_MT_AUDIO_NUM_CHANNELS) == canales
            && dato(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND) == kbps * 125
        {
            return t.cast();
        }
    }
    let t = mf.crear_tipo()?;
    t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
    t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_MP3)?;
    t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, hz)?;
    t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, canales)?;
    t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, kbps * 125)?;
    Ok(t)
}
