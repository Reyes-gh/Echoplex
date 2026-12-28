//! El reproductor entero con una tarjeta de mentira: qué recibe exactamente y en qué orden.

mod comun;
use audio::dispositivo::FormatoSalida;
use audio::ecualizador::Ajustes;
use audio::formato::Formato;
use audio::origen::{Freno, Origen};
use audio::reproductor::*;
use comun::*;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::Arc;
use std::time::{Duration, Instant};

const S: u32 = 44100;

/// Lo decodificado, directo del lector.
fn decodificado(o: &Origen) -> Vec<u8> {
    let mut l = audio::decodificar::abrir(o, &Freno::default()).unwrap();
    let mut v = Vec::new();
    loop {
        let b = l.rellenar().unwrap();
        if b.is_empty() {
            return v;
        }
        v.extend_from_slice(b);
        let n = b.len();
        l.consumir(n);
    }
}

#[test]
fn bit_a_bit_identico() {
    let casos: [(u16, u32, u16, (u16, u16, bool)); 8] = [
        (16, 44100, 2, (16, 16, false)),
        (24, 96000, 2, (24, 24, false)),
        (24, 192000, 2, (32, 24, false)),
        (16, 48000, 2, (32, 24, false)),
        (16, 44100, 1, (16, 16, false)),
        (24, 44100, 6, (32, 32, false)),
        (32, 48000, 2, (32, 32, false)),
        (24, 48000, 2, (32, 32, true)),
    ];
    for (bits, hz, canales, admite) in casos {
        let f = Formato { hz, canales, bits, flotante: false };
        let mut b = Banco::nuevo(f, &[hz / 2]);
        b.tarjeta.t.lock().unwrap().exclusivos = vec![admite];
        if canales == 1 {
            b.tarjeta.t.lock().unwrap().solo_mascara = Some(1); // un controlador que en mono solo acepta «izquierdo»
        }
        // el ecualizador y la normalización, en bit a bit, no hacen nada
        b.cambiar(1, |c| c.ganancia_db = -9.0);
        b.r.poner_ecualizador(&Ajustes { encendido: true, preamp: -6.0, ..Default::default() });
        b.r.poner_exclusivo(true, None);
        b.sonar(&[1]);
        b.hasta_el_final();
        let a = b.tarjeta.aperturas();
        assert_eq!(a.len(), 1, "{:?}", b.vistos);
        assert!(a[0].exclusivo);
        let origen = decodificado(&b.lista.cancion(1).unwrap().origen);
        let ancho = bits as usize / 8;
        // lo que salió, devuelto al ancho del archivo
        // sin contar el silencio de antes de empezar, si el lector no llegó a tiempo
        let trama = a[0].formato.trama();
        let desde = a[0].datos.chunks_exact(trama).position(|t| t.iter().any(|&x| x != 0)).unwrap() * trama;
        let datos = &a[0].datos[desde..];
        let vuelta: Vec<u8> = if admite.2 {
            datos.chunks_exact(4).flat_map(|x| {
                let v = f32::from_le_bytes([x[0], x[1], x[2], x[3]]) as f64 * 8388608.0;
                assert_eq!(v, v.round());
                (v as i32).to_le_bytes()[..3].to_vec()
            }).collect()
        } else {
            let w = admite.0 as usize / 8;
            datos.chunks_exact(w).flat_map(|x| {
                assert!(x[..w - ancho].iter().all(|&z| z == 0));
                x[w - ancho..].to_vec()
            }).collect()
        };
        let (sonido, silencio) = vuelta.split_at(origen.len());
        assert!(sonido == origen, "{bits} bits {hz} Hz {canales} canales");
        assert!(silencio.iter().all(|&x| x == 0));
        assert!(b.r.estado().salida.starts_with("Bit a bit"));
    }
}

#[test]
fn normal_sin_ajustes_pasa_intacta() {
    for (canales, bits, flotante) in [(2, 16, false), (1, 24, false), (6, 24, false), (2, 32, true)] {
        let f = Formato { hz: 48000, canales, bits, flotante };
        let mut b = Banco::nuevo(f, &[30000]);
        b.r.poner_volumen(0.0);
        b.sonar(&[1]);
        b.hasta_el_final();
        let a = &b.tarjeta.aperturas()[0];
        assert_eq!(a.formato, FormatoSalida::compartido(&f));
        assert_eq!(a.volumen, Some((0.0, false)));
        let d = decodificado(&b.lista.cancion(1).unwrap().origen);
        let mut esperado = vec![0f32; 30000 * canales as usize];
        audio::formato::a_flotante(&f, &d, &mut esperado);
        let esperado: Vec<u8> = esperado.iter().flat_map(|x| x.to_le_bytes()).collect();
        assert!(a.datos == esperado);
        assert_eq!(a.cortas, 1, "solo la última entrega");
    }
}

