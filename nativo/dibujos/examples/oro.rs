//! Saca a PNG cada control quieto, sobre WARP con nivel 9_1, como el banco de C#. Uso: oro <carpeta del banco>
use dibujos::*;
use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, HMODULE};
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_9_1};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::{Common::DXGI_FORMAT_B8G8R8A8_UNORM, IDXGIDevice};
use windows::Win32::Graphics::Imaging::{D2D::IWICImagingFactory2, *};
use windows::Win32::System::Com::*;

struct Banco {
    dc: ID2D1DeviceContext,
    wic: IWICImagingFactory2,
    dir: String,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}

fn rgb(r: u8, g: u8, b: u8) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: 1.0 }
}

impl Banco {
    unsafe fn guarda(&self, nombre: &str, w: u32, h: u32, fondo: u8, pinta: impl FnOnce(&ID2D1DeviceContext) -> Result<()>) -> Result<()> {
        let props = |opciones| D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: opciones,
            ..Default::default()
        };
        let tam = D2D_SIZE_U { width: w, height: h };
        let b = self.dc.CreateBitmap(tam, None, 0, &props(D2D1_BITMAP_OPTIONS_TARGET))?;
        self.dc.SetTarget(&b);
        self.dc.BeginDraw();
        self.dc.Clear(Some(&rgb(fondo, fondo, fondo)));
        pinta(&self.dc)?;
        self.dc.EndDraw(None, None)?;
        let lee = self.dc.CreateBitmap(tam, None, 0, &props(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW))?;
        lee.CopyFromBitmap(None, &b, None)?;
        let m = lee.Map(D2D1_MAP_OPTIONS_READ)?;
        let datos = std::slice::from_raw_parts(m.bits, (m.pitch * h) as usize);
        let f = self.wic.CreateStream()?;
        f.InitializeFromFilename(&HSTRING::from(format!("{}\\rs\\{nombre}.png", self.dir)), GENERIC_WRITE.0)?;
        let enc = self.wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        enc.Initialize(&f, WICBitmapEncoderNoCache)?;
        let mut marco = None;
        enc.CreateNewFrame(&mut marco, std::ptr::null_mut())?;
        let marco = marco.unwrap();
        marco.Initialize(None)?;
        marco.SetSize(w, h)?;
        let mut formato = GUID_WICPixelFormat32bppBGRA;
        marco.SetPixelFormat(&mut formato)?;
        marco.WritePixels(h, m.pitch, datos)?;
        marco.Commit()?;
        enc.Commit()?;
        lee.Unmap()
    }

    unsafe fn carga(&self, ruta: &str) -> Result<ID2D1Bitmap> {
        let d = self.wic.CreateDecoderFromFilename(&HSTRING::from(ruta), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let c = self.wic.CreateFormatConverter()?;
        c.Initialize(&d.GetFrame(0)?, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        self.dc.CreateBitmapFromWicBitmap(&c, None)?.cast()
    }
}

fn main() -> Result<()> {
    let dir = std::env::args().nth(1).expect("carpeta del banco");
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let mut d3d = None;
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, Some(&[D3D_FEATURE_LEVEL_9_1]), D3D11_SDK_VERSION, Some(&mut d3d), None, None)?;
        let fabrica: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dc = fabrica.CreateDevice(&d3d.unwrap().cast::<IDXGIDevice>()?)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let banco = Banco { dc, wic: CoCreateInstance(&CLSID_WICImagingFactory2, None, CLSCTX_INPROC_SERVER)?, dir };
        std::fs::create_dir_all(format!("{}\\rs", banco.dir)).ok();
        let portada = banco.carga(&format!("{}\\portada.png", banco.dir))?;
        let acento = [0, 191, 255];

        for (n, w, h) in [("", 304, 214), ("2x", 608, 428)] {
            for (e, suena) in [("pausa", false), ("suena", true)] {
                let mut v = Vinilo::nuevo();
                v.pon_portada(Some(portada.clone()), acento);
                v.se_mueve(false, 0.0);
                v.gira(suena, false, 0.0);
                banco.guarda(&format!("vinilo_{e}{n}"), w, h, 0x19, |dc| v.pinta(dc, rect(0.0, 0.0, w as f32, h as f32)))?;
            }
        }
        let mut v = Vinilo::nuevo();
        v.pon_portada(Some(portada.clone()), acento);
        v.gira(true, false, 0.0);
        v.avanza(200.0); // 40 grados
        banco.guarda("vinilo_40g", 304, 214, 0x19, |dc| v.pinta(dc, rect(0.0, 0.0, 304.0, 214.0)))?;
        let mut v = Vinilo::nuevo();
        banco.guarda("vinilo_sin", 304, 214, 0x19, |dc| v.pinta(dc, rect(0.0, 0.0, 304.0, 214.0)))?;

        let picos: Vec<f32> = (0..500).map(|i| (0.15 + 0.85 * ((i as f64 * 0.031).sin() * (i as f64 * 0.0071).cos()).abs()) as f32).collect();
        let mut onda = Onda::nueva();
        onda.pon_picos(&picos);
        onda.progreso(0.4);
        // una primera pasada fija el ancho, como en la app
        banco.guarda("onda", 400, 22, 0x19, |dc| onda.pinta(dc, rect(0.0, 0.0, 400.0, 22.0), rgb(0x23, 0x83, 0xE2), rgb(0x3A, 0x3A, 0x3A)))?;

        let mut barras = Barras::nuevas();
        banco.guarda("barras", 12, 12, 0x19, |dc| barras.pinta(dc, rect(0.0, 0.0, 12.0, 12.0), rgb(0x23, 0x83, 0xE2)))?;

        let mut b = PortadaBorrosa::nueva();
        b.pon_portada(Some(portada.clone()));
        banco.guarda("borrosa", 640, 310, 0x19, |dc| b.pinta(dc, rect(0.0, 0.0, 640.0, 310.0)))?;
        b.pon_portada(Some(portada.clone()));
        banco.guarda("borrosa_margen", 520, 190, 0x19, |dc| b.pinta(dc, rect(-60.0, -60.0, 640.0, 310.0)))?;

        let colores = [[200, 60, 120], [40, 140, 220], [240, 180, 40]];
        for (nombre, ms) in [("aurora", None), ("aurora_5s", Some(5000.0))] {
            let mut a = Aurora::nueva();
            a.colores(&colores, 92, false, 0.0);
            a.animada(ms.is_some());
            a.corre(true, 0.0);
            a.avanza(ms.unwrap_or(0.0));
            banco.guarda(nombre, 1000, 700, 0x19, |dc| a.pinta(dc, rect(0.0, 0.0, 1000.0, 700.0)))?;
        }
    }
    Ok(())
}
