//! Una canción: 104 bytes, sin una sola cadena propia (los textos son números de [`crate::texto::Textos`]).

use crate::texto::{IdTexto, clave};

/// Lo que se sabe de una canción con sí o no.
pub mod marca {
    /// Archivo que está solo en la nube (OneDrive): leerlo lo descarga.
    pub const NUBE: u16 = 1;
    pub const FAVORITA: u16 = 1 << 1;
    /// Se enseña (y se ordena por) el nombre del archivo en vez del título.
    pub const NOMBRE_ARCHIVO: u16 = 1 << 2;
    /// Sus etiquetas ya están leídas: no hace falta volver a abrirla.
    pub const LEIDA: u16 = 1 << 3;
    /// Hay etiquetas suyas guardadas (aunque sean de una versión anterior).
    pub const CON_ETIQUETAS: u16 = 1 << 4;
    /// Las guardadas son de la versión actual (la revisión de la biblioteca solo mira esas).
    pub const ACTUAL: u16 = 1 << 5;
    pub const SIN_TITULO: u16 = 1 << 6;
    pub const SIN_ARTISTA: u16 = 1 << 7;
    pub const SIN_ALBUM: u16 = 1 << 8;
    pub const SIN_PISTA: u16 = 1 << 9;
    /// Ni etiquetas ni duración: dañada o de un formato que no se entiende.
    pub const ILEGIBLE: u16 = 1 << 10;
    /// De un recopilatorio («Various Artists»): no cuenta como artista propio.
    pub const RECOPILATORIO: u16 = 1 << 11;
    pub const BPM_SEGURO: u16 = 1 << 12;
    pub const BPM_CALCULANDO: u16 = 1 << 13;
    pub const EN_LINEA: u16 = 1 << 14;
}

#[derive(Clone, Copy, Debug)]
pub struct Cancion {
    pub tam: u64,
    /// Última modificación, en hora universal (ticks de .NET).
    pub modificada: i64,
    pub creada: i64,
    /// Su carpeta (número en [`crate::Biblioteca`]).
    pub carpeta: u32,
    /// Nombre del archivo.
    pub archivo: IdTexto,
    /// El de las etiquetas, o el sacado del nombre del archivo.
    pub titulo: IdTexto,
    pub artista: IdTexto,
    pub album: IdTexto,
    /// Artista del álbum (vacío si no lo dicen).
    pub artista_album: IdTexto,
    pub genero: IdTexto,
    /// A qué artista pertenece en Artistas.
    pub de_artista: IdTexto,
    /// El artista sin colaboraciones.
    pub principal: IdTexto,
    pub pista: u32,
    pub disco: u32,
    pub ano: u32,
    /// Duración en milisegundos (0 = no se sabe).
    pub ms: u32,
    /// ReplayGain: dB y picos lineales (NaN = no lo trae).
    pub ganancia: f32,
    pub ganancia_album: f32,
    pub pico: f32,
    pub pico_album: f32,
    /// Pulsaciones por minuto: de las etiquetas, de internet y calculadas (0 = no se sabe).
    pub bpm_etiqueta: u16,
    pub bpm_red: u16,
    pub bpm_calculado: u16,
    pub marcas: u16,
}

impl Default for Cancion {
    fn default() -> Self {
        Self {
            tam: 0,
            modificada: 0,
            creada: 0,
            carpeta: 0,
            archivo: 0,
            titulo: 0,
            artista: 0,
            album: 0,
            artista_album: 0,
            genero: 0,
            de_artista: 0,
            principal: 0,
            pista: 0,
            disco: 0,
            ano: 0,
            ms: 0,
            ganancia: f32::NAN,
            ganancia_album: f32::NAN,
            pico: f32::NAN,
            pico_album: f32::NAN,
            bpm_etiqueta: 0,
            bpm_red: 0,
            bpm_calculado: 0,
            marcas: 0,
        }
    }
}

