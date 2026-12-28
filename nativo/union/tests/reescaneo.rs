//! Lo que tiene que aguantar un reescaneo y un cierre: la que suena, las favoritas, los ajustes y la sesión.

mod comun;
#[path = "../../audio/tests/comun/mod.rs"]
mod tarjeta;

use comun::*;
use datos::cancion::marca;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use union_echoplex::{Aviso, Casa, Opciones};

#[test]
fn reescaneo_y_sesion() {
    let base = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("reescaneo");
    let _ = std::fs::remove_dir_all(&base);
    let (dir, disco) = (base.join("datos"), base.join("musica").join("Disco"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(&disco).unwrap();
    let poner = |n: &str| std::fs::write(disco.join(format!("{n}.mp3")), mp3(n, "Alguien", "Disco", 32.0)).unwrap();
    ["b", "c", "d"].into_iter().for_each(poner);
    let s = json!({ "MusicRoots": [base.join("musica")], "BpmFromDeezer": false, "Volume": 0.4 });
    std::fs::write(dir.join("settings.json"), s.to_string()).unwrap();
    // SAFETY: la prueba aún no ha creado hilos que miren el entorno
    unsafe { std::env::set_var("ECHOPLEX_DATA", &dir) };
    datos_de_prueba();

    let bibliotecas = Arc::new(AtomicUsize::new(0));
    let abrir = || {
        let b = bibliotecas.clone();
        b.store(0, SeqCst);
        let o = Opciones { sitios: sin_internet(), sistema: Some(Arc::new(tarjeta::Falsa::nueva(1.0))), escucha: [127, 0, 0, 1].into(), ..Opciones::nuevas((9, 9, 9)) };
        let casa = Casa::abrir(o, move |a| {
            if matches!(a, Aviso::Biblioteca { .. }) {
                b.fetch_add(1, SeqCst);
            }
        })
        .unwrap();
        esperar("biblioteca", 10, || bibliotecas.load(SeqCst) == 1);
        casa
    };
    let casa = abrir();
    let contexto = format!("folder:{}", disco.display());
    let v = casa.canciones_de_contexto(&contexto).unwrap();
    assert_eq!(v.len(), 3);
    assert!(casa.sonar(&contexto, Some(v[1])));
    let actual = |casa: &Casa| {
        let (b, i) = casa.cancion_de(casa.reproductor().estado().actual?)?;
        Some(b.nombre_archivo(i).to_owned())
    };
    esperar("suena la c", 10, || casa.reproductor().estado().sonando && actual(&casa).as_deref() == Some("c"));
    casa.favorita(v[2], true);

    // una nueva por delante: cambian todos los números
    poner("a");
    std::fs::remove_file(disco.join("b.mp3")).unwrap();
    casa.reescanear();
    esperar("otra biblioteca", 10, || bibliotecas.load(SeqCst) == 2);
    assert_eq!(actual(&casa).as_deref(), Some("c"));
    assert!(casa.reproductor().estado().sonando);
    esperar("la siguiente, en su sitio", 5, || {
        casa.reproductor().la_siguiente().and_then(|id| casa.cancion_de(id)).is_some_and(|(b, i)| b.nombre_archivo(i) == "d")
    });
    let favoritas = |casa: &Casa| {
        let b = casa.biblioteca();
        (0..b.len() as u32).filter(|&i| b.cancion(i).es(marca::FAVORITA)).map(|i| b.nombre_archivo(i).to_owned()).collect::<Vec<_>>()
    };
    assert_eq!(favoritas(&casa), ["d"]);
    esperar("BPM calculados", 20, || {
        let b = casa.biblioteca();
        b.canciones.iter().all(|c| c.bpm_calculado > 0)
    });
    casa.cambiar_ajustes(|a| (a.volume, a.crossfade) = (0.25, 99.0));
    casa.cerrar();

    let casa = abrir();
    let e = casa.reproductor().estado();
    assert_eq!((actual(&casa).as_deref(), e.sonando, e.volumen, e.contexto.as_str()), (Some("c"), false, 0.25, contexto.as_str()));
    assert_eq!(casa.ajustes().crossfade, 10.0);
    assert_eq!(favoritas(&casa), ["d"]);
    assert!(casa.sonar(&contexto, None));
    esperar("suena", 10, || casa.reproductor().estado().sonando);
}
