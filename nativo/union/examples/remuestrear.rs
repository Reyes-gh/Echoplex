//! Para comparar con el C#: `remuestrear <carpeta de sonidos> <salida>` escribe el PCM remuestreado de cada uno.
use union_echoplex::remuestreo::*;

fn main() {
    audio::com::asegurar();
    let a: Vec<String> = std::env::args().skip(1).collect();
    std::fs::create_dir_all(&a[1]).unwrap();
    for f in std::fs::read_dir(&a[0]).unwrap().flatten() {
        let n = f.file_name().into_string().unwrap();
        for (desde, marca) in [(0.0, ""), (1.3, "+1.3")] {
            if n.ends_with(".sh") || n.ends_with(".png") {
                continue;
            }
            let hacer = || -> Result<Vec<u8>, audio::decodificar::Error> {
                let mut l = audio::decodificar::abrir(&audio::origen::Origen::archivo(f.path()), &Default::default())?;
                saltar_a(&mut *l, desde)?;
                let mut r = Remuestreador::nuevo(l.formato(), formato_mp3(&l.formato()))?;
                let mut v = Vec::new();
                while r.seguir(&mut *l, &mut v)? {}
                Ok(v)
            };
            match hacer() {
                Ok(v) => std::fs::write(format!("{}/{n}{marca}.pcm", a[1]), v).unwrap(),
                Err(e) => println!("{n}{marca}: {e}"),
            }
        }
    }
}