#[test]
fn sin_huecos_entre_canciones() {
    for exclusivo in [false, true] {
        let t = [6 * S + 123, 2 * S, 3 * S + 7, 8 * S];
        let mut b = Banco::nuevo(E44, &t);
        b.r.poner_exclusivo(exclusivo, None);
        b.sonar(&[1, 2, 3, 4]);
        b.hasta("la última", |b| b.r.estado().actual == Some(4));
        assert!(b.r.proximas().is_empty());
        b.hasta_el_final();
        // todo en una sola apertura y cada canción entera, pegada a la anterior
        let todas: Vec<_> = t.iter().enumerate().map(|(i, &n)| (i as u32 + 1, 0, n)).collect();
        assert_eq!(b.tramos()[0], todas);
        let a = &b.tarjeta.aperturas()[0];
        let sonido = t.iter().sum::<u32>() as usize * a.formato.trama();
        assert!(a.datos[..sonido].chunks_exact(a.formato.trama()).all(|t| t.iter().any(|&x| x != 0)), "silencio en medio");
        // al acabar la lista vuelve a la primera, sin sonar
        assert_eq!(b.abiertas(), [1, 2, 3, 4, 1]);
    }
}

#[test]
fn otro_formato_abre_otra_salida() {
    let mut b = Banco::nuevo(E44, &[2 * S, S]);
    let otra = Archivo::nuevo("otra.wav", &numerada(Formato { hz: 48000, ..E44 }, 3, 48000));
    b.lista.canciones.lock().unwrap().insert(3, cancion(3, Origen::archivo(&otra.0)));
    b.sonar(&[1, 3, 2]);
    b.hasta_el_final();
    assert_eq!(b.tramos(), [vec![(1, 0, 2 * S)], vec![(3, 0, 48000)], vec![(2, 0, S)]]);
    assert_eq!(b.tarjeta.t.lock().unwrap().max_abiertas, 1, "nunca dos salidas a la vez");
}

#[test]
fn fundido_de_igual_potencia() {
    let (a, b_) = (9 * S, 8 * S);
    let mut b = Banco::nuevo(E44, &[a, b_]);
    b.cambiar(1, |c| c.ganancia_db = -4.0);
    b.cambiar(2, |c| c.ganancia_db = -7.0);
    b.r.poner_fundido(2.0, true);
    b.sonar(&[1, 2]);
    b.hasta_el_final();
    let d = &b.tarjeta.aperturas()[0].datos;
    let fun = 2 * S;
    assert_eq!(d.len() / 8, (a + b_ - fun) as usize);
    let (g1, g2) = (10f64.powf(-4.0 / 20.0), 10f64.powf(-7.0 / 20.0));
    let mut peor = 0f64;
    for (i, t) in d.chunks_exact(8).enumerate() {
        let i = i as u32;
        let x = f32::from_le_bytes([t[0], t[1], t[2], t[3]]) as f64;
        let v = |n: u32| (n + 1) as f64 / 8388608.0;
        let esperado = if i < a - fun {
            v(i) * g1
        } else if i < a {
            let k = (i - (a - fun)) as f64 / fun as f64 * std::f64::consts::FRAC_PI_2;
            v(i) * g1 * k.cos() + v(i - (a - fun)) * g2 * k.sin()
        } else {
            v(i - (a - fun)) * g2
        };
        peor = peor.max((x - esperado).abs());
    }
    assert!(peor < 1e-7, "{peor}");
}

#[test]
fn pistas_seguidas_de_un_disco_sin_fundido() {
    let mut b = Banco::nuevo(E44, &[6 * S, 6 * S]);
    b.cambiar(1, |c| (c.clave_album, c.pista) = (9, 1));
    b.cambiar(2, |c| (c.clave_album, c.pista) = (9, 2));
    b.r.poner_fundido(2.0, false);
    b.sonar(&[1, 2]);
    b.hasta_el_final();
    assert_eq!(b.tramos()[0], [(1, 0, 6 * S), (2, 0, 6 * S)]);
}

