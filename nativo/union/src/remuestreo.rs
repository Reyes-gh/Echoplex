//! Pasar una canción a la frecuencia y los canales del MP3 que se manda al móvil, con el remuestreador de Windows y la
//! máxima calidad. Sale lo mismo, muestra a muestra, que con el MediaFoundationResampler de NAudio que usa la versión en C#.

use audio::decodificar::mf::{Mf, mf};
use audio::decodificar::{Error, Lector};
use audio::formato::Formato;
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::Interface;

/// La mitad del largo del filtro: 60 es el máximo.
const CALIDAD: i32 = 60;

/// La salida del remuestreador para esta entrada: PCM de 16 bits a 48000 Hz si la original es múltiplo, si no a 44100, y como
/// mucho en estéreo.
pub fn formato_mp3(de: &Formato) -> Formato {
    Formato { hz: if de.hz % 48000 == 0 { 48000 } else { 44100 }, canales: de.canales.clamp(1, 2), bits: 16, flotante: false }
}

pub struct Remuestreador {
    mf: &'static Mf,
    mft: IMFTransform,
    de: Formato,
    a: Formato,
    /// Un segundo de la original, que es lo que se le da cada vez.
    entrada: Vec<u8>,
    en_marcha: bool,
    /// Hora de la entrada, en unidades de 100 ns.
    hora: i64,
}

// SAFETY: los objetos de Media Foundation valen desde cualquier hilo MTA (com::asegurar) y nunca se usan desde dos a la vez
unsafe impl Send for Remuestreador {}

fn error(e: windows::core::Error) -> Error {
    Error::Ilegible(format!("remuestrear: 0x{:08X}", e.code().0))
}

impl Remuestreador {
    pub fn nuevo(de: Formato, a: Formato) -> Result<Self, Error> {
        let mf = mf().ok_or(Error::SinMediaFoundation)?;
        let crear = || -> windows::core::Result<IMFTransform> {
            unsafe {
                let mft: IMFTransform = CoCreateInstance(&CResamplerMediaObject, None, CLSCTX_INPROC_SERVER)?;
                mft.SetInputType(0, &tipo(mf, &de)?, 0)?;
                mft.SetOutputType(0, &tipo(mf, &a)?, 0)?;
                mft.cast::<IWMResamplerProps>()?.SetHalfFilterLength(CALIDAD)?;
                Ok(mft)
            }
        };
        let mft = crear().map_err(error)?;
        Ok(Self { mf, mft, de, a, entrada: vec![0; de.bytes_por_segundo() as usize], en_marcha: false, hora: 0 })
    }

    /// Lee un segundo más de `lector` y añade a `salida` lo que salga; `false` cuando ya no queda nada.
    pub fn seguir(&mut self, lector: &mut dyn Lector, salida: &mut Vec<u8>) -> Result<bool, Error> {
        let mut n = 0;
        while n < self.entrada.len() {
            let b = lector.rellenar()?;
            if b.is_empty() {
                break;
            }
            let k = b.len().min(self.entrada.len() - n);
            self.entrada[n..n + k].copy_from_slice(&b[..k]);
            lector.consumir(k);
            n += k;
        }
        unsafe { self.pasar(n, salida) }.map_err(error)
    }

    unsafe fn pasar(&mut self, n: usize, salida: &mut Vec<u8>) -> windows::core::Result<bool> {
        unsafe {
            if !self.en_marcha {
                self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)?;
                self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
                self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
                self.en_marcha = true;
            }
            if n == 0 {
                self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
                self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
                while self.sacar(salida)? > 0 {}
                self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0)?;
                self.en_marcha = false;
                return Ok(false);
            }
            let memoria = self.mf.crear_memoria(n as u32)?;
            let mut p = std::ptr::null_mut();
            memoria.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(self.entrada.as_ptr(), p, n);
            memoria.Unlock()?;
            memoria.SetCurrentLength(n as u32)?;
            let muestra = self.mf.crear_muestra()?;
            muestra.AddBuffer(&memoria)?;
            muestra.SetSampleTime(self.hora)?;
            let dura = (n as u64 * 10_000_000 / self.de.bytes_por_segundo()) as i64;
            muestra.SetSampleDuration(dura)?;
            self.hora += dura;
            self.mft.ProcessInput(0, &muestra, 0)?;
            while self.sacar(salida)? > 0 {}
            Ok(true)
        }
    }

    unsafe fn sacar(&mut self, salida: &mut Vec<u8>) -> windows::core::Result<usize> {
        unsafe {
            let muestra = self.mf.crear_muestra()?;
            muestra.AddBuffer(&self.mf.crear_memoria(self.a.bytes_por_segundo() as u32 + self.a.trama() as u32)?)?;
            let mut datos = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(Some(muestra)), ..Default::default() }];
            let mut estado = 0;
            let r = self.mft.ProcessOutput(0, &mut datos, &mut estado);
            let [mut d] = datos;
            let muestra = ManuallyDrop::take(&mut d.pSample);
            drop(ManuallyDrop::take(&mut d.pEvents));
            match r {
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(0),
                r => r?,
            }
            let memoria = muestra.ok_or(E_FAIL)?.ConvertToContiguousBuffer()?;
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            memoria.Lock(&mut p, None, Some(&mut n))?;
            salida.extend_from_slice(std::slice::from_raw_parts(p, n as usize));
            memoria.Unlock()?;
            Ok(n as usize)
        }
    }
}

unsafe fn tipo(mf: &Mf, f: &Formato) -> windows::core::Result<IMFMediaType> {
    unsafe {
        let t = mf.crear_tipo()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        t.SetGUID(&MF_MT_SUBTYPE, if f.flotante { &MFAudioFormat_Float } else { &MFAudioFormat_PCM })?;
        t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, f.canales as u32)?;
        t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, f.hz)?;
        t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, f.trama() as u32)?;
        t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, f.bytes_por_segundo() as u32)?;
        t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, f.bits as u32)?;
        t.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
        Ok(t)
    }
}

/// Deja el lector en ese segundo (nunca en el último medio, como en C#).
pub fn saltar_a(lector: &mut dyn Lector, desde: f64) -> Result<(), Error> {
    if desde <= 0.0 {
        return Ok(());
    }
    let f = lector.formato();
    let total = lector.largo() as f64 / f.bytes_por_segundo() as f64;
    let trama = (desde.min((total - 0.5).max(0.0)) * f.hz as f64) as u64;
    if lector.saltar(trama)? {
        return Ok(());
    }
    // los que no saltan con exactitud se decodifican hasta ahí
    let hasta = trama * f.trama() as u64;
    while lector.posicion() < hasta {
        let n = lector.rellenar()?.len();
        if n == 0 {
            break;
        }
        lector.consumir(n.min((hasta - lector.posicion()) as usize));
    }
    Ok(())
}
