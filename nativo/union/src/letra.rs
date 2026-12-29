//! De dónde sale la letra de cada canción: la suya (su `.lrc` o sus etiquetas), la de LRCLIB o la de una dirección que ha puesto
//! el usuario. Todo esto puede tardar.

use crate::nucleo::{Nucleo, para_red, tomar};
use datos::ajustes::{Ajustes, de_ruta, poner_ruta};
use datos::cancion::marca;
use datos::letras::{self, Linea, Propia};
use red::{Cancel, Entry};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fuente {
    #[default]
    Archivo,
    Lrclib,
    Url,
}

/// La letra que toca, o por qué no la hay.
#[derive(Debug, Default)]
pub struct Letra {
    pub lineas: Vec<Linea>,
    pub de: Fuente,
    pub motivo: Option<String>,
    /// Sirve de algo volver a preguntar ya a LRCLIB.
    pub otra_vez: bool,
}

/// Lo que ha dado LRCLIB.
#[derive(Debug, Default)]
pub struct DeLrclib {
    pub lineas: Vec<Linea>,
    /// `None`: no se sabe de qué entrada es (o no hay letra).
    pub entrada: Option<Entry>,
    /// Por qué no hay letra (`None`: sencillamente no la tiene).
    pub motivo: Option<String>,
    pub otra_vez: bool,
}

/// Lo que ha elegido el usuario para esa canción (`None`: lo de siempre), y la dirección que puso.
pub fn eleccion(a: &Ajustes, ruta: &str) -> (Option<Fuente>, Option<String>) {
    let url = de_ruta(&a.lyric_urls, ruta).cloned();
    let de = match de_ruta(&a.lyric_sources, ruta).map(String::as_str) {
        Some("url") if url.is_some() => Some(Fuente::Url),
        Some("lrclib") => Some(Fuente::Lrclib),
        _ => None,
    };
    (de, url)
}

/// Lo apunta en los ajustes. `suya`: la canción trae letra (con ella, lo de siempre es usarla; sin ella, LRCLIB).
pub fn elegir(a: &mut Ajustes, ruta: &str, de: Fuente, suya: bool, url: &str) {
    let clave = match de {
        Fuente::Url => Some("url"),
        Fuente::Lrclib if suya => Some("lrclib"),
        _ => None,
    };
    poner_ruta(&mut a.lyric_sources, ruta, clave.map(str::to_owned));
    poner_ruta(&mut a.lyric_urls, ruta, Some(url.trim().to_owned()).filter(|u| !u.is_empty()));
}

impl Nucleo {
    /// La letra de la canción, de donde toque. `de_nuevo`: olvida lo guardado y pregunta otra vez. `buscando`: se llama si hay
    /// que preguntar fuera.
    pub fn letra(&self, ruta: &str, de_nuevo: bool, buscando: impl FnOnce(Fuente)) -> Letra {
        let (elegida, url, internet) = {
            let a = tomar(&self.ajustes);
            let (de, url) = eleccion(&a, ruta);
            (de, url, a.online_lyrics)
        };
        if let (Some(Fuente::Url), Some(url)) = (elegida, url) {
            buscando(Fuente::Url);
            return match self.letra_de_url(&url, de_nuevo) {
                Ok(lineas) => Letra { lineas, de: Fuente::Url, ..Default::default() },
                Err(x) => Letra { de: Fuente::Url, motivo: Some(x), ..Default::default() },
            };
        }
        // con la búsqueda en internet apagada, lo elegido de LRCLIB no se puede cumplir
        if elegida != Some(Fuente::Lrclib) || !internet {
            let lineas = self.letra_propia(ruta).lineas;
            if !lineas.is_empty() || !internet {
                return Letra { lineas, ..Default::default() };
            }
        }
        buscando(Fuente::Lrclib);
        if de_nuevo {
            self.olvidar_letra(ruta);
        }
        let x = self.letra_de_lrclib(ruta, false);
        let motivo = if x.lineas.is_empty() { x.motivo.or_else(|| Some("LRCLIB tampoco tiene la letra de esta canción".into())) } else { None };
        Letra { lineas: x.lineas, de: Fuente::Lrclib, motivo, otra_vez: x.otra_vez }
    }

