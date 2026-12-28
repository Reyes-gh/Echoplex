use escribir::*;
use std::{cell::RefCell, rc::Rc};
use windows::core::w;
use windows::Win32::Graphics::DirectWrite::*;

const IZQ: u16 = 0x25; const DER: u16 = 0x27; const ARR: u16 = 0x26; const ABA: u16 = 0x28; const INI: u16 = 0x24; const FIN: u16 = 0x23;
const RETRO: u16 = 8; const SUPR: u16 = 0x2E; const INS: u16 = 0x2D;

fn fuente() -> impl Maqueta + 'static {
    let f: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.unwrap();
    let l = unsafe { f.CreateTextFormat(w!("Segoe UI"), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 14.0, w!("es-es")) }.unwrap();
    move |t: &[u16], ancho: f32| unsafe { f.CreateTextLayout(t, &l, ancho, 1e6) }
}
fn con(op: Opciones, t: &str) -> (Editor, Rc<RefCell<String>>) {
    let p = PortapapelesFalso::default();
    let h = p.0.clone();
    let mut e = Editor::nuevo(op, Box::new(fuente()), Box::new(p));
    e.pon_caja(600.0, 100.0);
    e.pon_texto(t);
    (e, h)
}
fn una(t: &str) -> Editor { con(Opciones::default(), t).0 }
fn multi(t: &str) -> Editor { con(Opciones { varias_lineas: true, ..Default::default() }, t).0 }
fn en(e: &mut Editor, p: usize) { e.selecciona(p, 0); }
fn escribe(e: &mut Editor, t: &str) { for c in t.chars() { e.caracter(c); } }

/// Los valores salen del TextBox de WPF.
#[test]
fn ctrl_flechas_como_wpf() {
    let casos: &[(&str, &[usize])] = &[
        ("hola mundo cruel", &[0, 5, 11, 16]), ("hola,  mundo... fin", &[0, 4, 7, 12, 16, 19]), ("a.b c-d e_f", &[0, 1, 2, 4, 5, 6, 8, 9, 10, 11]),
        ("  dos  ", &[0, 2, 7]), ("x = 3.14 + foo(bar);", &[0, 2, 4, 5, 6, 9, 11, 14, 15, 18, 20]),
        ("C:\\Programas\\subir.exe \"--modo\"", &[0, 1, 3, 12, 13, 18, 19, 23, 26, 30, 31]), ("don't l'été 1,5", &[0, 6, 12, 13, 14, 15]),
        ("abc123 ñandú", &[0, 7, 12]), ("ab 👨‍👩‍👧 cd é!", &[0, 3, 12, 15, 16, 17]), ("uno\ttab", &[0, 3, 4, 7]), ("日本語テキストabc", &[0, 1, 2, 3, 7, 10]),
        ("uno dos\r\n\r\ntres  \r\ncuatro", &[0, 4, 7, 9, 11, 17, 19, 25]),
    ];
    for (t, v) in casos {
        let mut e = multi(t);
        let mut der = vec![0];
        loop { let a = e.cursor(); e.tecla(DER, true, false); if e.cursor() == a { break; } der.push(e.cursor()); }
        assert_eq!(&der, v, "{t:?}");
        let mut izq = vec![e.cursor()];
        loop { let a = e.cursor(); e.tecla(IZQ, true, false); if e.cursor() == a { break; } izq.push(e.cursor()); }
        izq.reverse();
        assert_eq!(&izq, v, "{t:?}");
    }
}

#[test]
fn ctrl_borrar_como_wpf() {
    for (t, p, tecla, queda, c) in [("hola mundo cruel", 11, RETRO, "hola cruel", 5), ("hola mundo cruel", 10, RETRO, "hola  cruel", 5),
        ("hola mundo cruel", 7, RETRO, "hola ndo cruel", 5), ("hola mundo cruel", 10, SUPR, "hola mundocruel", 10), ("hola mundo cruel", 7, SUPR, "hola mucruel", 7),
        ("hola,  mundo... fin", 16, RETRO, "hola,  mundofin", 12), ("uno\r\ndos", 5, RETRO, "unodos", 3), ("uno\r\ndos", 3, SUPR, "unodos", 3), ("hola", 0, RETRO, "hola", 0)] {
        let mut e = multi(t);
        en(&mut e, p);
        e.tecla(tecla, true, false);
        assert_eq!((e.texto(), e.cursor()), (queda, c), "{t:?}@{p}");
    }
}