impl Cancion {
    pub fn es(&self, m: u16) -> bool {
        self.marcas & m != 0
    }

    pub fn poner(&mut self, m: u16, si: bool) {
        if si { self.marcas |= m } else { self.marcas &= !m }
    }

    pub fn segundos(&self) -> Option<f64> {
        (self.ms > 0).then_some(self.ms as f64 / 1000.0)
    }

    /// El BPM: manda el de las etiquetas; si no, el de internet, y si tampoco, el calculado.
    pub fn bpm(&self) -> u32 {
        [self.bpm_etiqueta, self.bpm_red, self.bpm_calculado].into_iter().find(|b| *b > 0).unwrap_or(0) as u32
    }

    /// Aún no hay BPM que enseñar y se está calculando.
    pub fn bpm_cargando(&self) -> bool {
        self.es(marca::BPM_CALCULANDO) && self.bpm() == 0
    }

    /// El que se enseña es el calculado y el cálculo no salió seguro.
    pub fn bpm_dudoso(&self) -> bool {
        self.bpm_etiqueta == 0 && self.bpm_red == 0 && self.bpm_calculado > 0 && !self.es(marca::BPM_SEGURO)
    }

    /// De dónde sale el BPM y, si es dudoso, por qué.
    pub fn bpm_ayuda(&self) -> &'static str {
        if self.bpm_cargando() {
            "Calculando el BPM con el audio que se está bajando para que suene"
        } else if self.bpm_etiqueta > 0 {
            "Pulsaciones por minuto, de las etiquetas del archivo"
        } else if self.bpm_red > 0 {
            "Pulsaciones por minuto, de Deezer"
        } else if self.bpm_calculado == 0 {
            "Pulsaciones por minuto"
        } else if self.es(marca::BPM_SEGURO) {
            "Pulsaciones por minuto, calculadas por Echoplex escuchando el audio"
        } else {
            "Aproximado: Echoplex lo calculó escuchando el audio, pero el ritmo admite más de una lectura y el cálculo no está seguro. \
             El de verdad puede ser otro: a menudo el doble, la mitad o 2/3 de este."
        }
    }

    /// Hay que leer sus etiquetas y se puede hacer sin descargarla.
    pub fn por_leer(&self) -> bool {
        !self.es(marca::LEIDA | marca::NUBE)
    }
}

const VARIOS: [&str; 10] =
    ["various artists", "various", "va", "v.a.", "v/a", "varios artistas", "varios", "artistas varios", "compilation", "recopilatorio"];

pub fn es_varios(artista_album: &str) -> bool {
    let a = artista_album.trim();
    a.len() <= 24 && VARIOS.iter().any(|v| clave(v) == clave(a))
}

const COLABORA: [&str; 8] = [" feat.", " feat ", " ft.", " ft ", " featuring ", " Feat.", " Ft.", " FEAT."];

/// Artista principal, sin colaboraciones («feat.», «ft.»).
pub fn principal(artista: &str) -> &str {
    let mut a = artista;
    for s in COLABORA {
        if let Some(i) = a.find(s).filter(|i| *i > 0) {
            a = a.get(..i).unwrap_or(a);
        }
    }
    a.trim().trim_end_matches(['(', '[']).trim()
}