#[test]
fn saltos_exactos() {
    let mut b = Banco::nuevo(E44, &[60 * S]);
    let red = Red::nueva(numerada(E44, 2, 60 * S));
    b.lista.canciones.lock().unwrap().insert(2, cancion(2, Origen::Flujo(Arc::new(DeRed(red.clone())))));
    for id in [1, 2] {
        b.sonar(&[id]);
        b.hasta("sonar", |b| b.r.estado().sonando && b.r.estado().actual == Some(id) && b.r.posicion() > 0.3);
        let pos = b.r.posicion();
        b.r.saltar(pos + 0.5); // dentro del anillo
        b.dormir(80);
        b.r.saltar(40.0); // adelante
        assert!((b.r.posicion() - 40.0).abs() < 1.0 || b.r.posicion() < 3.0);
        b.dormir(80);
        b.r.saltar(12.5); // atrás
        b.dormir(80);
        b.r.saltar(1e9); // más allá del final: a 250 ms de él
        b.hasta("acabar", |b| !b.r.estado().sonando);
        let t = b.tramos();
        let t = &t[id as usize - 1];
        let inicios: Vec<u32> = t.iter().map(|x| x.1).collect();
        assert_eq!(inicios.len(), 5, "{t:?}");
        assert!(t.iter().all(|x| x.0 == id as u32));
        let cerca = inicios[1] as f64 / S as f64 - pos;
        assert!((0.49..0.8).contains(&cerca), "{t:?}");
        assert_eq!(inicios[2..], [40 * S, 25 * S / 2, 60 * S - S / 4]);
        assert_eq!(t[4].2, S / 4);
        b.hasta("volver a la primera", |b| b.r.estado().cargando.is_none());
        // con saltos no vale como medida
        assert!(!b.vistos.iter().any(|a| matches!(a, Aviso::Medida(..))));
    }
}

#[test]
fn saltar_con_la_siguiente_ya_en_marcha() {
    // la siguiente ya está decodificada en el anillo: volver atrás la retira, y luego entra entera
    let mut b = Banco::nuevo(E44, &[4 * S, 4 * S]);
    b.sonar(&[1, 2]);
    b.hasta("casi el final", |b| b.r.posicion() > 3.2);
    b.r.saltar(1.0);
    b.hasta_el_final();
    let t = b.tramos().remove(0);
    assert_eq!((t[1], t[2]), ((1, S, 3 * S), (2, 0, 4 * S)), "{t:?}");
    assert_eq!(b.abiertas(), [1, 2, 1]);
}

#[test]
fn cambiar_la_cola_con_la_siguiente_ya_en_marcha() {
    for exclusivo in [false, true] {
        let mut b = Banco::nuevo(E44, &[4 * S, 4 * S, 2 * S]);
        b.r.poner_exclusivo(exclusivo, None);
        b.sonar(&[1, 2]);
        b.hasta("casi el final", |b| b.r.posicion() > 3.3);
        b.r.encolar(vec![3]);
        b.hasta_el_final();
        assert_eq!(b.tramos()[0], [(1, 0, 4 * S), (3, 0, 2 * S), (2, 0, 4 * S)]);
        assert_eq!(b.abiertas(), [1, 3, 2, 1]);
    }
}

#[test]
fn pausa_y_seguir() {
    for exclusivo in [false, true] {
        let mut b = Banco::nuevo(E44, &[5 * S]);
        b.r.poner_exclusivo(exclusivo, None);
        b.sonar(&[1]);
        b.hasta("sonar", |b| b.r.posicion() > 1.0);
        b.r.pausar();
        b.hasta("parar", |b| !b.r.estado().sonando);
        b.dormir(60);
        let p = b.r.posicion();
        // en exclusivo suelta la tarjeta; en la normal la deja parada
        assert_eq!(b.tarjeta.t.lock().unwrap().abiertas, if exclusivo { 0 } else { 1 });
        b.dormir(200);
        assert_eq!(b.r.posicion(), p);
        b.r.sonar();
        b.hasta("seguir", |b| b.r.estado().sonando);
        b.hasta_el_final();
        let todo: Vec<_> = b.tarjeta.aperturas().iter().flat_map(leidas).collect();
        assert_eq!(tramos(&todo), [(1, 0, 5 * S)], "no se pierde ni se repite nada");
        assert_eq!(b.tarjeta.aperturas().len(), if exclusivo { 2 } else { 1 });
    }
}

