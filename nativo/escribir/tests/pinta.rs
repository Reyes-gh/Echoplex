use escribir::*;
use windows::core::w;
use windows::Win32::Graphics::{Direct2D::{Common::*, *}, DirectWrite::*, Imaging::*, Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM};
use windows::Win32::System::Com::*;

/// Pinta en una imagen en memoria: texto, selección al 40 % y cursor de 1 px.
#[test]
fn pinta_en_memoria() { unsafe {
    CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
    let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
    let mapa = wic.CreateBitmap(100, 30, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad).unwrap();
    let f: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
    let p = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
    let d = f.CreateWicBitmapRenderTarget(&mapa, &p).unwrap();
    let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
    let l = dw.CreateTextFormat(w!("Segoe UI"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 14.0, w!("es-es")).unwrap();
    let mut e = Editor::nuevo(Opciones::default(), Box::new(move |t: &[u16], a: f32| dw.CreateTextLayout(t, &l, a, 1e6)), Box::new(PortapapelesFalso::default()));
    let color = |r, g, b| d.CreateSolidColorBrush(&D2D1_COLOR_F { r, g, b, a: 1.0 }, None).unwrap();
    let (negro, rojo, azul) = (color(0.0, 0.0, 0.0), color(1.0, 0.0, 0.0), color(0.0, 0.0, 1.0));
    let t = Tinta { texto: &negro, cursor: &rojo, seleccion: &azul };
    let pinta = |e: &mut Editor, ahora| {
        d.BeginDraw();
        d.Clear(Some(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }));
        e.pinta(&d, (0.0, 0.0, 100.0, 30.0), &t, ahora);
        d.EndDraw(None, None).unwrap();
        let mut px = vec![0u8; 100 * 30 * 4];
        mapa.CopyPixels(std::ptr::null(), 400, &mut px).unwrap();
        px
    };
    let hay = |px: &[u8], bgr: [u8; 3]| px.chunks(4).filter(|c| c[..3] == bgr).count();
    e.pon_foco(true);
    e.parpadeo = Some(500);
    e.pon_texto("hola");
    let rojo_px = [0, 0, 255];
    assert!((14..25).contains(&hay(&pinta(&mut e, 0), rojo_px)), "cursor de 1 px");
    assert_eq!(hay(&pinta(&mut e, 600), rojo_px), 0, "apagado en el segundo medio periodo");
    let n = e.maquetas;
    e.selecciona_todo();
    let px = pinta(&mut e, 700);
    assert!(hay(&px, [255, 153, 153]) > 100, "azul al 40 % sobre blanco");
    assert_eq!(azul.GetOpacity(), 1.0);
    assert_eq!(e.maquetas, n);
} }
