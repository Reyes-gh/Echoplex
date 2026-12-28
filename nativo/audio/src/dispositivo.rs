//! La tarjeta de sonido. Lo que usa el motor son los tres `trait` de aquí; los de verdad van por WASAPI ([`Wasapi`]) y las
//! pruebas ponen los suyos.

use crate::evento::Evento;
use crate::formato::Formato;
use std::fmt;
use std::sync::OnceLock;
use std::time::Duration;
use windows::core::{implement, s, w, HSTRING, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{HANDLE, PROPERTYKEY};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, STGM_READ};
use windows::Win32::System::Variant::VT_LPWSTR;

#[derive(Clone, Debug, PartialEq)]
pub struct Dispositivo {
    pub id: String,
    pub nombre: String,
    pub predeterminado: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FalloSalida {
    /// No hay ninguna salida de audio activa: con otra canción pasaría lo mismo.
    NoHay,
    /// El dispositivo elegido no está.
    NoDisponible,
    /// Ha desaparecido mientras sonaba (se apagaron los cascos…) o Windows lo ha reiniciado.
    Desaparecido,
    EnUso,
    ExclusivoProhibido,
    FormatoNoAdmitido,
    Otro(String),
}

impl fmt::Display for FalloSalida {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            FalloSalida::NoHay => "no hay ninguna salida de audio activa",
            FalloSalida::NoDisponible => "el dispositivo elegido ya no está disponible",
            FalloSalida::Desaparecido => "el dispositivo ha desaparecido",
            FalloSalida::EnUso => "otro programa está usando el dispositivo en exclusivo",
            FalloSalida::ExclusivoProhibido => "el modo exclusivo está desactivado en Windows",
            FalloSalida::FormatoNoAdmitido => "el dispositivo no admite este formato",
            FalloSalida::Otro(m) => m,
        })
    }
}

/// Cómo se le entrega el sonido a la tarjeta.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FormatoSalida {
    pub hz: u32,
    pub canales: u16,
    /// Bits de cada muestra con su relleno, y los que valen.
    pub bits: u16,
    pub validos: u16,
    pub flotante: bool,
    /// Qué altavoz es cada canal.
    pub mascara: u32,
}

impl FormatoSalida {
    /// La salida normal: coma flotante de 32 bits, como mezcla Windows.
    pub fn compartido(f: &Formato) -> Self {
        Self { hz: f.hz, canales: f.canales, bits: 32, validos: 32, flotante: true, mascara: mascara(f.canales) }
    }

    /// Bit a bit, los formatos que no pierden nada, del más fiel al más ancho. Muchas tarjetas solo aceptan 24 bits dentro
    /// de un contenedor de 32, no empaquetados en 3 bytes ni 32 bits completos.
    pub fn exclusivos(f: &Formato) -> Vec<Self> {
        let nuevo = |bits, validos, flotante| Self { hz: f.hz, canales: f.canales, bits, validos, flotante, mascara: mascara(f.canales) };
        let mut v = match (f.flotante, f.bits) {
            (true, _) => vec![nuevo(32, 32, true), nuevo(32, 24, false), nuevo(24, 24, false)],
            (_, 16) => vec![nuevo(16, 16, false), nuevo(24, 24, false), nuevo(32, 24, false), nuevo(32, 32, false), nuevo(32, 32, true)],
            (_, 24) => vec![nuevo(24, 24, false), nuevo(32, 24, false), nuevo(32, 32, false), nuevo(32, 32, true)],
            (_, 32) => vec![nuevo(32, 32, false)],
            _ => vec![],
        };
        if f.canales == 1 {
            // en mono unos controladores esperan «central» y otros «izquierdo»
            v = v.into_iter().flat_map(|x| [x, Self { mascara: 1, ..x }]).collect();
        }
        v
    }

    pub fn trama(&self) -> usize {
        self.canales as usize * self.bits as usize / 8
    }
}

