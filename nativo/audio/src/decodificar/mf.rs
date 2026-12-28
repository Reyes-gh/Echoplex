//! Media Foundation, cargado a mano: en Windows N no viene, y un programa que lo enlazara de la forma normal ni arrancaría.

use super::{Error, Lector};
use crate::formato::Formato;
use crate::origen::{Corte, Flujo};
use std::ffi::c_void;
use std::io::SeekFrom;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use windows::core::{implement, s, w, Interface, Ref, GUID, HRESULT, PCSTR, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, S_FALSE, S_OK};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC, STGTY_STREAM, STREAM_SEEK, STREAM_SEEK_CUR,
    STREAM_SEEK_END,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

type Crear<T> = unsafe extern "system" fn(*mut Option<T>) -> HRESULT;
type CrearCon<A, T> = unsafe extern "system" fn(A, *mut Option<T>) -> HRESULT;
type CrearLector = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut Option<IMFSourceReader>) -> HRESULT;

pub struct Mf {
    tipo: Crear<IMFMediaType>,
    muestra: Crear<IMFSample>,
    memoria: CrearCon<u32, IMFMediaBuffer>,
    flujo: CrearCon<*mut c_void, IMFByteStream>,
    lector_flujo: CrearLector,
    lector_url: CrearLector,
}

/// Lo que se usa de Media Foundation, o None si este Windows no lo trae. Se carga la primera vez que hace falta.
pub fn mf() -> Option<&'static Mf> {
    static MF: OnceLock<Option<Mf>> = OnceLock::new();
    if super::SIN_WINDOWS.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    MF.get_or_init(|| unsafe { cargar() }).as_ref()
}

