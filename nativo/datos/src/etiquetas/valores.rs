//! Textos y números de las etiquetas, leídos como .NET.

use std::borrow::Cow;

/// Los 148 géneros de ID3v1, por número.
#[rustfmt::skip]
const GENEROS: [&str; 148] = [
    "Blues", "Classic Rock", "Country", "Dance", "Disco", "Funk", "Grunge", "Hip-Hop", "Jazz", "Metal", "New Age", "Oldies", "Other",
    "Pop", "R&B", "Rap", "Reggae", "Rock", "Techno", "Industrial", "Alternative", "Ska", "Death Metal", "Pranks", "Soundtrack",
    "Euro-Techno", "Ambient", "Trip-Hop", "Vocal", "Jazz+Funk", "Fusion", "Trance", "Classical", "Instrumental", "Acid", "House", "Game",
    "Sound Clip", "Gospel", "Noise", "Alternative Rock", "Bass", "Soul", "Punk", "Space", "Meditative", "Instrumental Pop",
    "Instrumental Rock", "Ethnic", "Gothic", "Darkwave", "Techno-Industrial", "Electronic", "Pop-Folk", "Eurodance", "Dream",
    "Southern Rock", "Comedy", "Cult", "Gangsta", "Top 40", "Christian Rap", "Pop/Funk", "Jungle", "Native American", "Cabaret",
    "New Wave", "Psychedelic", "Rave", "Showtunes", "Trailer", "Lo-Fi", "Tribal", "Acid Punk", "Acid Jazz", "Polka", "Retro", "Musical",
    "Rock & Roll", "Hard Rock", "Folk", "Folk/Rock", "National Folk", "Swing", "Fusion", "Bebob", "Latin", "Revival", "Celtic",
    "Bluegrass", "Avantgarde", "Gothic Rock", "Progressive Rock", "Psychedelic Rock", "Symphonic Rock", "Slow Rock", "Big Band", "Chorus",
    "Easy Listening", "Acoustic", "Humour", "Speech", "Chanson", "Opera", "Chamber Music", "Sonata", "Symphony", "Booty Bass", "Primus",
    "Porn Groove", "Satire", "Slow Jam", "Club", "Tango", "Samba", "Folklore", "Ballad", "Power Ballad", "Rhythmic Soul", "Freestyle",
    "Duet", "Punk Rock", "Drum Solo", "A Cappella", "Euro-House", "Dance Hall", "Goa", "Drum & Bass", "Club-House", "Hardcore", "Terror",
    "Indie", "BritPop", "Negerpunk", "Polsk Punk", "Beat", "Christian Gangsta Rap", "Heavy Metal", "Black Metal", "Crossover",
    "Contemporary Christian", "Christian Rock", "Merengue", "Salsa", "Thrash Metal", "Anime", "Jpop", "Synthpop",
];

/// El género que toca a «17» o «(17)»; `None` si no es un número de género.
pub fn genero(texto: &str) -> Option<&'static str> {
    let entre = texto.strip_prefix('(').filter(|_| texto.encode_utf16().count() > 2).and_then(|t| t.find(')').and_then(|i| t.get(..i)));
    let n = entre.and_then(byte).or_else(|| byte(texto))?;
    genero_n(n)
}

pub fn genero_n(n: u8) -> Option<&'static str> {
    GENEROS.get(n as usize).copied()
}

fn byte(t: &str) -> Option<u8> {
    entero(t).and_then(|n| u8::try_from(n).ok())
}

/// `uint.TryParse`: admite espacios alrededor y signo.
pub fn entero(t: &str) -> Option<u32> {
    let t = t.trim_end_matches('\0').trim_matches(|c: char| matches!(c, '\t'..='\r' | ' '));
    let (menos, t) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse().ok().filter(|n| !menos || *n == 0)
}

/// El número de antes de la barra: «3/12».
pub fn antes_de_barra(t: &str) -> u32 {
    entero(t.split('/').next().unwrap_or("")).unwrap_or(0)
}

/// El año, de las cuatro primeras letras de una fecha.
pub fn ano(t: &str) -> u32 {
    if t.encode_utf16().count() < 4 { 0 } else { entero(&t.chars().take(4).collect::<String>()).unwrap_or(0) }
}

/// `double.TryParse` con punto decimal, sin depender del idioma de Windows.
pub fn decimal(t: &str) -> Option<f64> {
    let t = t.trim_end_matches('\0').trim_matches(|c: char| matches!(c, '\t'..='\r' | ' '));
    // «inf» y «nan» los entiende Rust, pero aquí no son números
    t.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E')).then(|| t.parse().ok()).flatten()
}

/// Un BPM con decimales («127.98» o «127,98»). En C# dependía del idioma: en español, «127.98» salía 12798.
pub fn bpm(t: &str) -> u32 {
    decimal(&t.replace(',', ".")).filter(|v| *v >= 0.0).map_or(0, |v| v.round_ties_even() as u32)
}

/// «-6.32 dB».
pub fn decibelios(t: &str) -> Option<f64> {
    let n = t.len().wrapping_sub(2);
    match t.get(n..) {
        Some(f) if f.eq_ignore_ascii_case("db") => decimal(t.get(..n)?),
        _ => decimal(t),
    }
}

pub fn latin1(b: &[u8]) -> String {
    b.iter().map(|b| *b as char).collect()
}

pub fn utf8(b: &[u8]) -> String {
    sin_marca(String::from_utf8_lossy(b))
}

pub fn utf16(b: &[u8], alto: bool) -> String {
    let (pares, resto) = b.as_chunks::<2>();
    let u = pares.iter().map(|p| if alto { u16::from_be_bytes(*p) } else { u16::from_le_bytes(*p) });
    let mut s: String = char::decode_utf16(u).map(|c| c.unwrap_or('\u{fffd}')).collect();
    if !resto.is_empty() {
        s.push('\u{fffd}');
    }
    sin_marca(s.into())
}

/// Sin la marca de orden de bytes del principio.
fn sin_marca(s: Cow<str>) -> String {
    match s.strip_prefix(['\u{feff}', '\u{fffe}']) {
        Some(r) => r.to_string(),
        None => s.into_owned(),
    }
}

/// UTF-16 de WMA, hasta el primer cero.
pub fn hasta_cero(s: String) -> String {
    match s.find('\0') {
        Some(i) => s[..i].to_string(),
        None => s,
    }
}

/// Dónde está el final (uno o dos ceros, alineados) de un texto desde `ini`.
pub fn fin_texto(b: &[u8], ini: usize, ancho: usize) -> Option<usize> {
    let mut i = ini;
    while i + ancho <= b.len() {
        if b[i..i + ancho].iter().all(|x| *x == 0) {
            return Some(i);
        }
        i += ancho;
    }
    None
}
