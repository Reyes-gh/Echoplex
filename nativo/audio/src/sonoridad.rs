//! Sonoridad como la mide EBU R128 (la de ReplayGain 2.0), la normalización de volumen que sale de ella y `loudness.json`,
//! donde se guarda lo medido.

use crate::rutas::MapaRutas;
use serde_json::{Map, Value};
use std::f64::consts::PI;
use std::path::{Path, PathBuf};

/// Filtro de ponderación K, bloques de 400 ms que se solapan un 75 % y dos puertas (absoluta a −70 LUFS y relativa a 10 LU por
/// debajo) para que los silencios no cuenten. En 5.1 el canal de graves no cuenta y los traseros pesan 1,41.
pub struct Medidor {
    canales: usize,
    sub_bloque: u32,
    pre: [f64; 5],
    rlb: [f64; 2],
    memoria: Vec<[f64; 4]>,
    suma: f64,
    cuenta: u32,
    /// Energía de cada 100 ms: 5 minutos son 24 KB.
    sub_bloques: Vec<f64>,
    pico: f32,
}

impl Medidor {
    pub fn nuevo(hz: u32, canales: u16) -> Self {
        let fs = hz as f64;
        let canales = canales.max(1) as usize;
        // coeficientes de la norma recalculados para esta frecuencia (como libebur128)
        let (mut k, mut q) = ((PI * 1681.974450955533 / fs).tan(), 0.7071752369554196);
        let vh = 10f64.powf(3.999843853973347 / 20.0);
        let vb = vh.powf(0.4996667741545416);
        let mut a0 = 1.0 + k / q + k * k;
        let pre = [
            (vh + vb * k / q + k * k) / a0,
            2.0 * (k * k - vh) / a0,
            (vh - vb * k / q + k * k) / a0,
            2.0 * (k * k - 1.0) / a0,
            (1.0 - k / q + k * k) / a0,
        ];
        k = (PI * 38.13547087602444 / fs).tan();
        q = 0.5003270373238773;
        a0 = 1.0 + k / q + k * k;
        let rlb = [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0];
        Self {
            canales,
            sub_bloque: (hz / 10).max(1),
            pre,
            rlb,
            memoria: vec![[0.0; 4]; canales],
            suma: 0.0,
            cuenta: 0,
            sub_bloques: Vec::new(),
            pico: 0.0,
        }
    }

    /// Muestras intercaladas en coma flotante (−1 a 1), en orden y sin saltos.
    pub fn anadir(&mut self, muestras: &[f32]) {
        if self.canales == 2 {
            self.tramas::<2>(muestras)
        } else {
            self.tramas::<0>(muestras)
        }
    }

    /// `N`: canales sabidos al compilar (0 = los que diga el medidor); con 2 sale bastante más rápido.
    fn tramas<const N: usize>(&mut self, muestras: &[f32]) {
        let canales = if N > 0 { N } else { self.canales };
        let (p, r) = (self.pre, self.rlb);
        for trama in muestras.chunks_exact(canales) {
            for (ch, (m, z)) in trama.iter().zip(self.memoria.iter_mut()).enumerate() {
                let ax = m.abs();
                if ax > self.pico {
                    self.pico = ax;
                }
                let x = *m as f64;
                let y = p[0] * x + z[0];
                z[0] = p[1] * x - p[3] * y + z[1];
                z[1] = p[2] * x - p[4] * y;
                let w = y + z[2];
                z[2] = -2.0 * y - r[0] * w + z[3];
                z[3] = y - r[1] * w;
                if canales != 6 {
                    self.suma += w * w;
                } else if ch != 3 {
                    self.suma += if ch > 3 { 1.41 * w * w } else { w * w };
                }
            }
            self.cuenta += 1;
            if self.cuenta == self.sub_bloque {
                self.sub_bloques.push(self.suma / self.sub_bloque as f64);
                self.suma = 0.0;
                self.cuenta = 0;
            }
        }
        // silencio: los números desnormalizados son lentísimos
        for v in self.memoria.iter_mut().flatten() {
            if v.abs() < 1e-30 {
                *v = 0.0;
            }
        }
    }