#[test]
fn pausar_mientras_carga() {
    let mut b = Banco::nuevo(E44, &[S]);
    let mut red = Red::nueva(numerada(E44, 2, 2 * S));
    Arc::get_mut(&mut red).unwrap().tardar = Duration::from_millis(300);
    b.lista.canciones.lock().unwrap().insert(2, cancion(2, Origen::Flujo(Arc::new(DeRed(red)))));
    b.sonar(&[2]);
    b.hasta("cargando", |b| b.r.estado().cargando.as_deref() == Some("Cargando…"));
    b.r.pausar();
    b.r.saltar(1.0);
    assert!(b.r.estado().cargando.is_some());
    b.hasta("abierta", |b| b.abiertas() == [2]);
    b.dormir(100);
    assert!(b.tarjeta.aperturas().is_empty() && !b.r.estado().sonando);
    assert_eq!(b.r.posicion(), 1.0);
    b.r.sonar();
    b.hasta_el_final();
    assert_eq!(b.tramos()[0], [(2, S, S)]);
    // y al revés: otra canción mientras carga la anterior
    b.sonar(&[2]);
    b.sonar(&[1]);
    b.hasta("la otra", |b| b.r.estado().actual == Some(1) && b.r.estado().sonando);
    b.hasta_el_final();
    assert_eq!(b.tramos()[1], [(1, 0, S)]);
}

#[test]
fn archivo_roto_pasa_al_siguiente() {
    let mut b = Banco::nuevo(E44, &[S, S]);
    let basura = Archivo::nuevo("roto.flac", &[7u8; 5000]);
    let medio = Red::nueva(numerada(E44, 4, 4 * S));
    medio.fallar_en.store(44 + 2 * S as usize * 6, SeqCst);
    {
        let mut c = b.lista.canciones.lock().unwrap();
        c.insert(3, cancion(3, Origen::archivo(&basura.0)));
        c.insert(4, cancion(4, Origen::Flujo(Arc::new(DeRed(medio)))));
        c.insert(5, cancion(5, Origen::archivo("no/existe.mp3")));
    }
    b.sonar(&[3, 1, 4, 5, 2]);
    b.hasta("el error", |b| b.r.estado().error.as_deref() == Some("No se pudo reproducir «Canción 3»"));
    b.hasta("la última", |b| b.r.estado().actual == Some(2) && b.r.estado().sonando);
    b.hasta_el_final();
    let t: Vec<_> = b.tramos().into_iter().flatten().collect();
    assert_eq!((t[0], t[1].0, t[1].1, t[2]), ((1, 0, S), 4, 0, (2, 0, S)));
    assert!(t[1].2 > S, "suena hasta donde se pudo leer: {t:?}");
    let fallos: Vec<_> = b.vistos.iter().filter_map(|a| if let Aviso::Fallo(i, _) = a { *i } else { None }).collect();
    assert_eq!(fallos, [3, 4, 5, 3], "al acabar vuelve a la primera, que tampoco se abre");
    // ninguna suena: tras cinco seguidas deja de intentarlo
    b.vistos.clear();
    b.r.poner_repetir(Repetir::Todo);
    b.sonar(&[3]);
    b.hasta("cinco fallos", |b| b.vistos.iter().filter(|a| matches!(a, Aviso::Fallo(..))).count() == 5);
    b.dormir(1500);
    b.vistos.extend(b.avisos.try_iter());
    assert_eq!(b.vistos.iter().filter(|a| matches!(a, Aviso::Fallo(..))).count(), 5);
}

#[test]
fn origen_que_se_queda_parado() {
    let mut b = Banco::nuevo(E44, &[S]);
    let red = Red::nueva(numerada(E44, 2, 20 * S));
    red.parar_en.store(44 + 10 * S as usize * 6, SeqCst);
    b.lista.canciones.lock().unwrap().insert(2, cancion(2, Origen::Flujo(Arc::new(DeRed(red.clone())))));
    b.sonar(&[2, 1]);
    b.hasta("quedarse sin nada", |b| b.r.posicion() > 9.0);
    b.dormir(300);
    // un salto atrás no espera a la red: la corta y vuelve a abrir
    let t0 = Instant::now();
    b.r.saltar(2.0);
    b.hasta("saltar", |b| b.r.posicion() > 2.05 && b.r.posicion() < 9.0);
    assert!(t0.elapsed() < Duration::from_secs(1), "{:?}", t0.elapsed());
    assert_eq!(red.aperturas.load(SeqCst), 2);
    b.hasta("otra vez parada", |b| b.r.posicion() > 9.0);
    b.dormir(300);
    // la siguiente tampoco
    let t0 = Instant::now();
    b.r.siguiente();
    b.hasta("la siguiente", |b| b.r.estado().actual == Some(1) && b.r.estado().sonando);
    assert!(t0.elapsed() < Duration::from_secs(1));
    b.hasta_el_final();
    assert!(b.tramos().contains(&vec![(1, 0, S)]));
    // cerrar mientras una carga está parada desde el principio
    red.parar_en.store(10, SeqCst);
    b.sonar(&[2]);
    b.dormir(100);
    let t0 = Instant::now();
    drop(b);
    assert!(t0.elapsed() < Duration::from_secs(1));
}