/// «3:07», «1:02:09».
pub fn tiempo(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn separador(b: &[u8]) -> bool {
    matches!(b.first(), Some(b'-' | b'.' | b'_' | b')'))
}

/// El número de pista con el que empieza un nombre de archivo («01 - », «1-03. », «7) »…) y lo que ocupa.
/// Es la expresión `^(?:\d{1,2}[-.])?(?:(\d{2,3})(?:\s*[-._)]\s*|\s+)|(\d)\s*[-._)]\s*)` de C#, con su mismo orden de intentos.
pub fn prefijo_pista(nombre: &str) -> Option<(Option<u32>, usize)> {
    // lo que ocupan `n` cifras seguidas (también las de otros alfabetos, como `\d`)
    let cifras = |s: &str, n: usize| -> Option<usize> {
        let mut fin = 0;
        let mut it = s.char_indices();
        for _ in 0..n {
            let (i, c) = it.next()?;
            if !crate::texto::es_cifra(c) {
                return None;
            }
            fin = i + c.len_utf8();
        }
        Some(fin)
    };
    let blancos = |s: &str| s.len() - s.trim_start().len();
    let resto = |s: &str, solo_blancos: bool| -> Option<usize> {
        let b = blancos(s);
        if separador(s.as_bytes().get(b..)?) {
            return Some(b + 1 + blancos(s.get(b + 1..)?));
        }
        (solo_blancos && b > 0).then_some(b)
    };
    for disco in [2, 1, 0] {
        let mut ini = 0;
        if disco > 0 {
            let Some(f) = cifras(nombre, disco) else { continue };
            if !matches!(nombre.as_bytes().get(f), Some(b'-' | b'.')) {
                continue;
            }
            ini = f + 1;
        }
        let cola = nombre.get(ini..)?;
        for n in [3, 2, 1] {
            let Some(f) = cifras(cola, n) else { continue };
            if let Some(r) = cola.get(f..).and_then(|s| resto(s, n > 1)) {
                return Some((cola.get(..f).and_then(|x| x.parse().ok()), ini + f + r));
            }
        }
    }
    None
}

/// ¿Es una carpeta de disco («CD 1», «Disc 2», «Disco 1 - Directo»…)?
/// `^(cd|dis[ck]o?|disc|disk|volume|vol\.?)[\s._-]*\d{1,2}(\b.*)?$` sin mirar mayúsculas.
pub fn carpeta_de_disco(nombre: &str) -> bool {
    use crate::texto::{es_cifra, es_de_palabra};
    // «K» de Kelvin: .NET la da por igual a la k
    let bajo: String = nombre.chars().map(|c| if c == '\u{212a}' { 'k' } else { c.to_ascii_lowercase() }).collect();
    ["cd", "disco", "disko", "disc", "disk", "volume", "vol.", "vol"].iter().any(|p| {
        let Some(r) = bajo.strip_prefix(p) else { return false };
        let r = r.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | '-'));
        let n = r.chars().take_while(|c| es_cifra(*c)).count();
        let sigue = r.chars().nth(n);
        // con tres cifras no hay límite de palabra tras las dos primeras
        (1..=2).contains(&n) && sigue.is_none_or(|c| !es_de_palabra(c) && c != '\u{200d}' && c != '\u{200c}')
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn tamano() {
        assert_eq!(size_of::<Cancion>(), 104);
    }

    #[test]
    fn pistas() {
        let c = |s| prefijo_pista(s);
        assert_eq!(c("01 - Uno"), Some((Some(1), 5)));
        assert_eq!(c("1-03. Tres"), Some((Some(3), 6)));
        assert_eq!(c("7) Siete"), Some((Some(7), 3)));
        assert_eq!(c("7 Siete"), None);
        assert_eq!(c("99 Luftballons"), Some((Some(99), 3)));
        assert_eq!(c("1999"), None);
        assert_eq!(c("12.5 grados"), Some((Some(12), 3)));
        assert!(carpeta_de_disco("CD 1") && carpeta_de_disco("Disco 2 (directo)") && carpeta_de_disco("vol.3"));
        assert!(!carpeta_de_disco("CD 123") && !carpeta_de_disco("Discos 1") && !carpeta_de_disco("CD1_b") && !carpeta_de_disco("Disco"));
    }

    #[test]
    fn artistas() {
        assert_eq!(principal("Uno (feat. Dos)"), "Uno (feat. Dos)");
        assert_eq!(principal("Uno feat. Dos"), "Uno");
        assert_eq!(principal("Uno ( ft. Dos)"), "Uno");
        assert!(es_varios(" VARIOUS Artists ") && !es_varios("Varios Nombres"));
    }
}