fn mascara(canales: u16) -> u32 {
    match canales {
        1 => 0x4,
        2 => 0x3,
        3 => 0x7,
        4 => 0x33,
        5 => 0x37,
        6 => 0x3F,
        7 => 0x70F,
        8 => 0x63F,
        _ => 0,
    }
}

pub trait Sistema: Send + Sync {
    /// El dispositivo con ese identificador, o el predeterminado de Windows. Puede tardar.
    fn equipo(&self, id: Option<&str>) -> Result<Box<dyn Equipo>, FalloSalida>;
    /// Avisa cuando cambia la salida predeterminada, hasta que se suelte lo que devuelve.
    fn vigilar(&self, cambio: Box<dyn Fn() + Send + Sync>) -> Option<Box<dyn Send>>;
}

pub trait Equipo: Send + Sync {
    fn nombre(&self) -> String;
    fn admite_exclusivo(&self, f: &FormatoSalida) -> Result<bool, FalloSalida>;
    fn abrir(&self, f: &FormatoSalida, exclusivo: bool) -> Result<Box<dyn Corriente>, FalloSalida>;
}

/// El sonido que va saliendo. Se usa siempre desde el hilo de audio que lo abrió.
pub trait Corriente {
    /// Espera a que la tarjeta pida más o a que llegue una orden.
    fn esperar(&mut self, orden: &Evento) -> Result<(), FalloSalida>;
    /// Entrega lo que quepa ahora: `llenar` recibe la memoria de la tarjeta y dice cuántos bytes ha puesto (lo que falte es
    /// silencio).
    fn servir(&mut self, llenar: &mut dyn FnMut(&mut [u8]) -> usize) -> Result<(), FalloSalida>;
    /// Tras la última entrega: ¿ha sonado ya todo?
    fn vacia(&mut self) -> Result<bool, FalloSalida>;
    fn arrancar(&mut self) -> Result<(), FalloSalida>;
    fn parar(&mut self);
    fn volumen(&mut self, volumen: f32, mudo: bool);
}

// ---------- WASAPI ----------

fn fallo(e: windows::core::Error) -> FalloSalida {
    match e.code() {
        AUDCLNT_E_DEVICE_INVALIDATED | AUDCLNT_E_RESOURCES_INVALIDATED | AUDCLNT_E_SERVICE_NOT_RUNNING => FalloSalida::Desaparecido,
        AUDCLNT_E_DEVICE_IN_USE => FalloSalida::EnUso,
        AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED => FalloSalida::ExclusivoProhibido,
        AUDCLNT_E_UNSUPPORTED_FORMAT => FalloSalida::FormatoNoAdmitido,
        c => FalloSalida::Otro(format!("{} (0x{:08X})", e.message().trim(), c.0)),
    }
}

fn enumerador() -> windows::core::Result<IMMDeviceEnumerator> {
    crate::com::asegurar();
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

unsafe fn id_de(d: &IMMDevice) -> windows::core::Result<String> {
    let p = d.GetId()?;
    let s = p.to_string().unwrap_or_default();
    windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
    Ok(s)
}

fn nombre_de(d: &IMMDevice) -> String {
    let leer = || unsafe {
        let v = d.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName as *const PROPERTYKEY)?;
        let dentro = &v.Anonymous.Anonymous;
        Ok::<_, windows::core::Error>(if dentro.vt == VT_LPWSTR { dentro.Anonymous.pwszVal.to_string().ok() } else { None })
    };
    leer().ok().flatten().unwrap_or_else(|| "dispositivo de audio".into())
}

/// Las salidas de audio conectadas, para elegir la de bit a bit. Puede tardar: fuera de la interfaz.
pub fn dispositivos() -> Vec<Dispositivo> {
    let listar = || unsafe {
        let en = enumerador()?;
        let predeterminado = en.GetDefaultAudioEndpoint(eRender, eMultimedia).and_then(|d| id_de(&d)).unwrap_or_default();
        let todos = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let mut v = Vec::new();
        for i in 0..todos.GetCount()? {
            let Ok(d) = todos.Item(i) else { continue };
            let Ok(id) = id_de(&d) else { continue };
            v.push(Dispositivo { predeterminado: id == predeterminado, nombre: nombre_de(&d), id });
        }
        Ok::<_, windows::core::Error>(v)
    };
    listar().unwrap_or_default()
}