#[test]
fn la_red_vuelve_y_sigue_donde_iba() {
    let mut b = Banco::nuevo(E44, &[]);
    let red = Red::nueva(numerada(E44, 2, 6 * S));
    red.parar_en.store(44 + 3 * S as usize * 6, SeqCst);
    b.lista.canciones.lock().unwrap().insert(2, cancion(2, Origen::Flujo(Arc::new(DeRed(red.clone())))));
    b.sonar(&[2]);
    b.hasta("quedarse sin nada", |b| b.r.posicion() > 2.8);
    b.dormir(300);
    red.suelto.store(true, SeqCst);
    b.hasta_el_final();
    assert_eq!(b.tramos()[0], [(2, 0, 6 * S)]);
}

#[test]
fn dispositivo_que_desaparece() {
    let mut b = Banco::nuevo(E44, &[8 * S]);
    b.sonar(&[1]);
    b.hasta("sonar", |b| b.r.posicion() > 1.0);
    b.tarjeta.t.lock().unwrap().desaparece = true;
    b.hasta("pausa", |b| !b.r.estado().sonando);
    let p = b.r.posicion();
    assert_eq!(b.r.estado().error, None);
    assert_eq!(b.tarjeta.t.lock().unwrap().abiertas, 0);
    // Windows elige otra salida: se abre en el mismo punto, en pausa
    b.tarjeta.t.lock().unwrap().desaparece = false;
    b.tarjeta.cambio_de_salida();
    b.hasta("volver a abrir", |b| b.abiertas() == [1, 1]);
    assert!(!b.r.estado().sonando && (b.r.posicion() - p).abs() < 0.001);
    b.r.sonar();
    b.hasta("sonar otra vez", |b| b.r.posicion() > p + 0.5);
    // sonando y conectan unos cascos: sigue sola por la nueva
    b.tarjeta.cambio_de_salida();
    b.tarjeta.cambio_de_salida();
    b.hasta("la tercera", |b| b.tarjeta.aperturas().len() == 3);
    b.hasta_el_final();
    let t: Vec<_> = b.tramos().into_iter().flatten().collect();
    assert_eq!(t.len(), 3, "{t:?}");
    for i in 1..3 {
        // lo que ya tenía la tarjeta vieja y no llegó a sonar se repite: 100 ms como mucho
        let fin = t[i - 1].1 + t[i - 1].2;
        assert!(t[i].1 <= fin + 1 && t[i].1 + S / 5 > fin, "sigue donde iba: {t:?}");
    }
    assert_eq!(t[2].1 + t[2].2, 8 * S);
}

#[test]
fn sin_salida_de_audio() {
    let mut b = Banco::nuevo(E44, &[S, S]);
    b.tarjeta.t.lock().unwrap().falta = true;
    b.sonar(&[1, 2]);
    b.hasta("el fallo", |b| b.visto(&Aviso::Fallo(Some(1), "no hay ninguna salida de audio activa".into())));
    b.dormir(1500);
    assert_eq!(b.r.estado().actual, Some(1), "con otra canción pasaría lo mismo: no se salta");
    b.tarjeta.t.lock().unwrap().falta = false;
    b.r.sonar();
    b.hasta_el_final();
    assert_eq!(b.tramos()[0], [(1, 0, S), (2, 0, S)]);
}

