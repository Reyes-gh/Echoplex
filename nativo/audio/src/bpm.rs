//! El tempo de una canción escuchando su audio, sin internet: autocorrelación de la envolvente de golpes.
//!
//! 1. mono y a ~11 kHz (con filtro antes de reducir);
//! 2. espectro cada 23 ms (1024 muestras) en 40 bandas mel de 30 a 5000 Hz, en escala logarítmica;
//! 3. envolvente de golpes: lo que sube cada banda de una trama a la siguiente, de media;
//! 4. autocorrelación entre 40 y 300 BPM, con preferencia por los tempos cercanos a 120; el pico, afinado con una parábola.
//!
//! La seguridad es cuánto gana ese pico al mejor rival que no sea el mismo pulso al doble, a la mitad…

use std::f64::consts::PI;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tempo {
    pub bpm: f64,
    /// De 0 a 1.
    pub seguridad: f64,
}

/// Seguridad mínima para darlo por bueno (medido en su día con 261 canciones de BPM conocido: acierta el 91-94 %).
pub const SEGURIDAD_MIN: f64 = 0.2;

impl Tempo {
    pub fn seguro(&self) -> bool {
        self.seguridad >= SEGURIDAD_MIN
    }
}

const N: usize = 1024;
const SALTO: u64 = 256;
const MELS: usize = 40;
const MISMO_PULSO: [f64; 5] = [1.0, 2.0, 0.5, 4.0, 0.25];

pub struct Estimador {
    canales: usize,
    reduccion: usize,
    /// Frecuencia tras reducir.
    hz: f64,
    fir: Vec<f32>,
    /// Últimas muestras mono (circular, por duplicado para leerlas seguidas).
    historia: Vec<f32>,
    en: usize,
    fase: usize,
    muestras: Box<[f32; N]>,
    reducidas: u64,
    ventana: Box<[f32; N]>,
    bandas: Vec<(usize, Vec<f32>)>,
    re: Box<[f32; N]>,
    im: Box<[f32; N]>,
    cos: Box<[f32; N / 2]>,
    sin: Box<[f32; N / 2]>,
    mel: [f64; MELS],
    anterior: Option<[f64; MELS]>,
    golpes: Vec<f32>,
}

impl Estimador {
    pub fn nuevo(hz: u32, canales: u16) -> Self {
        let reduccion = ((hz as f64 / 11025.0).round_ties_even() as usize).max(1);
        let rate = hz as f64 / reduccion as f64;

        // paso bajo (seno cardinal con ventana de Blackman) por debajo de la mitad de la frecuencia reducida
        let taps = if reduccion == 1 { 1 } else { 16 * reduccion + 1 };
        let corte = 0.45 / reduccion as f64;
        let mut fir = vec![0f32; taps];
        let mut suma = 0.0f64;
        for (i, f) in fir.iter_mut().enumerate() {
            let x = i as f64 - (taps - 1) as f64 / 2.0;
            let sinc = if x == 0.0 { 2.0 * corte } else { (2.0 * PI * corte * x).sin() / (PI * x) };
            let w = if taps == 1 {
                1.0
            } else {
                let a = i as f64 / (taps - 1) as f64;
                0.42 - 0.5 * (2.0 * PI * a).cos() + 0.08 * (4.0 * PI * a).cos()
            };
            *f = (sinc * w) as f32;
            suma += *f as f64;
        }
        fir.iter_mut().for_each(|f| *f = (*f as f64 / suma) as f32);

        // bandas mel triangulares sobre las frecuencias del espectro
        let a_mel = |hz: f64| 2595.0 * (1.0 + hz / 700.0).log10();
        let a_hz = |mel: f64| 700.0 * (10f64.powf(mel / 2595.0) - 1.0);
        let punto = |i: usize| a_hz(a_mel(30.0) + (a_mel(5000.0) - a_mel(30.0)) * i as f64 / (MELS + 1) as f64);
        let bandas = (0..MELS)
            .map(|m| {
                let (lo, centro, hi) = (punto(m), punto(m + 1), punto(m + 2));
                let mut desde = None;
                let mut pesos: Vec<f32> = Vec::new();
                for k in 0..=N / 2 {
                    let f = k as f64 * rate / N as f64;
                    let w = ((f - lo) / (centro - lo)).min((hi - f) / (hi - centro));
                    if w > 0.0 {
                        let d = *desde.get_or_insert(k);
                        pesos.resize(k - d, 0.0);
                        pesos.push(w as f32);
                    }
                }
                (desde.unwrap_or(0), pesos)
            })
            .collect();

        Self {
            canales: canales.max(1) as usize,
            reduccion,
            hz: rate,
            historia: vec![0.0; 2 * taps],
            fir,
            en: 0,
            fase: 0,
            muestras: Box::new([0.0; N]),
            reducidas: 0,
            ventana: Box::new(std::array::from_fn(|i| (0.5 - 0.5 * (2.0 * PI * i as f64 / (N - 1) as f64).cos()) as f32)),
            bandas,
            re: Box::new([0.0; N]),
            im: Box::new([0.0; N]),
            cos: Box::new(std::array::from_fn(|i| (-2.0 * PI * i as f64 / N as f64).cos() as f32)),
            sin: Box::new(std::array::from_fn(|i| (-2.0 * PI * i as f64 / N as f64).sin() as f32)),
            mel: [0.0; MELS],
            anterior: None,
            golpes: Vec::new(),
        }
    }