    pub fn pico(&self) -> f64 {
        self.pico as f64
    }

    pub fn segundos(&self) -> f64 {
        self.sub_bloques.len() as f64 / 10.0
    }

    /// Sonoridad integrada en LUFS (None si no hay bastante audio o es silencio).
    pub fn integrada(&self) -> Option<f64> {
        let lufs = |energia: f64| -0.691 + 10.0 * energia.log10();
        let bloques = || self.sub_bloques.windows(4).map(|b| (b[3] + b[2] + b[1] + b[0]) / 4.0).filter(|&e| e > 0.0 && lufs(e) > -70.0);
        let media = |it: &mut dyn Iterator<Item = f64>| {
            let (suma, n) = it.fold((0.0, 0u32), |(s, n), e| (s + e, n + 1));
            (n > 0).then(|| suma / n as f64)
        };
        let relativa = lufs(media(&mut bloques())?) - 10.0;
        media(&mut bloques().filter(|&e| lufs(e) > relativa)).map(lufs)
    }
}

/// Lo medido de una canción entera.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Medida {
    pub lufs: f64,
    pub pico: f64,
    pub segundos: f64,
}

const REFERENCIA: f64 = -18.0;

/// Las etiquetas ReplayGain de una canción (dB respecto a −18 LUFS y picos lineales).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Etiquetas {
    pub pista: Option<f64>,
    pub pico_pista: Option<f64>,
    pub album: Option<f64>,
    pub pico_album: Option<f64>,
}

/// Sonoridad conjunta de un álbum (media de energía por duración), si están medidas todas sus canciones.
pub fn de_album(medidas: impl IntoIterator<Item = Option<Medida>>) -> Option<Medida> {
    let (mut energia, mut segundos, mut pico) = (0.0, 0.0, 0.0f64);
    for m in medidas {
        let m = m?;
        energia += 10f64.powf(m.lufs / 10.0) * m.segundos;
        segundos += m.segundos;
        pico = pico.max(m.pico);
    }
    (segundos > 0.0).then(|| Medida { lufs: 10.0 * (energia / segundos).log10(), pico, segundos })
}

/// Cuánto subir o bajar una canción para que todas suenen igual (−18 LUFS). Primero sus etiquetas; si no tiene, lo medido.
/// Nunca sube tanto que el pico pase de 0 dB.
///
/// `por_album`: las canciones de un disco conservan sus diferencias. `album`: la medida conjunta ([`de_album`]); solo se
/// pide si hace falta.
pub fn normalizar(e: &Etiquetas, medida: Option<Medida>, por_album: bool, album: impl FnOnce() -> Option<Medida>) -> f64 {
    let (ganancia, pico) = if let (true, Some(g)) = (por_album, e.album) {
        (g, e.pico_album.or(e.pico_pista))
    } else if let (false, Some(g)) = (por_album, e.pista) {
        (g, e.pico_pista)
    } else if let Some(m) = medida {
        let m = if por_album { album().unwrap_or(m) } else { m };
        (REFERENCIA - m.lufs, Some(m.pico))
    } else if let Some(g) = e.pista {
        (g, e.pico_pista)
    } else {
        return 0.0;
    };
    // que el pico no pase de 0 dB (un poco por debajo): ni saturar ni que actúe el limitador
    let g = match pico {
        Some(p) if p > 0.0 => ganancia.min(-20.0 * p.log10() - 0.3),
        _ => ganancia,
    };
    g.clamp(-24.0, 18.0)
}

/// Los valores ReplayGain «en bruto», de las etiquetas o, si no, de lo medido: los que se mandan al móvil para que
/// normalice él.
pub fn en_bruto(e: &Etiquetas, medida: Option<Medida>, album: Option<Medida>) -> Etiquetas {
    let mut r = *e;
    if let (None, Some(m)) = (r.pista, medida) {
        (r.pista, r.pico_pista) = (Some(REFERENCIA - m.lufs), Some(m.pico));
    }
    if let (None, Some(a)) = (r.album, album) {
        (r.album, r.pico_album) = (Some(REFERENCIA - a.lufs), Some(a.pico));
    }
    r
}