    /// Deja guardada la de una canción que va a sonar, si es de fuera.
    pub fn adelantar_letra(&self, ruta: &str) {
        let fuera = {
            let a = tomar(&self.ajustes);
            a.online_lyrics || eleccion(&a, ruta).0 == Some(Fuente::Url)
        };
        if fuera {
            self.letra(ruta, false, |_| {});
        }
    }

    /// La que trae la canción: su `.lrc` o sus etiquetas.
    pub fn letra_propia(&self, ruta: &str) -> Propia {
        let nube = {
            let b = self.biblioteca();
            b.buscar(ruta).map(|i| b.cancion(i).es(marca::NUBE))
        };
        nube.map(|n| letras::cargar(ruta, n, &self.linea)).unwrap_or_default()
    }

    /// La de LRCLIB. `quien`: hace falta saber de qué entrada sale, aunque haya que volver a preguntarlo.
    pub fn letra_de_lrclib(&self, ruta: &str, quien: bool) -> DeLrclib {
        let cancion = {
            let b = self.biblioteca();
            match b.buscar(ruta) {
                Some(i) => para_red(&b, i),
                None => return Default::default(),
            }
        };
        let Ok(x) = self.letras.find(&cancion, &Cancel::new()) else { return Default::default() };
        if let Some(t) = &x.text {
            let lineas = letras::leer(t);
            if !lineas.is_empty() {
                let entrada = x.entry.or_else(|| quien.then(|| self.letras.identify(&cancion, t)).flatten());
                return DeLrclib { lineas, entrada, motivo: None, otra_vez: true };
            }
        }
        match x.error {
            Some(e) => DeLrclib { motivo: Some(e.into()), otra_vez: true, ..Default::default() },
            None => DeLrclib { motivo: x.instrumental.then(|| "Instrumental según LRCLIB".into()), otra_vez: self.letras.next_lookup(&cancion).is_some(), ..Default::default() },
        }
    }

    /// La de una dirección; el error es para enseñarlo.
    pub fn letra_de_url(&self, url: &str, de_nuevo: bool) -> Result<Vec<Linea>, String> {
        let b = self.letras.from_url(url, de_nuevo, &Cancel::new())?;
        Some(letras::leer(&letras::descifrar(&b))).filter(|v| !v.is_empty()).ok_or_else(|| "Ahí no hay ninguna letra.".into())
    }

    /// Que la letra de LRCLIB de esa canción se vuelva a preguntar.
    pub fn olvidar_letra(&self, ruta: &str) {
        let cancion = {
            let b = self.biblioteca();
            b.buscar(ruta).map(|i| para_red(&b, i))
        };
        if let Some(c) = cancion {
            self.letras.forget(&c);
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn de_donde_sale() {
        let mut a = Ajustes::default();
        assert_eq!(eleccion(&a, r"X:\a.mp3"), (None, None));
        elegir(&mut a, r"X:\a.mp3", Fuente::Url, true, " https://x.test/a.lrc ");
        assert_eq!(eleccion(&a, r"x:\A.MP3"), (Some(Fuente::Url), Some("https://x.test/a.lrc".into())));
        // al volver a la suya, la dirección se queda apuntada
        elegir(&mut a, r"X:\a.mp3", Fuente::Archivo, true, "https://x.test/a.lrc");
        assert_eq!(eleccion(&a, r"X:\a.mp3"), (None, Some("https://x.test/a.lrc".into())));
        elegir(&mut a, r"X:\a.mp3", Fuente::Lrclib, true, "");
        assert_eq!(eleccion(&a, r"X:\a.mp3"), (Some(Fuente::Lrclib), None));
        // sin letra propia, LRCLIB es lo de siempre: no se apunta nada
        elegir(&mut a, r"X:\a.mp3", Fuente::Lrclib, false, "");
        assert_eq!((&a.lyric_sources, &a.lyric_urls), (&None, &None));
    }
}
