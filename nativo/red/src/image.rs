//! Imágenes con WIC, el decodificador que trae Windows: reducir las carátulas grandes y pasar a PNG las que Discord no
//! enseña.

use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, IPropertyBag2, PROPBAG2};
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, HSTRING, Interface, Result};

/// COM en este hilo mientras haga falta (si el hilo ya lo tenía de otra manera, vale igual).
struct Com(bool);
impl Com {
    fn new() -> Self {
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// Las grandes, a JPEG de 640 px de ancho; las pequeñas, o las que Windows no sepa decodificar, tal cual.
pub(crate) fn shrink(bytes: Vec<u8>, keep_as_is: usize, max_width: u32) -> Vec<u8> {
    if bytes.len() <= keep_as_is {
        return bytes;
    }
    match convert(&bytes, Some(max_width), &GUID_ContainerFormatJpeg) {
        Ok(small) if !small.is_empty() && small.len() < bytes.len() => small,
        _ => bytes,
    }
}

/// A PNG, que no pierde nada, con su tamaño original.
pub(crate) fn to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    convert(bytes, None, &GUID_ContainerFormatPng).ok()
}

fn convert(bytes: &[u8], max_width: Option<u32>, format: &GUID) -> Result<Vec<u8>> {
    let _com = Com::new();
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let input = wic.CreateStream()?;
        input.InitializeFromMemory(bytes)?;
        let decoder = wic.CreateDecoderFromStream(&input, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let mut source: IWICBitmapSource = frame.cast()?;
        if let Some(max) = max_width.filter(|&m| w > m) {
            // el reductor le pide al JPEG que se decodifique ya en pequeño: ni memoria ni tiempo para el tamaño entero
            h = ((h as u64 * max as u64 + w as u64 / 2) / w as u64).max(1) as u32;
            w = max;
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&source, w, h, WICBitmapInterpolationModeFant)?;
            source = scaler.cast()?;
        }
        let jpeg = *format == GUID_ContainerFormatJpeg;
        let mut pixels = if jpeg { GUID_WICPixelFormat24bppBGR } else { GUID_WICPixelFormat32bppBGRA };
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(&source, &pixels, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;

        let output = CreateStreamOnHGlobal(Default::default(), true)?;
        let encoder = wic.CreateEncoder(format, std::ptr::null())?;
        encoder.Initialize(&output, WICBitmapEncoderNoCache)?;
        let mut out_frame = None;
        let mut options: Option<IPropertyBag2> = None;
        encoder.CreateNewFrame(&mut out_frame, &mut options)?;
        let out_frame = out_frame.ok_or_else(windows::core::Error::empty)?;
        if let (true, Some(bag)) = (jpeg, &options) {
            let name = HSTRING::from("ImageQuality");
            let option = PROPBAG2 { pstrName: windows::core::PWSTR(name.as_ptr() as *mut u16), ..Default::default() };
            bag.Write(1, &option, &VARIANT::from(0.9f32))?;
        }
        out_frame.Initialize(options.as_ref())?;
        out_frame.SetSize(w, h)?;
        out_frame.SetPixelFormat(&mut pixels)?;
        out_frame.WriteSource(&converter, std::ptr::null())?;
        out_frame.Commit()?;
        encoder.Commit()?;

        let mut stat = STATSTG::default();
        output.Stat(&mut stat, STATFLAG_NONAME)?;
        let mut data = vec![0u8; stat.cbSize as usize];
        output.Seek(0, STREAM_SEEK_SET, None)?;
        let mut read = 0;
        output.Read(data.as_mut_ptr() as *mut _, data.len() as u32, Some(&mut read)).ok()?;
        data.truncate(read as usize);
        Ok(data)
    }
}