struct Ficha {
    bytes: i64,
    ticks: i64,
    medida: Medida,
    /// Lo que traiga de más el archivo (de otra versión), para no perderlo al guardar.
    otros: Option<Box<Map<String, Value>>>,
}

/// `loudness.json`: lo medido de cada archivo, para no volver a medirlo. Mismo formato que la versión en C#.
pub struct Almacen {
    archivo: PathBuf,
    mapa: MapaRutas<Ficha>,
    sucio: bool,
}

fn redondear(v: f64, decimales: i32) -> f64 {
    let k = 10f64.powi(decimales);
    (v * k).round_ties_even() / k
}

impl Almacen {
    pub fn abrir(carpeta: &Path) -> Self {
        let archivo = carpeta.join("loudness.json");
        let mut mapa = MapaRutas::default();
        let leido = std::fs::read(&archivo).ok().and_then(|b| serde_json::from_slice::<Map<String, Value>>(&b).ok());
        for (ruta, v) in leido.unwrap_or_default() {
            let Value::Object(mut o) = v else { continue };
            let mut num = |k: &str| o.remove(k);
            let (bytes, ticks) = (num("Len"), num("Ticks"));
            let (lufs, pico, segundos) = (num("Lufs"), num("Peak"), num("Seconds"));
            let real = |v: Option<Value>| v.and_then(|v| v.as_f64()).unwrap_or(0.0);
            let entero = |v: Option<Value>| v.and_then(|v| v.as_i64()).unwrap_or(0);
            let medida = Medida { lufs: real(lufs), pico: real(pico), segundos: real(segundos) };
            let otros = (!o.is_empty()).then(|| Box::new(o));
            mapa.poner(&ruta, Ficha { bytes: entero(bytes), ticks: entero(ticks), medida, otros });
        }
        Self { archivo, mapa, sucio: false }
    }

    /// Lo medido, si es de este mismo archivo (tamaño y fecha de modificación en ticks de .NET).
    pub fn medida(&self, ruta: &str, bytes: i64, ticks: i64) -> Option<Medida> {
        self.mapa.buscar(ruta).filter(|f| f.bytes == bytes && f.ticks == ticks).map(|f| f.medida)
    }

    pub fn poner(&mut self, ruta: &str, bytes: i64, ticks: i64, m: Medida) {
        let medida = Medida { lufs: redondear(m.lufs, 2), pico: redondear(m.pico, 4), segundos: redondear(m.segundos, 1) };
        let otros = self.mapa.quitar(ruta).and_then(|f| f.otros);
        self.mapa.poner(ruta, Ficha { bytes, ticks, medida, otros });
        self.sucio = true;
    }

    /// Lo guarda si ha cambiado. Escribe a un temporal y le cambia el nombre. Desde un hilo de fondo.
    pub fn guardar(&mut self) -> std::io::Result<()> {
        if !self.sucio {
            return Ok(());
        }
        let mut todo = Map::new();
        for (ruta, f) in self.mapa.todas() {
            let mut o = Map::new();
            o.insert("Len".into(), f.bytes.into());
            o.insert("Ticks".into(), f.ticks.into());
            o.insert("Lufs".into(), f.medida.lufs.into());
            o.insert("Peak".into(), f.medida.pico.into());
            o.insert("Seconds".into(), f.medida.segundos.into());
            o.extend(f.otros.iter().flat_map(|m| m.iter()).map(|(k, v)| (k.clone(), v.clone())));
            todo.insert(ruta.into(), o.into());
        }
        crate::rutas::escribir(&self.archivo, &serde_json::to_vec(&todo)?)?;
        self.sucio = false;
        Ok(())
    }
}
