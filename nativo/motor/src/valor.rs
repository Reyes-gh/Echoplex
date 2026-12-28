//! Valores de las propiedades y su lectura desde el texto del XAML, con las mismas reglas que WPF.

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Color { pub a: u8, pub r: u8, pub g: u8, pub b: u8 }

/// Izquierda, arriba, derecha y abajo (márgenes, rellenos, bordes); en las esquinas, en el orden de WPF.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Cuatro(pub f32, pub f32, pub f32, pub f32);

/// Ancho de una columna o alto de una fila.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Largo { Auto, Fijo(f32), Parte(f32) }

pub fn numero(s: &str) -> Option<f32> { s.trim().parse::<f32>().ok().filter(|n| n.is_finite()) }

/// Una medida: `Auto` y `NaN` son «sin medida».
pub fn medida(s: &str) -> Option<f32> { numero(s) }

pub fn cuatro(s: &str) -> Option<Cuatro> {
    let v = s.split([',', ' ']).filter(|x| !x.is_empty()).map(numero).collect::<Option<Vec<_>>>()?;
    match v[..] { [a] => Some(Cuatro(a, a, a, a)), [a, b] => Some(Cuatro(a, b, a, b)), [a, b, c, d] => Some(Cuatro(a, b, c, d)), _ => None }
}

pub fn largo(s: &str) -> Option<Largo> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("auto") { return Some(Largo::Auto); }
    match s.strip_suffix('*') { Some("") => Some(Largo::Parte(1.0)), Some(n) => numero(n).map(Largo::Parte), None => numero(s).map(Largo::Fijo) }
}

pub fn color(s: &str) -> Option<Color> {
    let s = s.trim();
    let Some(h) = s.strip_prefix('#') else {
        return Some(match s { "Transparent" => Color { a: 0, r: 255, g: 255, b: 255 }, "White" => Color { a: 255, r: 255, g: 255, b: 255 }, "Black" => Color { a: 255, r: 0, g: 0, b: 0 }, _ => return None });
    };
    if !h.is_ascii() { return None; }
    let n = u32::from_str_radix(h, 16).ok()?;
    // #RGB y #ARGB repiten cada cifra
    let n = match h.len() {
        8 => n, 6 => 0xFF00_0000 | n,
        3 | 4 => { let n = if h.len() == 3 { 0xF000 | n } else { n }; (0..4).fold(0, |t, i| t | ((n >> (i * 4)) & 15) * 17 << (i * 8)) }
        _ => return None,
    };
    let [a, r, g, b] = n.to_be_bytes();
    Some(Color { a, r, g, b })
}

/// `0:0:0.42`, `0:0:12` → segundos.
pub fn duracion(s: &str) -> Option<f32> { let v = s.split(':').map(numero).collect::<Option<Vec<_>>>()?; (v.len() == 3).then(|| v[0] * 3600.0 + v[1] * 60.0 + v[2]) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn textos() {
        assert_eq!(cuatro("12,0,0,1"), Some(Cuatro(12.0, 0.0, 0.0, 1.0)));
        assert_eq!(cuatro("24,0"), Some(Cuatro(24.0, 0.0, 24.0, 0.0)));
        assert_eq!(cuatro("1,2,3"), None);
        assert_eq!((largo("*"), largo("2.5*"), largo("Auto"), largo("46")), (Some(Largo::Parte(1.0)), Some(Largo::Parte(2.5)), Some(Largo::Auto), Some(Largo::Fijo(46.0))));
        assert_eq!(color("#00E5FF"), Some(Color { a: 255, r: 0, g: 229, b: 255 }));
        assert_eq!(color("#8FFF"), Some(Color { a: 0x88, r: 255, g: 255, b: 255 }));
        assert_eq!((color("#12"), color("#ñÑ"), medida("Auto")), (None, None, None));
        assert_eq!(duracion("0:0:0.42"), Some(0.42));
    }
}