/// Las salidas de verdad.
pub struct Wasapi;

impl Sistema for Wasapi {
    fn equipo(&self, id: Option<&str>) -> Result<Box<dyn Equipo>, FalloSalida> {
        let falta = if id.is_some() { FalloSalida::NoDisponible } else { FalloSalida::NoHay };
        let buscar = || unsafe {
            let en = enumerador()?;
            let d = match id {
                Some(id) => en.GetDevice(&HSTRING::from(id))?,
                None => en.GetDefaultAudioEndpoint(eRender, eMultimedia)?,
            };
            let activo = d.GetState()? == DEVICE_STATE_ACTIVE;
            Ok::<_, windows::core::Error>((d, activo))
        };
        match buscar() {
            Ok((d, true)) => Ok(Box::new(EquipoWasapi(d))),
            Ok((d, _)) if id.is_some() => Err(FalloSalida::Otro(format!("«{}» no está conectado", nombre_de(&d)))),
            _ => Err(falta),
        }
    }

    fn vigilar(&self, cambio: Box<dyn Fn() + Send + Sync>) -> Option<Box<dyn Send>> {
        let en = enumerador().ok()?;
        let cliente: IMMNotificationClient = Vigia(cambio).into();
        unsafe { en.RegisterEndpointNotificationCallback(&cliente).ok()? };
        Some(Box::new(Vigilancia(en, cliente)))
    }
}

struct Vigilancia(IMMDeviceEnumerator, IMMNotificationClient);
// SAFETY: objetos de Windows que valen desde cualquier hilo MTA
unsafe impl Send for Vigilancia {}
impl Drop for Vigilancia {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.UnregisterEndpointNotificationCallback(&self.1);
        }
    }
}

#[implement(IMMNotificationClient)]
struct Vigia(Box<dyn Fn() + Send + Sync>);

impl IMMNotificationClient_Impl for Vigia_Impl {
    fn OnDefaultDeviceChanged(&self, flujo: EDataFlow, papel: ERole, _: &PCWSTR) -> windows::core::Result<()> {
        if flujo == eRender && papel == eMultimedia {
            (self.0)();
        }
        Ok(())
    }
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> windows::core::Result<()> {
        Ok(())
    }
}

struct EquipoWasapi(IMMDevice);
// SAFETY: vale desde cualquier hilo MTA
unsafe impl Send for EquipoWasapi {}
unsafe impl Sync for EquipoWasapi {}

fn formato_windows(f: &FormatoSalida) -> WAVEFORMATEXTENSIBLE {
    let bloque = f.trama() as u16;
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
            nChannels: f.canales,
            nSamplesPerSec: f.hz,
            nAvgBytesPerSec: f.hz * bloque as u32,
            nBlockAlign: bloque,
            wBitsPerSample: f.bits,
            cbSize: 22,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 { wValidBitsPerSample: f.validos },
        dwChannelMask: f.mascara,
        SubFormat: if f.flotante { KSDATAFORMAT_SUBTYPE_IEEE_FLOAT } else { KSDATAFORMAT_SUBTYPE_PCM },
    }
}

/// 100 ms en la salida normal (lo que cambia se oye casi al momento) y 120 en exclusivo.
const BUFER_COMPARTIDO: i64 = 1_000_000;
const BUFER_EXCLUSIVO: i64 = 1_200_000;

impl Equipo for EquipoWasapi {
    fn nombre(&self) -> String {
        nombre_de(&self.0)
    }