#[test]
fn exclusivo_no_disponible() {
    let mut b = Banco::nuevo(E44, &[3 * S]);
    b.tarjeta.t.lock().unwrap().exclusivos.clear();
    b.r.poner_exclusivo(true, None);
    b.sonar(&[1]);
    b.hasta_el_final();
    let m = "«Tarjeta de mentira» no admite 24 bits / 44,1 kHz en exclusivo";
    assert!(b.visto(&Aviso::Nota(format!("Bit a bit no disponible: {m}. Suena en modo normal."))), "{:?}", b.vistos);
    assert_eq!(b.r.estado().salida, format!("Salida normal · {m}"));
    assert_eq!(b.tramos()[0], [(1, 0, 3 * S)]);

    // la admite, pero otro programa la tiene cogida
    let mut b = Banco::nuevo(E44, &[3 * S]);
    b.tarjeta.t.lock().unwrap().ocupada = true;
    b.r.poner_exclusivo(true, None);
    b.sonar(&[1]);
    b.hasta_el_final();
    assert!(b.vistos.iter().any(|a| matches!(a, Aviso::Nota(t) if t.contains("en exclusivo (otro programa"))), "{:?}", b.vistos);
    let a = b.tarjeta.aperturas();
    assert!(a.len() == 1 && !a[0].exclusivo);

    // y cambiar de una a otra mientras suena sigue en el mismo punto
    let mut b = Banco::nuevo(E44, &[6 * S]);
    b.sonar(&[1]);
    b.hasta("sonar", |b| b.r.posicion() > 1.0);
    b.r.poner_exclusivo(true, None);
    b.hasta("la bit a bit", |b| b.tarjeta.aperturas().len() == 2);
    b.hasta_el_final();
    let t = b.tramos().concat();
    assert_eq!(t.len(), 2);
    assert!(t[1].1 <= t[0].2 + 1 && t[1].1 + S / 5 > t[0].2 && t[1].1 + t[1].2 == 6 * S, "{t:?}");
}

#[test]
fn cola_aleatorio_y_repetir() {
    let mut b = Banco::nuevo(E44, &[S / 2; 6]);
    // sin sonar: solo la lógica de la cola
    b.r.preparar_lista("p", "Prueba", vec![1, 2, 3, 4, 5, 6], Some(1));
    b.hasta("preparada", |b| b.r.estado().actual == Some(2));
    assert_eq!((b.r.proximas(), b.r.la_siguiente()), (vec![3, 4, 5, 6], Some(3)));
    assert!(b.abiertas().is_empty());
    b.r.encolar(vec![6, 5]);
    b.r.encolar_en(vec![4], 0);
    b.hasta("la cola", |b| b.r.cola() == [4, 6, 5]);
    assert!(b.r.estado().hay_cola);
    b.r.mover_en_cola(0, 3);
    b.hasta("mover", |b| b.r.cola() == [6, 5, 4]);
    b.r.quitar_de_cola(1);
    b.hasta("quitar", |b| b.r.cola() == [6, 4]);
    assert_eq!(b.r.la_siguiente(), Some(6));
    b.r.vaciar_cola();
    b.hasta("vaciar", |b| b.r.cola().is_empty());
    b.r.poner_repetir(Repetir::Todo);
    b.hasta("lo de antes también", |b| b.r.proximas() == [3, 4, 5, 6, 1]);
    b.r.poner_repetir(Repetir::Una);
    b.hasta("la misma", |b| b.r.la_siguiente() == Some(2));
    b.r.poner_repetir(Repetir::No);
    b.r.poner_aleatorio(true);
    b.hasta("aleatorio", |b| b.r.proximas().len() == 5);
    let mut p = b.r.proximas();
    p.sort();
    assert_eq!(p, [1, 3, 4, 5, 6], "todas menos la que suena, una vez cada una");
    b.r.cambiar_ids(|i| i + 100);
    b.hasta("otros identificadores", |b| b.r.estado().actual == Some(102) && b.r.proximas().iter().all(|&i| i > 100));
    b.r.cambiar_ids(|i| i - 100);
    b.r.poner_aleatorio(false);
    b.hasta("en su orden", |b| b.r.proximas() == [3, 4, 5, 6]);

    // sonando: la cola va antes que la lista, y luego se sigue por donde iba
    b.r.encolar(vec![6]);
    b.r.sonar();
    b.hasta_el_final();
    assert_eq!(b.abiertas(), [2, 6, 3, 4, 5, 6, 1]);
    let t = b.tramos().concat();
    assert_eq!(t.iter().map(|t| t.0).collect::<Vec<_>>(), [2, 6, 3, 4, 5, 6]);
    b.vistos.clear();
    b.r.sonar_proxima(4);
    b.hasta("saltar a una de las próximas", |b| b.abiertas().len() >= 3);
    assert_eq!(b.abiertas()[..3], [4, 5, 6]);
}