    /// Segundos de audio recibidos.
    pub fn segundos(&self) -> f64 {
        self.reducidas as f64 / self.hz
    }

    /// Muestras intercaladas en coma flotante, en orden y sin saltos.
    pub fn anadir(&mut self, intercaladas: &[f32]) {
        let taps = self.fir.len();
        for trama in intercaladas.chunks_exact(self.canales) {
            let mono = trama.iter().fold(0f32, |a, m| a + m) / self.canales as f32;
            self.historia[self.en] = mono;
            self.historia[self.en + taps] = mono;
            self.en += 1;
            if self.en == taps {
                self.en = 0;
            }
            self.fase += 1;
            if self.fase < self.reduccion {
                continue;
            }
            self.fase = 0;
            let y = self.fir.iter().zip(&self.historia[self.en..]).fold(0f32, |a, (f, h)| a + f * h);
            self.muestras[(self.reducidas % N as u64) as usize] = y;
            self.reducidas += 1;
            if self.reducidas >= N as u64 && (self.reducidas - N as u64) % SALTO == 0 {
                self.trama();
            }
        }
    }

    /// 1024 muestras reducidas: su espectro en bandas mel y lo que ha subido desde la trama anterior.
    fn trama(&mut self) {
        let inicio = (self.reducidas % N as u64) as usize;
        let (re, im) = (&mut *self.re, &mut *self.im);
        for i in 0..N {
            let j = i.reverse_bits() >> (usize::BITS - N.trailing_zeros());
            re[j] = self.muestras[(inicio + i) % N] * self.ventana[i];
        }
        im.fill(0.0);
        let mut medida = 2;
        while medida <= N {
            let (mitad, paso) = (medida / 2, N / medida);
            for (re, im) in re.chunks_exact_mut(medida).zip(im.chunks_exact_mut(medida)) {
                let ((ra, rb), (ia, ib)) = (re.split_at_mut(mitad), im.split_at_mut(mitad));
                for k in 0..mitad {
                    let (wr, wi) = (self.cos[k * paso], self.sin[k * paso]);
                    let (tr, ti) = (wr * rb[k] - wi * ib[k], wr * ib[k] + wi * rb[k]);
                    (rb[k], ib[k]) = (ra[k] - tr, ia[k] - ti);
                    ra[k] += tr;
                    ia[k] += ti;
                }
            }
            medida *= 2;
        }
        for (mel, (desde, pesos)) in self.mel.iter_mut().zip(&self.bandas) {
            let e = pesos.iter().zip(re[*desde..].iter().zip(&im[*desde..])).fold(0f64, |e, (w, (r, i))| {
                let (r, i) = (*r as f64, *i as f64);
                e + *w as f64 * (r * r + i * i).sqrt()
            });
            *mel = (1.0 + 100.0 * e).ln();
        }
        if let Some(antes) = &self.anterior {
            let sube = self.mel.iter().zip(antes).fold(0f64, |a, (m, p)| a + (m - p).max(0.0));
            self.golpes.push((sube / MELS as f64) as f32);
        }
        self.anterior = Some(self.mel);
    }

    /// El tempo de lo recibido, o None si no hay bastante (menos de 10 s) o es silencio.
    pub fn estimar(&self) -> Option<Tempo> {
        let fps = self.hz / SALTO as f64;
        let n = self.golpes.len();
        if (n as f64) < fps * 10.0 {
            return None;
        }
        let media = self.golpes.iter().fold(0f64, |a, v| a + *v as f64) / n as f64;
        let env: Vec<f64> = self.golpes.iter().map(|v| *v as f64 - media).collect();
        let (lmin, lmax) = ((fps * 60.0 / 300.0) as usize, (fps * 60.0 / 40.0) as usize + 1);
        if lmin < 2 || lmax + 1 >= n {
            return None;
        }
        let ac = |lag: usize| env.iter().zip(&env[lag..]).fold(0f64, |s, (a, b)| s + a * b) / n as f64;
        // de lmin − 1 a lmax + 1: la parábola mira a los dos vecinos
        let ac: Vec<f64> = (lmin - 1..=lmax + 1).map(ac).collect();
        let cuantos = lmax - lmin + 1;
        let bpm: Vec<f64> = (0..cuantos).map(|i| 60.0 * fps / (lmin + i) as f64).collect();
        let nota: Vec<f64> = (0..cuantos)
            .map(|i| {
                let octavas = (bpm[i] / 120.0).log2();
                ac[i + 1] * (-0.5 * octavas * octavas).exp()
            })
            .collect();
        let mejor = (0..cuantos).fold(0, |m, i| if nota[i] > nota[m] { i } else { m });
        if nota[mejor] <= 0.0 {
            return None;
        }
        let (a, b, c) = (ac[mejor], ac[mejor + 1], ac[mejor + 2]);
        let den = a - 2.0 * b + c;
        let tempo = 60.0 * fps / ((lmin + mejor) as f64 + if den != 0.0 { 0.5 * (a - c) / den } else { 0.0 });

        // el mejor pico rival que no sea el mismo pulso a otra octava
        let rival = (1..cuantos - 1)
            .filter(|&i| nota[i] > nota[i - 1] && nota[i] >= nota[i + 1])
            .filter(|&i| !MISMO_PULSO.iter().any(|k| (bpm[i] - tempo * k).abs() <= 0.06 * tempo * k))
            .fold(0f64, |r, i| r.max(nota[i]));
        Some(Tempo { bpm: tempo, seguridad: 1.0 - rival / nota[mejor] })
    }
}
