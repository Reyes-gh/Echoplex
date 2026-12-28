//! Colores dominantes de una portada, para la aurora de fondo.

/// Sin portada, o si es gris.
pub const DE_SERIE: [u32; 3] = [0x2383E2, 0x9B5DE5, 0x1FB59A];

/// Lado al que hay que reducir la portada antes de [`extraer`].
pub const LADO: usize = 32;

/// Tres colores vivos y distintos entre sí (agrupados por tono), 0xRRGGBB, de los píxeles BGRA (sin multiplicar por alfa) de la
/// portada reducida a [`LADO`]×[`LADO`].
pub fn extraer(bgra: &[u8]) -> [u32; 3] {
    // 12 cubetas de tono ponderadas por saturación y brillo: peso, rojo, verde y azul
    let mut cubetas = [[0f64; 4]; 12];
    for p in bgra.as_chunks::<4>().0 {
        let [b, g, r] = [p[0], p[1], p[2]].map(|v| v as f64 / 255.0);
        let (max, min) = (r.max(g.max(b)), r.min(g.min(b)));
        let sat = if max <= 0.0 { 0.0 } else { (max - min) / max };
        if max < 0.12 || sat < 0.12 {
            continue;
        }
        let peso = sat * sat * max;
        let c = &mut cubetas[(tono(r, g, b, max, min) / 30.0) as usize % 12];
        for (x, v) in c.iter_mut().zip([1.0, r, g, b]) {
            *x += v * peso;
        }
    }
    let mut con: Vec<&[f64; 4]> = cubetas.iter().filter(|c| c[0] > 0.0).collect();
    con.sort_by(|a, b| b[0].total_cmp(&a[0]));
    let mut sale = DE_SERIE;
    for i in 0..3 {
        match con.get(i) {
            Some(c) => sale[i] = vivo(c[1] / c[0], c[2] / c[0], c[3] / c[0]),
            None if i == 0 => break,
            // con menos de tres, el anterior girado
            None => sale[i] = (sale[i - 1] & 255) << 16 | sale[i - 1] >> 8,
        }
    }
    sale
}

fn tono(r: f64, g: f64, b: f64, max: f64, min: f64) -> f64 {
    let d = max - min;
    if d <= 0.0 {
        return 0.0;
    }
    let h = 60.0 * if max == r { (g - b) / d % 6.0 } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    if h < 0.0 { h + 360.0 } else { h }
}

/// Lleva el color a un brillo agradable como luz de fondo.
fn vivo(r: f64, g: f64, b: f64) -> u32 {
    let max = r.max(g.max(b));
    let k = if max > 0.0 { 0.85 / max } else { 1.0 };
    [r, g, b].into_iter().fold(0, |c, v| c << 8 | ((v * k).clamp(0.0, 1.0) * 255.0) as u32)
}
