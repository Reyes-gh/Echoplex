//! Imágenes con WIC, el decodificador que trae Windows: reducir carátulas, montar los mosaicos y pasarlas a JPEG.

use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, IPropertyBag2, PROPBAG2};
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, HSTRING, Interface, Result};

/// Una imagen abierta: BGR, 3 bytes por píxel, sin relleno.
pub struct Imagen {
    pub ancho: u32,
    pub alto: u32,
    pub pixeles: Vec<u8>,
}

fn fabrica() -> Result<IWICImagingFactory> {
    audio::com::asegurar();
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

unsafe fn copiar(wic: &IWICImagingFactory, de: &IWICBitmapSource, formato: &GUID, bytes: u32) -> Result<Imagen> {
    unsafe {
        let c = wic.CreateFormatConverter()?;
        c.Initialize(de, formato, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let (mut ancho, mut alto) = (0, 0);
        c.GetSize(&mut ancho, &mut alto)?;
        let mut pixeles = vec![0; (ancho * alto * bytes) as usize];
        c.CopyPixels(std::ptr::null(), ancho * bytes, &mut pixeles)?;
        Ok(Imagen { ancho, alto, pixeles })
    }
}

impl Imagen {
    /// Con `px` de ancho como mucho (nunca se agranda); None si Windows no la entiende.
    pub fn abrir(bytes: &[u8], px: u32) -> Option<Self> {
        let abrir = || unsafe {
            let wic = fabrica()?;
            let entrada = wic.CreateStream()?;
            entrada.InitializeFromMemory(bytes)?;
            let marco = wic.CreateDecoderFromStream(&entrada, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
            let (mut w, mut h) = (0, 0);
            marco.GetSize(&mut w, &mut h)?;
            let mut fuente: IWICBitmapSource = marco.cast()?;
            if px > 0 && w > px {
                let r = wic.CreateBitmapScaler()?;
                r.Initialize(&fuente, px, ((h as u64 * px as u64 + w as u64 / 2) / w as u64).max(1) as u32, WICBitmapInterpolationModeFant)?;
                fuente = r.cast()?;
            }
            copiar(&wic, &fuente, &GUID_WICPixelFormat24bppBGR, 3)
        };
        abrir().ok().filter(|i: &Imagen| i.ancho > 0 && i.alto > 0)
    }

    unsafe fn wic(&self, wic: &IWICImagingFactory) -> Result<IWICBitmapSource> {
        unsafe { wic.CreateBitmapFromMemory(self.ancho, self.alto, &GUID_WICPixelFormat24bppBGR, self.ancho * 3, &self.pixeles)?.cast() }
    }

    /// 8×8 grises, para saber si dos carátulas son la misma.
    pub fn huella(&self) -> Option<Vec<u8>> {
        let hacer = || unsafe {
            let wic = fabrica()?;
            let r = wic.CreateBitmapScaler()?;
            r.Initialize(&self.wic(&wic)?, 8, 8, WICBitmapInterpolationModeFant)?;
            copiar(&wic, &r.cast()?, &GUID_WICPixelFormat8bppGray, 1)
        };
        hacer().ok().map(|i: Imagen| i.pixeles)
    }

    /// Que llene un cuadrado de ese lado, recortando lo que sobre por el centro.
    fn llenar(&self, lado: u32) -> Option<Vec<u8>> {
        let hacer = || unsafe {
            let wic = fabrica()?;
            let k = (lado as f64 / self.ancho as f64).max(lado as f64 / self.alto as f64);
            let (w, h) = (((self.ancho as f64 * k).round() as u32).max(lado), ((self.alto as f64 * k).round() as u32).max(lado));
            let r = wic.CreateBitmapScaler()?;
            r.Initialize(&self.wic(&wic)?, w, h, WICBitmapInterpolationModeFant)?;
            let c = wic.CreateBitmapClipper()?;
            c.Initialize(&r, &WICRect { X: ((w - lado) / 2) as i32, Y: ((h - lado) / 2) as i32, Width: lado as i32, Height: lado as i32 })?;
            copiar(&wic, &c.cast()?, &GUID_WICPixelFormat24bppBGR, 3)
        };
        hacer().ok().map(|i: Imagen| i.pixeles)
    }

    pub fn a_jpeg(&self, calidad: f32) -> Option<Vec<u8>> {
        let hacer = || unsafe {
            let wic = fabrica()?;
            let salida = CreateStreamOnHGlobal(Default::default(), true)?;
            let cod = wic.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
            cod.Initialize(&salida, WICBitmapEncoderNoCache)?;
            let (mut marco, mut opciones) = (None, None::<IPropertyBag2>);
            cod.CreateNewFrame(&mut marco, &mut opciones)?;
            let marco = marco.ok_or_else(windows::core::Error::empty)?;
            if let Some(o) = &opciones {
                let nombre = HSTRING::from("ImageQuality");
                let p = PROPBAG2 { pstrName: windows::core::PWSTR(nombre.as_ptr() as *mut u16), ..Default::default() };
                o.Write(1, &p, &VARIANT::from(calidad))?;
            }
            marco.Initialize(opciones.as_ref())?;
            marco.SetSize(self.ancho, self.alto)?;
            marco.SetPixelFormat(&mut { GUID_WICPixelFormat24bppBGR })?;
            marco.WritePixels(self.alto, self.ancho * 3, &self.pixeles)?;
            marco.Commit()?;
            cod.Commit()?;
            let mut s = STATSTG::default();
            salida.Stat(&mut s, STATFLAG_NONAME)?;
            let mut v = vec![0u8; s.cbSize as usize];
            salida.Seek(0, STREAM_SEEK_SET, None)?;
            let mut n = 0;
            salida.Read(v.as_mut_ptr().cast(), v.len() as u32, Some(&mut n)).ok()?;
            v.truncate(n as usize);
            Ok::<_, windows::core::Error>(v)
        };
        hacer().ok().filter(|v| !v.is_empty())
    }
}

/// La misma carátula en dos ediciones (o en Disc 1 y Disc 2) cuenta como una.
pub fn misma(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).map(|(x, y)| x.abs_diff(*y) as f64).sum::<f64>() / (a.len() as f64) < 14.0
}

/// Mosaico cuadrado: 2 o 3 portadas en franjas diagonales de igual superficie con una línea clara entre ellas, 4 en cuadrícula.
pub fn mosaico(v: &[Imagen], lado: u32) -> Option<Imagen> {
    let l = lado as usize;
    let mut pixeles = vec![0u8; l * l * 3];
    if v.len() >= 4 {
        let medio = l / 2;
        for (i, img) in v[..4].iter().enumerate() {
            let (x0, y0) = (i % 2 * medio, i / 2 * medio);
            let grande = l - medio;
            let p = img.llenar(grande as u32)?;
            for y in 0..grande.min(l - y0) {
                let n = grande.min(l - x0) * 3;
                pixeles[((y0 + y) * l + x0) * 3..][..n].copy_from_slice(&p[y * grande * 3..][..n]);
            }
        }
        return Some(Imagen { ancho: lado, alto: lado, pixeles });
    }
    // cortes a 45° (rectas x + y = c)
    let s = lado as f64;
    let t = s * (2.0f64 / 3.0).sqrt();
    let cortes = if v.len() == 2 { vec![s] } else { vec![t, 2.0 * s - t] };
    let grueso = if s < 128.0 { s / 21.0 } else { s / 110.0 };
    let llenas: Vec<Vec<u8>> = v.iter().map(|i| i.llenar(lado)).collect::<Option<_>>()?;
    for y in 0..l {
        for x in 0..l {
            let c = (x + y) as f64 + 1.0; // el centro del píxel
            let i = cortes.iter().filter(|k| c > **k).count();
            let en = (y * l + x) * 3;
            // distancia a la línea más cercana, con el borde suavizado
            let d = cortes.iter().map(|k| (c - k).abs() / std::f64::consts::SQRT_2).fold(f64::MAX, f64::min);
            let a = (grueso / 2.0 - d + 0.5).clamp(0.0, 1.0) * 235.0 / 255.0;
            for k in 0..3 {
                let p = llenas[i][en + k] as f64;
                pixeles[en + k] = (p + (255.0 - p) * a).round() as u8;
            }
        }
    }
    Some(Imagen { ancho: lado, alto: lado, pixeles })
}