    fn admite_exclusivo(&self, f: &FormatoSalida) -> Result<bool, FalloSalida> {
        let fmt = formato_windows(f);
        let hr = unsafe {
            let c: IAudioClient = self.0.Activate(CLSCTX_ALL, None).map_err(fallo)?;
            c.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &fmt.Format, None)
        };
        match hr.ok().map_err(fallo) {
            Ok(()) => Ok(hr.0 == 0),
            Err(e @ (FalloSalida::EnUso | FalloSalida::ExclusivoProhibido | FalloSalida::Desaparecido)) => Err(e),
            Err(_) => Ok(false),
        }
    }

    fn abrir(&self, f: &FormatoSalida, exclusivo: bool) -> Result<Box<dyn Corriente>, FalloSalida> {
        let fmt = formato_windows(f);
        let abrir = || unsafe {
            let mut c: IAudioClient = self.0.Activate(CLSCTX_ALL, None)?;
            if exclusivo {
                let iniciar = |c: &IAudioClient, t| {
                    c.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, t, t, &fmt.Format, None)
                };
                match iniciar(&c, BUFER_EXCLUSIVO) {
                    // la tarjeta pide un tamaño múltiplo de algo: dice cuál, y se vuelve a abrir con ese
                    Err(e) if e.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED => {
                        let t = (1e7 / f.hz as f64 * c.GetBufferSize()? as f64 + 0.5) as i64;
                        c = self.0.Activate(CLSCTX_ALL, None)?;
                        iniciar(&c, t)?;
                    }
                    r => r?,
                }
            } else {
                let banderas =
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
                c.Initialize(AUDCLNT_SHAREMODE_SHARED, banderas, BUFER_COMPARTIDO, 0, &fmt.Format, None)?;
            }
            let pide = Evento::nuevo()?;
            c.SetEventHandle(pide.handle())?;
            Ok(CorrienteWasapi {
                tramas: c.GetBufferSize()?,
                salida: c.GetService()?,
                volumen: if exclusivo { None } else { c.GetService().ok() },
                volumen_equipo: if exclusivo { self.0.Activate(CLSCTX_ALL, None).ok() } else { None },
                cliente: c,
                pide,
                trama: f.trama(),
                exclusivo,
                en_marcha: false,
                pedidas: 0,
                tras_fin: 0,
            })
        };
        abrir().map(|c| Box::new(c) as Box<dyn Corriente>).map_err(fallo)
    }
}

struct CorrienteWasapi {
    cliente: IAudioClient,
    salida: IAudioRenderClient,
    volumen: Option<IAudioStreamVolume>,
    volumen_equipo: Option<IAudioEndpointVolume>,
    pide: Evento,
    tramas: u32,
    trama: usize,
    exclusivo: bool,
    en_marcha: bool,
    /// En exclusivo se entrega un búfer entero cada vez que la tarjeta avisa, y solo entonces.
    pedidas: u32,
    tras_fin: u32,
}

impl CorrienteWasapi {
    fn hueco(&self) -> Result<u32, FalloSalida> {
        if self.exclusivo {
            return Ok(if self.pedidas > 0 || !self.en_marcha { self.tramas } else { 0 });
        }
        Ok(self.tramas.saturating_sub(unsafe { self.cliente.GetCurrentPadding() }.map_err(fallo)?))
    }
}

impl Corriente for CorrienteWasapi {
    fn esperar(&mut self, orden: &Evento) -> Result<(), FalloSalida> {
        // el límite, por si la tarjeta desaparece sin decir nada: preguntarle entonces da el error
        match Evento::esperar_uno(&[&self.pide, orden], Some(Duration::from_secs(1))) {
            Some(0) => self.pedidas = 1,
            Some(_) => {}
            None => {
                unsafe { self.cliente.GetCurrentPadding() }.map_err(fallo)?;
            }
        }
        Ok(())
    }