unsafe fn cargar() -> Option<Mf> {
    crate::com::asegurar();
    let plat = LoadLibraryExW(w!("mfplat.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
    let lectura = LoadLibraryExW(w!("mfreadwrite.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
    let f = |dll, nombre: PCSTR| GetProcAddress(dll, nombre);
    // las direcciones se convierten a la firma que documenta Windows para cada nombre
    let arrancar: unsafe extern "system" fn(u32, u32) -> HRESULT = std::mem::transmute(f(plat, s!("MFStartup"))?);
    let mf = Mf {
        tipo: std::mem::transmute::<_, Crear<IMFMediaType>>(f(plat, s!("MFCreateMediaType"))?),
        muestra: std::mem::transmute::<_, Crear<IMFSample>>(f(plat, s!("MFCreateSample"))?),
        memoria: std::mem::transmute::<_, CrearCon<u32, IMFMediaBuffer>>(f(plat, s!("MFCreateMemoryBuffer"))?),
        flujo: std::mem::transmute::<_, CrearCon<*mut c_void, IMFByteStream>>(f(plat, s!("MFCreateMFByteStreamOnStream"))?),
        lector_flujo: std::mem::transmute::<_, CrearLector>(f(lectura, s!("MFCreateSourceReaderFromByteStream"))?),
        lector_url: std::mem::transmute::<_, CrearLector>(f(lectura, s!("MFCreateSourceReaderFromURL"))?),
    };
    // sin la parte de red de Media Foundation (no se usa: lo que baja de la red lo lee la app)
    arrancar(MF_VERSION, MFSTARTUP_LITE).is_ok().then_some(mf)
}

fn sacar<T>(hr: HRESULT, v: Option<T>) -> windows::core::Result<T> {
    hr.ok()?;
    v.ok_or_else(|| E_FAIL.into())
}

impl Mf {
    pub fn crear_tipo(&self) -> windows::core::Result<IMFMediaType> {
        let mut v = None;
        sacar(unsafe { (self.tipo)(&mut v) }, v)
    }
    pub fn crear_muestra(&self) -> windows::core::Result<IMFSample> {
        let mut v = None;
        sacar(unsafe { (self.muestra)(&mut v) }, v)
    }
    pub fn crear_memoria(&self, bytes: u32) -> windows::core::Result<IMFMediaBuffer> {
        let mut v = None;
        sacar(unsafe { (self.memoria)(bytes, &mut v) }, v)
    }
}

/// Un [`Flujo`] como IStream de Windows. Media Foundation lo lee desde sus propios hilos.
#[implement(IStream)]
struct FlujoCom {
    flujo: Mutex<Box<dyn Flujo>>,
    largo: u64,
}

impl ISequentialStream_Impl for FlujoCom_Impl {
    fn Read(&self, pv: *mut c_void, cb: u32, leidos: *mut u32) -> HRESULT {
        if pv.is_null() {
            return E_FAIL;
        }
        let Ok(mut f) = self.flujo.lock() else { return E_FAIL };
        // SAFETY: Windows da un búfer de cb bytes
        let buf = unsafe { std::slice::from_raw_parts_mut(pv as *mut u8, cb as usize) };
        let r = crate::origen::leer_todo(f.as_mut(), buf);
        if !leidos.is_null() {
            unsafe { *leidos = *r.as_ref().unwrap_or(&0) as u32 };
        }
        match r {
            Ok(n) if n == cb as usize => S_OK,
            Ok(_) => S_FALSE,
            Err(_) => E_FAIL,
        }
    }
    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        E_NOTIMPL
    }
}

impl IStream_Impl for FlujoCom_Impl {
    fn Seek(&self, mover: i64, desde: STREAM_SEEK, nueva: *mut u64) -> windows::core::Result<()> {
        let mut f = self.flujo.lock().map_err(|_| windows::core::Error::from(E_FAIL))?;
        let a = match desde {
            STREAM_SEEK_CUR => SeekFrom::Current(mover),
            STREAM_SEEK_END => SeekFrom::End(mover),
            _ => SeekFrom::Start(mover as u64),
        };
        let p = f.seek(a).map_err(|_| windows::core::Error::from(E_FAIL))?;
        if !nueva.is_null() {
            unsafe { *nueva = p };
        }
        Ok(())
    }
    fn SetSize(&self, _: u64) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Commit(&self, _: &STGC) -> windows::core::Result<()> {
        Ok(())
    }
    fn Revert(&self) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Stat(&self, datos: *mut STATSTG, _: &STATFLAG) -> windows::core::Result<()> {
        if datos.is_null() {
            return Err(E_FAIL.into());
        }
        unsafe { *datos = STATSTG { r#type: STGTY_STREAM.0 as u32, cbSize: self.largo, ..Default::default() } };
        Ok(())
    }
    fn Clone(&self) -> windows::core::Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}

const PISTA: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
const TODAS: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

/// Un bloque ya decodificado, con su memoria a la vista mientras se copia de él (sin copia intermedia).
struct Bloque {
    memoria: IMFMediaBuffer,
    ptr: *mut u8,
    largo: usize,
    usado: usize,
}

impl Bloque {
    fn nuevo(muestra: &IMFSample) -> windows::core::Result<Self> {
        unsafe {
            let memoria = muestra.ConvertToContiguousBuffer()?;
            let (mut ptr, mut largo) = (std::ptr::null_mut(), 0);
            memoria.Lock(&mut ptr, None, Some(&mut largo))?;
            Ok(Self { memoria, ptr, largo: largo as usize, usado: 0 })
        }
    }
    fn resto(&self) -> &[u8] {
        if self.ptr.is_null() {
            return &[];
        }
        // SAFETY: Lock da largo bytes, válidos hasta Unlock (en Drop)
        unsafe { std::slice::from_raw_parts(self.ptr.add(self.usado), self.largo - self.usado) }
    }
}

impl Drop for Bloque {
    fn drop(&mut self) {
        unsafe {
            let _ = self.memoria.Unlock();
        }
    }
}

pub(crate) struct LectorMf {
    bloque: Option<Bloque>,
    lector: IMFSourceReader,
    formato: Formato,
    largo: u64,
    pos: u64,
    acabado: bool,
    corte: Option<Arc<dyn Corte>>,
}

// SAFETY: los objetos de Media Foundation valen desde cualquier hilo MTA, y todos los de este crate lo son (com::asegurar);
// aquí además nunca se usan desde dos a la vez
unsafe impl Send for LectorMf {}

fn error(e: windows::core::Error) -> Error {
    let m = e.message();
    Error::Ilegible(if m.is_empty() { format!("0x{:08X}", e.code().0) } else { m.trim().to_string() })
}

impl LectorMf {
    pub fn de_archivo(ruta: &Path) -> Result<Self, Error> {
        use std::os::windows::ffi::OsStrExt;
        let mf = mf().ok_or(Error::SinMediaFoundation)?;
        let ancha: Vec<u16> = ruta.as_os_str().encode_wide().chain([0]).collect();
        let mut v = None;
        let hr = unsafe { (mf.lector_url)(PCWSTR(ancha.as_ptr()).0 as *mut c_void, std::ptr::null_mut(), &mut v) };
        Self::nuevo(mf, sacar(hr, v).map_err(error)?, None).map_err(error)
    }

    /// `nombre`: si no se reconoce por su contenido, se prueba con su extensión.
    pub fn de_flujo(flujo: Box<dyn Flujo>, nombre: &str) -> Result<Self, Error> {
        let mf = mf().ok_or(Error::SinMediaFoundation)?;
        let corte = flujo.corte();
        let com: IStream = FlujoCom { largo: flujo.largo(), flujo: Mutex::new(flujo) }.into();
        let r = Self::de_com(mf, &com, None, corte.clone());
        let roto = corte.as_ref().is_some_and(|c| c.roto());
        match r {
            Ok(l) => Ok(l),
            Err(_) if !nombre.is_empty() && !roto => Self::de_com(mf, &com, Some(nombre), corte).map_err(error),
            Err(_) if roto => Err(Error::Cortado),
            Err(e) => Err(error(e)),
        }
    }

    fn de_com(mf: &'static Mf, com: &IStream, nombre: Option<&str>, corte: Option<Arc<dyn Corte>>) -> windows::core::Result<Self> {
        unsafe {
            com.Seek(0, STREAM_SEEK(0), None)?;
            let mut bytes = None;
            let bytes = sacar((mf.flujo)(com.as_raw(), &mut bytes), bytes)?;
            if let Some(n) = nombre {
                let atributos: IMFAttributes = bytes.cast()?;
                atributos.SetString(&MF_BYTESTREAM_ORIGIN_NAME, &windows::core::HSTRING::from(n))?;
            }
            let mut v = None;
            let hr = (mf.lector_flujo)(bytes.as_raw(), std::ptr::null_mut(), &mut v);
            Self::nuevo(mf, sacar(hr, v)?, corte)
        }
    }

    fn nuevo(mf: &Mf, lector: IMFSourceReader, corte: Option<Arc<dyn Corte>>) -> windows::core::Result<Self> {
        unsafe {
            lector.SetStreamSelection(TODAS, false)?;
            lector.SetStreamSelection(PISTA, true)?;
            // PCM sin comprimir, con los canales y la frecuencia del archivo
            let actual = lector.GetCurrentMediaType(PISTA)?;
            let pedir = |canales: u32, hz: u32| -> windows::core::Result<()> {
                let t = mf.crear_tipo()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, canales)?;
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, hz)?;
                lector.SetCurrentMediaType(PISTA, None, &t)
            };
            let canales = actual.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
            let hz = actual.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
            if let Err(e) = pedir(canales, hz) {
                // HE-AAC anuncia la mitad de frecuencia (y de canales) de lo que da
                let subtipo: GUID = actual.GetGUID(&MF_MT_SUBTYPE)?;
                if e.code() != MF_E_INVALIDMEDIATYPE || subtipo != MFAudioFormat_AAC || canales != 1 {
                    return Err(e);
                }
                pedir(2, hz * 2)?;
            }
            let formato = formato_actual(&lector)?;
            let duracion = lector.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION);
            let duracion = duracion.map(|v| v.Anonymous.Anonymous.Anonymous.uhVal).unwrap_or(0);
            let largo = (duracion as u128 * formato.bytes_por_segundo() as u128 / 10_000_000) as u64;
            Ok(Self { bloque: None, lector, formato, largo, pos: 0, acabado: false, corte })
        }
    }

    fn roto(&self) -> bool {
        self.corte.as_ref().is_some_and(|c| c.roto())
    }

    fn siguiente(&mut self) -> Result<(), Error> {
        self.bloque = None;
        while self.bloque.is_none() && !self.acabado {
            let (mut banderas, mut muestra) = (0u32, None);
            let r = unsafe { self.lector.ReadSample(PISTA, 0, None, Some(&mut banderas), None, Some(&mut muestra)) };
            if let Err(e) = r {
                return Err(if self.roto() { Error::Cortado } else { error(e) });
            }
            if banderas & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err(if self.roto() { Error::Cortado } else { Error::Ilegible("datos dañados".into()) });
            }
            if banderas & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0
                && unsafe { formato_actual(&self.lector) }.map_err(error)? != self.formato
            {
                return Err(Error::Ilegible("el formato cambia a mitad de la canción".into()));
            }
            if banderas & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                self.acabado = true;
            }
            if let Some(m) = muestra {
                let b = Bloque::nuevo(&m).map_err(error)?;
                if b.largo > 0 {
                    self.bloque = Some(b);
                }
            }
        }
        Ok(())
    }
}

unsafe fn formato_actual(lector: &IMFSourceReader) -> windows::core::Result<Formato> {
    let t = lector.GetCurrentMediaType(PISTA)?;
    let subtipo = t.GetGUID(&MF_MT_SUBTYPE)?;
    let bits = t.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE)?;
    let canales = t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?;
    let hz = t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
    if canales == 0 || canales > 32 || hz == 0 || !matches!(bits, 8 | 16 | 24 | 32) {
        return Err(MF_E_INVALIDMEDIATYPE.into());
    }
    Ok(Formato { hz, canales: canales as u16, bits: bits as u16, flotante: subtipo == MFAudioFormat_Float })
}

impl Lector for LectorMf {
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
        if self.bloque.as_ref().is_none_or(|b| b.usado >= b.largo) {
            self.siguiente()?;
        }
        Ok(self.bloque.as_ref().map(|b| b.resto()).unwrap_or(&[]))
    }
    fn consumir(&mut self, n: usize) {
        if let Some(b) = &mut self.bloque {
            let n = n.min(b.largo - b.usado);
            b.usado += n;
            self.pos += n as u64;
        }
    }
    fn cortado(&self) -> bool {
        self.roto()
    }
}

