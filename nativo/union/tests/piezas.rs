use union_echoplex::imagenes::{Imagen, misma, mosaico};
use union_echoplex::remuestreo::formato_mp3;

fn lisa(ancho: u32, alto: u32, color: [u8; 3]) -> Imagen {
    Imagen { ancho, alto, pixeles: color.repeat((ancho * alto) as usize) }
}
fn en(i: &Imagen, x: u32, y: u32) -> [u8; 3] {
    i.pixeles[((y * i.ancho + x) * 3) as usize..][..3].try_into().unwrap()
}

#[test]
fn mosaicos() {
    let c = [[200, 0, 0], [0, 200, 0], [0, 0, 200], [90, 90, 90]];
    let de = |n: usize| mosaico(&c[..n].iter().map(|c| lisa(64, 40, *c)).collect::<Vec<_>>(), 201).unwrap();
    let m = de(4);
    assert_eq!([en(&m, 5, 5), en(&m, 195, 5), en(&m, 5, 195), en(&m, 195, 195)], c);
    let m = de(2);
    assert_eq!([en(&m, 5, 5), en(&m, 195, 195)], [c[0], c[1]]);
    assert!(en(&m, 100, 100).iter().all(|v| *v > 230), "la línea entre las dos");
    let m = de(3);
    assert_eq!([en(&m, 5, 5), en(&m, 90, 100), en(&m, 195, 195)], [c[0], c[1], c[2]]);
    // franjas de la misma superficie
    let n = |k: usize| m.pixeles.chunks_exact(3).filter(|p| **p == c[k]).count() as f64;
    assert!((n(0) / n(1) - 1.0).abs() < 0.06 && (n(0) / n(2) - 1.0).abs() < 0.03, "{} {} {}", n(0), n(1), n(2));
}

#[test]
fn huellas_y_jpeg() {
    let a = lisa(300, 200, [10, 120, 240]);
    let j = a.a_jpeg(0.88).unwrap();
    let b = Imagen::abrir(&j, 150).unwrap();
    assert_eq!((b.ancho, b.alto), (150, 100));
    assert!(misma(&a.huella().unwrap(), &b.huella().unwrap()));
    assert!(!misma(&a.huella().unwrap(), &lisa(10, 10, [250; 3]).huella().unwrap()));
    assert!(Imagen::abrir(b"esto no es una imagen", 100).is_none());
}

#[test]
fn formatos() {
    let de = |hz, canales| {
        let f = formato_mp3(&audio::formato::Formato { hz, canales, bits: 24, flotante: false });
        (f.hz, f.canales, f.bits)
    };
    assert_eq!([de(96000, 6), de(88200, 1), de(22050, 2)], [(48000, 2, 16), (44100, 1, 16), (44100, 2, 16)]);
}