#[test]
fn repetir_una_y_parar_al_acabar() {
    let mut b = Banco::nuevo(E44, &[3 * S, 3 * S]);
    b.r.poner_repetir(Repetir::Una);
    b.sonar(&[1, 2]);
    b.hasta("tres vueltas", |b| b.abiertas().len() >= 3);
    b.r.poner_parar_al_acabar(true);
    b.hasta("parar", |b| !b.r.estado().sonando);
    let e = b.r.estado();
    assert!(!e.parar_al_acabar && e.actual == Some(1));
    b.hasta("al principio", |b| b.r.posicion() == 0.0);
    let t = b.tramos().remove(0);
    assert!(t.len() >= 3 && t.iter().all(|&x| x == (1, 0, 3 * S)), "{t:?}");
    // y se puede seguir
    b.r.poner_repetir(Repetir::No);
    b.r.sonar();
    b.hasta("la segunda", |b| b.r.estado().actual == Some(2));
}

#[test]
fn radio_automatica_y_anterior() {
    let mut b = Banco::con(E44, &[S, S, S], Falsa::nueva(8.0), vec![2, 3]);
    b.r.poner_radio_automatica(true);
    b.sonar(&[1]);
    b.hasta("la radio", |b| b.r.estado().actual == Some(3));
    assert_eq!(b.r.estado().contexto_nombre, "Radio · Prueba");
    b.r.pausar();
    b.r.saltar(0.0);
    b.r.anterior();
    b.hasta("la anterior", |b| b.r.estado().actual == Some(2) && b.r.estado().sonando);
}

#[test]
fn cuenta_lo_escuchado() {
    // a velocidad real: 3 segundos, y a la mitad ya cuenta
    let mut b = Banco::con(E44, &[3 * S], Falsa::nueva(1.0), vec![]);
    b.sonar(&[1]);
    let t0 = Instant::now();
    b.hasta("contarla", |b| b.visto(&Aviso::Contada(1)));
    let t = t0.elapsed().as_secs_f64();
    assert!((1.45..2.5).contains(&t), "{t}");
    b.hasta_el_final();
    b.vistos.extend(b.avisos.try_iter());
    let total: f64 = b.vistos.iter().filter_map(|a| if let Aviso::Escuchado(1, s) = a { Some(*s) } else { None }).sum();
    assert!((2.8..3.4).contains(&total), "{total}");
    assert!(b.visto(&Aviso::Duracion(1, 3.0)));
}

#[test]
fn normalizacion_y_ecualizador_al_momento() {
    let mut b = Banco::nuevo(E44, &[20 * S]);
    b.sonar(&[1]);
    b.hasta("sonar", |b| b.r.posicion() > 2.0);
    b.cambiar(1, |c| c.ganancia_db = -6.0);
    b.r.refrescar_ganancia();
    b.hasta("un poco más", |b| b.r.posicion() > 8.0);
    let mut a = Ajustes { encendido: true, preamp: -6.0, margen_automatico: false, ..Default::default() };
    a.ganancias = [0.0; 15];
    b.r.poner_ecualizador(&a);
    b.hasta_el_final();
    let d = &b.tarjeta.aperturas()[0].datos;
    let razon = |t: usize| {
        let x = &d[t * 8..][..4];
        f32::from_le_bytes([x[0], x[1], x[2], x[3]]) as f64 * 8388608.0 / (t + 1) as f64
    };
    assert_eq!(razon(S as usize), 1.0);
    let seis = 10f64.powf(-6.0 / 20.0);
    assert!((razon(7 * S as usize) - seis).abs() < 1e-3, "{}", razon(7 * S as usize));
    assert!((razon(19 * S as usize) - seis * seis).abs() < 1e-3, "{}", razon(19 * S as usize));
}