    fn servir(&mut self, llenar: &mut dyn FnMut(&mut [u8]) -> usize) -> Result<(), FalloSalida> {
        let hueco = self.hueco()?;
        if hueco < 10 {
            return Ok(());
        }
        self.pedidas = 0;
        unsafe {
            let p = self.salida.GetBuffer(hueco).map_err(fallo)?;
            // SAFETY: Windows da sitio para `hueco` tramas hasta ReleaseBuffer
            let destino = std::slice::from_raw_parts_mut(p, hueco as usize * self.trama);
            let puestos = llenar(destino).min(destino.len()) / self.trama * self.trama;
            // en compartido basta con entregar lo que hay (Windows pone el silencio); en exclusivo, siempre entero
            let tramas = if self.exclusivo {
                destino[puestos..].fill(0);
                hueco
            } else {
                (puestos / self.trama) as u32
            };
            self.salida.ReleaseBuffer(tramas, 0).map_err(fallo)
        }
    }

    fn vacia(&mut self) -> Result<bool, FalloSalida> {
        if !self.exclusivo {
            return Ok(unsafe { self.cliente.GetCurrentPadding() }.map_err(fallo)? == 0);
        }
        // dos búferes que se alternan: con dos de silencio detrás, el último de la canción ya ha sonado
        if self.pedidas > 0 {
            self.servir(&mut |_| 0)?;
            self.tras_fin += 1;
        }
        Ok(self.tras_fin >= 2)
    }

    fn arrancar(&mut self) -> Result<(), FalloSalida> {
        if !self.en_marcha {
            unsafe { self.cliente.Start() }.map_err(fallo)?;
            self.en_marcha = true;
        }
        Ok(())
    }

    fn parar(&mut self) {
        if self.en_marcha {
            unsafe {
                let _ = self.cliente.Stop();
            }
            self.en_marcha = false;
        }
    }

    fn volumen(&mut self, volumen: f32, mudo: bool) {
        unsafe {
            if let Some(v) = &self.volumen {
                // el de esta sesión, canal a canal
                let n = v.GetChannelCount().unwrap_or(0).min(32) as usize;
                let _ = v.SetAllVolumes(&[if mudo { 0.0 } else { volumen }; 32][..n]);
            }
            if let Some(v) = &self.volumen_equipo {
                // bit a bit: el de la tarjeta, sin tocar las muestras
                let _ = v.SetMasterVolumeLevelScalar(volumen, std::ptr::null());
                let _ = v.SetMute(mudo, std::ptr::null());
            }
        }
    }
}

impl Drop for CorrienteWasapi {
    fn drop(&mut self) {
        self.parar();
        unsafe {
            let _ = self.cliente.Reset();
        }
    }
}

/// El hilo actual apuntado al servicio de audio de Windows (MMCSS): va por delante de todo lo demás y no se queda sin turno
/// aunque el procesador esté ocupado. Se borra al soltarlo (si no, cada hilo dejaría un handle perdido).
pub(crate) struct Prioridad(HANDLE, Borrar);

type Apuntar = unsafe extern "system" fn(PCWSTR, *mut u32) -> HANDLE;
type Borrar = unsafe extern "system" fn(HANDLE) -> windows::core::BOOL;

/// None: sin el servicio, sigue con la prioridad normal.
pub(crate) fn prioridad_audio() -> Option<Prioridad> {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
    static AVRT: OnceLock<Option<(Apuntar, Borrar)>> = OnceLock::new();
    let (apuntar, borrar) = (*AVRT.get_or_init(|| unsafe {
        let dll = LoadLibraryExW(w!("avrt.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let a = GetProcAddress(dll, s!("AvSetMmThreadCharacteristicsW"))?;
        let b = GetProcAddress(dll, s!("AvRevertMmThreadCharacteristics"))?;
        // SAFETY: son sus firmas según la documentación de Windows
        Some((
            std::mem::transmute::<unsafe extern "system" fn() -> isize, Apuntar>(a),
            std::mem::transmute::<unsafe extern "system" fn() -> isize, Borrar>(b),
        ))
    }))?;
    let mut tarea = 0;
    let h = unsafe { apuntar(w!("Pro Audio"), &mut tarea) };
    (!h.0.is_null()).then_some(Prioridad(h, borrar))
}

impl Drop for Prioridad {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.1)(self.0);
        }
    }
}
