//! Compara con los resultados de la versión en C# (la consola `oro-audio`):
//! `comprobar <carpeta de sonidos> <carpeta de salida de oro-audio> [windows|sin-windows]`
use audio::analisis::{analizar, Que};
use audio::decodificar::{abrir, SIN_WINDOWS, SOLO_WINDOWS};
use audio::ecualizador::{frecuencias_curva, Ajustes, Cadena, Diseno, Procesador};
use audio::mp3::CodificadorMp3;
use audio::onda::sha1;
use audio::origen::{Freno, Origen};
use std::path::Path;
use std::sync::atomic::Ordering;

fn pcm(origen: &Origen) -> Result<(audio::formato::Formato, i64, Vec<u8>), audio::decodificar::Error> {
    let mut l = abrir(origen, &Freno::default())?;
    let mut v = Vec::new();
    loop {
        let b = l.rellenar()?;
        if b.is_empty() {
            break;
        }
        v.extend_from_slice(b);
        let n = b.len();
        l.consumir(n);
    }
    Ok((l.formato(), l.duracion(), v))
}

/// Tras un salto directo (atrás y adelante, a mitad de un bloque o al principio) sale lo mismo que decodificando desde el
/// principio. Los que no lo tienen exacto dicen que no, y el reproductor decodifica y tira.
fn saltos(o: &Origen, f: &audio::formato::Formato, v: &[u8]) -> u32 {
    let (trama, total) = (f.trama(), v.len() / f.trama());
    let mut l = abrir(o, &Freno::default()).unwrap();
    let mut peor = std::time::Duration::ZERO;
    for t in [total / 2, total / 3 + 17, 0, 1, total * 9 / 10, 4096, total - 1, total / 7] {
        let t0 = std::time::Instant::now();
        if !l.saltar(t as u64).unwrap() {
            return 0;
        }
        let (mut en, fin) = (t * trama, (t * trama + 30000).min(v.len()));
        assert_eq!(l.posicion(), en as u64);
        while en < fin {
            let b = l.rellenar().unwrap();
            let n = b.len().min(fin - en);
            if n == 0 || b[..n] != v[en..en + n] {
                println!("    SALTO MAL a la trama {t} de {total}");
                return 1;
            }
            l.consumir(n);
            en += n;
        }
        peor = peor.max(t0.elapsed());
    }
    println!("    saltos directos exactos (el peor, {:.1} ms)", peor.as_secs_f64() * 1000.0);
    0
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (sonidos, oro) = (Path::new(&a[1]), Path::new(&a[2]));
    match a.get(3).map(|s| s.as_str()) {
        Some("windows") => SOLO_WINDOWS.store(true, Ordering::Relaxed),
        Some("sin-windows") => SIN_WINDOWS.store(true, Ordering::Relaxed),
        _ => {}
    }
    let mut mal = 0;
    for linea in std::fs::read_to_string(oro.join("oro.txt")).unwrap().lines() {
        let c: Vec<&str> = linea.split('|').collect();
        let origen = Origen::archivo(sonidos.join(c[0]));
        let r = pcm(&origen);
        if c[1] == "ERROR" {
            println!("{:<16} C# no lo abre; aquí: {}", c[0], r.map(|r| r.0.texto()).unwrap_or_else(|e| e.to_string()));
            continue;
        }
        let (f, dur, v) = match r {
            Ok(r) => r,
            Err(e) => {
                println!("{:<16} {e}", c[0]);
                mal += 1;
                continue;
            }
        };
        let num = |i: usize| c[i].parse::<f64>().unwrap();
        let igual = sha1(&v).iter().map(|b| format!("{b:02x}")).collect::<String>() == c[6];
        let r = analizar(&origen, Que { sonoridad: true, tempo: true, onda: true }, &Freno::default(), || true).unwrap();
        let (m, t, o) = (r.medida.unwrap(), r.tempo, r.onda.unwrap());
        let suya: Vec<u8> = (0..800).map(|i| u8::from_str_radix(&c[12][i * 2..i * 2 + 2], 16).unwrap()).collect();
        let onda = o.iter().zip(&suya).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        let dif = [(m.lufs - num(7)).abs(), (m.pico - num(8)).abs(), t.map_or(0.0, |t| (t.bpm - num(10)).abs()), t.map_or(0.0, |t| (t.seguridad - num(11)).abs())];
        let ok = igual && dif.iter().all(|d| *d < 1e-6) && onda == 0;
        mal += !ok as u32;
        println!(
            "{:<16} {} · PCM {} ({} bytes, C# {}) · duración {:+} · LUFS {:.2} dif {:.1e} · pico dif {:.1e} · BPM {:.2} dif {:.1e}, seguridad dif {:.1e} · onda dif máx {}",
            c[0], if ok { "IGUAL   " } else { "DISTINTO" }, if igual { "idéntico" } else { "otro" }, v.len(), c[4],
            dur - c[5].parse::<i64>().unwrap(), m.lufs, dif[0], dif[1], t.map_or(0.0, |t| t.bpm), dif[2], dif[3], onda
        );
        mal += saltos(&origen, &f, &v);
    }

    // ecualizador
    let prueba: [([f64; 15], f64, bool, f64); 5] = [
        ([6.0; 15], 0.0, false, 0.0),
        ([12.0, 9.0, 6.0, 3.0, 0.0, -3.0, -6.0, -3.0, 0.0, 2.0, 4.0, 6.0, 8.0, 10.0, 12.0], 3.0, true, -4.5),
        ([0.0; 15], -6.0, false, 2.0),
        ([0.0; 15], 0.0, false, -7.0),
        (std::array::from_fn(|i| if i % 2 == 0 { -12.0 } else { 12.0 }), 12.0, false, 6.0),
    ];
    let (mut peor, mut distintas, mut total, mut peor_curva) = (0f32, 0usize, 0usize, 0f64);
    for (q, (g, pre, auto, db)) in prueba.iter().enumerate() {
        for (hz, ch) in [(44100u32, 2u16), (48000, 6), (22050, 1), (192000, 2)] {
            let mut x = 12345u32;
            let mut s: Vec<f32> = (0..hz as usize / 2 * ch as usize)
                .map(|_| {
                    x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                    x as i32 as f32 / 2147483648f32 * 0.6
                })
                .collect();
            let mut p = Procesador::nuevo(hz, ch);
            let lineal = |db: f64| 10f64.powf(db / 20.0);
            p.poner_ganancia(lineal(*db), true);
            let ajuste = |on, g: &[f64], auto| Cadena::nueva(&Ajustes::nuevos(on, g, *pre, auto), hz, ch);
            p.poner_cadena(ajuste(true, g, *auto));
            for (k, b) in s.chunks_mut(1000 * ch as usize).enumerate() {
                if k == 5 {
                    p.poner_cadena(ajuste(true, &prueba[(q + 1) % 5].0, false));
                }
                if k == 7 {
                    p.poner_ganancia(lineal(*db - 3.0), false);
                }
                if k == 9 {
                    p.poner_cadena(ajuste(false, g, *auto));
                }
                p.procesar(b);
                p.sobrante();
            }
            let suyo = std::fs::read(oro.join(format!("eq-{q}-{hz}-{ch}.bin"))).unwrap();
            for (a, b) in s.iter().zip(suyo.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap()))) {
                total += 1;
                distintas += (*a != b) as usize;
                peor = peor.max((a - b).abs());
            }
            let d = Diseno::nuevo(&Ajustes::nuevos(true, g, *pre, *auto), hz as f64);
            let mut r = d.respuesta(&frecuencias_curva(hz as f64, 64));
            r.push(d.margen_db);
            let suya = std::fs::read(oro.join(format!("curva-{q}-{hz}.bin"))).unwrap();
            for (a, b) in r.iter().zip(suya.chunks_exact(8).map(|b| f64::from_le_bytes(b.try_into().unwrap()))) {
                peor_curva = peor_curva.max((a - b).abs());
            }
        }
    }
    println!("ecualizador: {total} muestras, {distintas} distintas, diferencia máxima {peor:e}; curva y margen: {peor_curva:e} dB");
    mal += (peor > 1e-6 || peor_curva > 1e-9) as u32;

    for kbps in [128, 320] {
        let suyo = std::fs::read(oro.join(format!("cod-{kbps}.mp3"))).unwrap();
        let mio = || -> Result<Vec<u8>, audio::decodificar::Error> {
            let (f, _, v) = pcm(&Origen::archivo(sonidos.join("e16-44100.wav")))?;
            let mut c = CodificadorMp3::nuevo(f.hz, f.canales, kbps)?;
            let mut mp3 = Vec::new();
            v.chunks(88200).try_for_each(|b| c.codificar(b, &mut mp3))?;
            c.acabar(&mut mp3)?;
            Ok(mp3)
        };
        match mio() {
            Ok(m) => {
                println!("MP3 a {kbps}: {} bytes, C# {}: {}", m.len(), suyo.len(), if m == suyo { "idéntico" } else { "otro" });
                mal += (m != suyo) as u32;
            }
            Err(e) => println!("MP3 a {kbps}: {e}"),
        }
    }
    println!("{}", if mal == 0 { "TODO IGUAL".into() } else { format!("{mal} con diferencias") });
}