#[test]
fn doble_clic_y_triple() {
    // (texto, posición, trozo que coge WPF)
    for (t, p, v) in [("hola mundo cruel", 4, 0..5), ("hola mundo cruel", 5, 5..11), ("hola mundo cruel", 16, 11..16), ("a.b c-d e_f", 3, 2..4), ("uno \r\ndos", 4, 4..6)] {
        let mut e = multi(t);
        en(&mut e, p);
        let (x, y, h) = e.cursor_en_ventana();
        e.raton_abajo(x as f32 + 1.0, y as f32 + h as f32 / 2.0, 2, false);
        if t.as_bytes().get(p) != Some(&b'\r') { assert_eq!(e.seleccion(), v, "{t:?}@{p}"); }
    }
    let mut e = multi("uno dos\r\ntres cuatro\r\nfin");
    e.raton_abajo(20.0, 25.0, 3, false);
    assert_eq!(e.seleccion(), 9..20);
    e.raton_abajo(20.0, 5.0, 2, false);
    e.raton_mueve(20.0, 25.0);
    assert_eq!(e.seleccion().start, 0);
    assert!(e.seleccion().end > 9);
}

#[test]
fn flechas_seleccion_inicio_fin() {
    let mut e = una("abcdef");
    en(&mut e, 1);
    for _ in 0..3 { e.tecla(DER, false, true); }
    assert_eq!(e.seleccion(), 1..4);
    e.tecla(DER, false, false);
    assert_eq!((e.cursor(), e.seleccion().len()), (4, 0));
    e.selecciona(1, 3); e.tecla(IZQ, false, false); assert_eq!(e.cursor(), 1);
    e.tecla(FIN, false, false); assert_eq!(e.cursor(), 6);
    e.tecla(INI, false, true); assert_eq!(e.seleccion(), 0..6);
    let mut e = una("abc def");
    e.selecciona(1, 3); e.tecla(DER, true, false); assert_eq!(e.cursor(), 4);
    e.selecciona(1, 3); e.tecla(IZQ, true, false); assert_eq!(e.cursor(), 0);
    let mut e = multi("uno  \r\ndos\r\n");
    en(&mut e, 1);
    e.tecla(FIN, false, false); assert_eq!(e.cursor(), 5);
    e.tecla(DER, false, false); assert_eq!(e.cursor(), 7);
    e.tecla(INI, false, false); assert_eq!(e.cursor(), 7);
    e.tecla(FIN, true, false); assert_eq!(e.cursor(), 12);
    e.tecla(INI, true, false); assert_eq!(e.cursor(), 0);
}

#[test]
fn arriba_abajo_y_ajuste() {
    let mut e = multi("abcdef\r\nab\r\nabcdef");
    en(&mut e, 5);
    e.tecla(ABA, false, false); assert_eq!(e.cursor(), 10);
    e.tecla(ABA, false, false); assert_eq!(e.cursor(), 17, "recuerda la columna");
    e.tecla(ARR, false, true); assert_eq!(e.seleccion(), 10..17);
    let (mut e, _) = con(Opciones { ajusta: true, ..Default::default() }, "palabra palabra palabra palabra");
    e.pon_caja(80.0, 40.0);
    e.tecla(FIN, false, false);
    let p = e.cursor();
    assert!(p > 0 && p < 31);
    let y = e.cursor_en_ventana().1;
    assert_eq!(y, 0, "el cursor se queda al final de la primera línea");
    e.tecla(INI, false, false); assert_eq!(e.cursor(), 0);
    e.tecla(FIN, true, false);
    assert!(e.desplazamiento().1 > 0.0);
}