#[test]
fn mide_lo_que_suena_entero() {
    let mut b = Banco::nuevo(E44, &[]);
    let a = |bpm, s| Archivo::nuevo("ruido.wav", &ruidosa(E44, bpm, s));
    let archivos = [a(120.0, 20.0), a(97.0, 20.0), a(90.0, 4.0), a(140.0, 15.0)];
    for (i, a) in archivos.iter().enumerate() {
        let id = i as Id + 1;
        let c = Cancion { medir_tempo: id != 2, ..cancion(id, Origen::archivo(&a.0)) };
        b.lista.canciones.lock().unwrap().insert(id, c);
    }
    b.r.poner_ecualizador(&Ajustes { encendido: true, preamp: -12.0, ..Default::default() });
    b.sonar(&[1, 2, 3, 4]);
    b.hasta("medir la última", |b| b.vistos.iter().any(|a| matches!(a, Aviso::Tempo(4, _))));
    let aparte = |i: usize| {
        let que = audio::analisis::Que { sonoridad: true, tempo: true, onda: false };
        audio::analisis::analizar(&Origen::archivo(&archivos[i].0), que, &Freno::default(), || true).unwrap()
    };
    let medidas: Vec<_> = b.vistos.iter().filter_map(|a| if let Aviso::Medida(i, m) = a { Some((*i, m.clone())) } else { None }).collect();
    let tempos: Vec<_> = b.vistos.iter().filter_map(|a| if let Aviso::Tempo(i, t) = a { Some((*i, t.clone())) } else { None }).collect();
    // lo mismo que midiendo el archivo aparte; la de 4 segundos es demasiado corta
    let igual = |i: usize| (i as Id + 1, aparte(i).medida.unwrap());
    assert_eq!(medidas, [igual(0), igual(1), igual(3)]);
    assert_eq!(tempos, [(1, aparte(0).tempo.unwrap()), (4, aparte(3).tempo.unwrap())]);
    assert!((tempos[0].1.bpm - 120.0).abs() < 1.0 && (tempos[1].1.bpm - 140.0).abs() < 1.0, "{tempos:?}");
    let donde = |x: &dyn Fn(&Aviso) -> bool| b.vistos.iter().position(x).unwrap();
    assert!(donde(&|a| matches!(a, Aviso::Abierta(2))) < donde(&|a| matches!(a, Aviso::Medida(1, _))));

    // con fundido, la que entra no ha sonado entera
    b.r.poner_fundido(3.0, true);
    b.vistos.clear();
    b.sonar(&[1, 4]);
    b.hasta("la segunda", |b| b.r.estado().actual == Some(4));
    b.hasta_el_final();
    b.dormir(100);
    b.vistos.extend(b.avisos.try_iter());
    let medidas: Vec<_> = b.vistos.iter().filter_map(|a| if let Aviso::Medida(i, m) = a { Some((*i, m.clone())) } else { None }).collect();
    assert_eq!(medidas, [igual(0)]);
}

/// Órdenes al azar sin parar: no se cuelga, no suena nada inventado y se cierra enseguida.
#[test]
fn a_lo_loco() {
    let mut b = Banco::con(E44, &[S, 2 * S, 3 * S, S / 5, 5 * S], Falsa::nueva(20.0), vec![1, 2]);
    let red = Red::nueva(numerada(E44, 6, 3 * S));
    b.lista.canciones.lock().unwrap().insert(6, cancion(6, Origen::Flujo(Arc::new(DeRed(red)))));
    b.r.poner_repetir(Repetir::Todo);
    b.sonar(&[1, 2, 3, 4, 5, 6]);
    let mut x = 0x9E3779B97F4A7C15u64;
    let mut azar = |n: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x % n
    };
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(8) {
        match azar(14) {
            0 => b.r.siguiente(),
            1 => b.r.anterior(),
            2..=4 => b.r.saltar(azar(5000) as f64 / 1000.0),
            5 => b.r.sonar_o_pausar(),
            6 => b.r.encolar(vec![azar(6) + 1]),
            7 => b.r.poner_aleatorio(azar(2) == 0),
            8 => b.r.poner_exclusivo(azar(3) == 0, None),
            9 => b.r.refrescar_ganancia(),
            10 => b.r.poner_ecualizador(&Ajustes { encendido: azar(2) == 0, ..Default::default() }),
            11 => b.r.vaciar_cola(),
            12 => b.tarjeta.cambio_de_salida(),
            _ => b.r.sonar_desde(azar(3000) as f64 / 1000.0),
        }
        b.dormir(azar(40));
    }
    b.r.poner_exclusivo(false, None);
    b.r.poner_repetir(Repetir::No);
    b.r.poner_radio_automatica(false);
    b.r.vaciar_cola();
    b.vistos.extend(b.avisos.try_iter());
    b.dormir(700); // que se vea el último cambio de salida
    b.sonar(&[2, 3]);
    b.hasta("sigue vivo", |b| b.r.estado().contexto == "prueba" && b.r.proximas().is_empty() && b.r.estado().actual == Some(3) && b.r.estado().sonando);
    b.hasta_el_final();
    assert_eq!(b.tramos().pop().unwrap(), [(2, 0, 2 * S), (3, 0, 3 * S)]);
    for a in b.tarjeta.aperturas() {
        assert!(leidas(&a).iter().all(|&(c, t)| (1..=6).contains(&c) && t < 5 * S), "suena algo que no es de ninguna");
    }
    assert_eq!(b.tarjeta.t.lock().unwrap().max_abiertas, 1);
    let t0 = Instant::now();
    drop(b);
    assert!(t0.elapsed() < Duration::from_secs(1));
}