#[test]
fn caracteres_visibles() {
    // ZWJ, combinante, bandera, tono de piel y pareja sustituta: se saltan y borran enteros
    for g in ["👨‍👩‍👧", "e\u{301}", "🇪🇸", "👍🏽", "𝄞", "❤️", "हि"] {
        let n = g.encode_utf16().count();
        let mut e = una(&format!("a{g}b"));
        en(&mut e, 1);
        e.tecla(DER, false, false); assert_eq!(e.cursor(), 1 + n, "{g}");
        e.tecla(IZQ, false, false); assert_eq!(e.cursor(), 1, "{g}");
        e.tecla(SUPR, false, false); assert_eq!(e.texto(), "ab", "{g}");
        e.deshaz(); en(&mut e, 1 + n);
        e.tecla(RETRO, false, false); assert_eq!(e.texto(), "ab", "{g}");
    }
    let mut e = una("a👨‍👩‍👧b");
    en(&mut e, 4);
    assert_eq!(e.cursor(), 1, "no se puede caer dentro");
    for x in 0..80 { e.raton_abajo(x as f32, 8.0, 1, false); assert!([0, 1, 9, 10].contains(&e.cursor()), "{}", e.cursor()); }
}

#[test]
fn vacio() {
    let mut e = una("");
    for vk in [IZQ, DER, INI, FIN, RETRO, SUPR, ARR, ABA] { for c in [false, true] { e.tecla(vk, c, false); } }
    e.raton_abajo(50.0, 50.0, 1, false); e.raton_abajo(0.0, 0.0, 2, false); e.raton_abajo(0.0, 0.0, 3, false); e.raton_mueve(-9.0, 900.0); e.raton_arriba();
    e.selecciona_todo(); e.deshaz(); e.rehaz(); e.copia();
    assert_eq!((e.texto(), e.cursor()), ("", 0));
}

#[test]
fn portapapeles_y_deshacer() {
    let (mut e, p) = con(Opciones::default(), "uno dos");
    e.selecciona(0, 3);
    e.tecla(0x43, true, false); assert_eq!(*p.borrow(), "uno");
    e.tecla(FIN, false, false); e.tecla(0x56, true, false); assert_eq!(e.texto(), "uno dosuno");
    e.tecla(0x5A, true, false); assert_eq!((e.texto(), e.cursor()), ("uno dos", 7));
    e.tecla(0x59, true, false); assert_eq!((e.texto(), e.cursor()), ("uno dosuno", 10));
    e.selecciona(0, 4); e.tecla(0x58, true, false); assert_eq!((e.texto(), p.borrow().as_str()), ("dosuno", "uno "));
    e.tecla(INS, false, true); assert_eq!(e.texto(), "uno dosuno");
    e.selecciona(0, 1); e.tecla(INS, true, false); assert_eq!(*p.borrow(), "u");
    e.tecla(SUPR, false, true); assert_eq!(e.texto(), "no dosuno");
    *p.borrow_mut() = "línea 1\r\nlínea 2".into();
    e.selecciona_todo(); e.pega(); assert_eq!(e.texto(), "línea 1");
    e.deshaz(); assert_eq!((e.texto(), e.seleccion()), ("no dosuno", 0..9));
    e.tecla(0x41, true, false); assert_eq!(e.seleccion(), 0..9);
}

#[test]
fn agrupa_lo_escrito() {
    let mut e = una("");
    escribe(&mut e, "hola");
    e.tecla(IZQ, false, false);
    escribe(&mut e, "XY");
    e.deshaz(); assert_eq!(e.texto(), "hola");
    e.deshaz(); assert_eq!(e.texto(), "");
    e.rehaz(); e.rehaz(); assert_eq!(e.texto(), "holXYa");
    e.tecla(FIN, false, false);
    for _ in 0..3 { e.tecla(RETRO, false, false); }
    e.deshaz(); assert_eq!(e.texto(), "holXYa");
    e.tecla(INI, false, false);
    for _ in 0..3 { e.tecla(SUPR, false, false); }
    e.deshaz(); assert_eq!(e.texto(), "holXYa");
    escribe(&mut e, "z"); e.rehaz(); assert_eq!(e.texto(), "zholXYa");
    e.pon_texto("nuevo"); e.deshaz(); assert_eq!((e.texto(), e.cursor()), ("nuevo", 0));
}

#[test]
fn maximo() {
    let (mut e, p) = con(Opciones { max: 6, ..Default::default() }, "ab");
    en(&mut e, 2);
    *p.borrow_mut() = "123456".into();
    e.pega(); assert_eq!(e.texto(), "ab1234");
    escribe(&mut e, "z"); assert_eq!(e.texto(), "ab1234");
    e.deshaz(); assert_eq!(e.texto(), "ab");
    // no parte un emoji
    *p.borrow_mut() = "123👨‍👩‍👧".into();
    en(&mut e, 2); e.pega(); assert_eq!(e.texto(), "ab123");
    e.selecciona(0, 1); escribe(&mut e, "q"); assert_eq!(e.texto(), "qb123");
}

#[test]
fn solo_lectura_contrasena_e_intro() {
    let (mut e, p) = con(Opciones { solo_lectura: true, ..Default::default() }, "fijo");
    e.selecciona_todo();
    escribe(&mut e, "x"); e.tecla(RETRO, false, false); e.tecla(0x58, true, false); e.pega();
    assert_eq!((e.texto(), p.borrow().as_str()), ("fijo", "fijo"));
    let (mut e, p) = con(Opciones { contrasena: true, ..Default::default() }, "se cre 👍🏽");
    *p.borrow_mut() = "antes".into();
    e.selecciona_todo(); e.copia(); e.corta();
    assert_eq!((e.texto(), p.borrow().as_str()), ("se cre 👍🏽", "antes"));
    en(&mut e, 0); e.tecla(DER, true, false); assert_eq!(e.cursor(), 11);
    e.tecla(IZQ, false, false); assert_eq!(e.cursor(), 7);
    for x in 0..120 { e.raton_abajo(x as f32, 8.0, 1, false); assert!([0, 1, 2, 3, 4, 5, 6, 7, 11].contains(&e.cursor())); }
    let mut e = una("a"); assert!(!e.caracter('\r')); assert!(!e.caracter('\u{8}'));
    let mut e = multi("ab"); en(&mut e, 1); e.caracter('\r'); assert_eq!((e.texto(), e.cursor()), ("a\r\nb", 3));
    let mut e = una(""); for c in "😀".encode_utf16() { e.caracter_utf16(c); } assert_eq!(e.texto(), "😀");
}

#[test]
fn ime() {
    let mut e = una("abXXcd");
    e.selecciona(2, 2);
    e.compone(&"にほ".encode_utf16().collect::<Vec<_>>(), 2);
    assert_eq!(e.texto(), "abcd");
    assert!(!e.tecla(IZQ, false, false));
    e.confirma(&"日本".encode_utf16().collect::<Vec<_>>());
    e.fin_composicion();
    assert_eq!((e.texto(), e.cursor()), ("ab日本cd", 4));
}

#[test]
fn no_recalcula_y_parpadea() {
    let mut e = una("hola mundo");
    e.pon_foco(true);
    e.parpadeo = Some(500);
    e.tecla(FIN, false, false);
    let n = e.maquetas;
    for _ in 0..50 { e.tecla(IZQ, false, true); e.raton_abajo(10.0, 5.0, 1, false); e.raton_mueve(40.0, 5.0); e.raton_arriba(); e.cursor_en_ventana(); }
    e.pon_caja(300.0, 30.0);
    assert_eq!(e.maquetas, n);
    en(&mut e, 0);
    assert_eq!(e.proximo_parpadeo(1000), Some(1500));
    assert_eq!(e.proximo_parpadeo(1600), Some(2000));
    e.selecciona_todo(); assert_eq!(e.proximo_parpadeo(1700), None);
    let mut e = una(&"largo ".repeat(100));
    e.tecla(FIN, false, false);
    assert!(e.desplazamiento().0 > 0.0);
    e.tecla(INI, false, false);
    assert_eq!(e.desplazamiento().0, 0.0);
}
