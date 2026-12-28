//! Ecualizador gráfico de 15 bandas (25 Hz a 16 kHz) con preamplificador, normalización de volumen y limitador de seguridad.
//! Solo actúa en la salida normal; en bit a bit no se toca la señal.
//!
//! Las cuentas son las mismas de la versión en C#, en el mismo orden: el resultado es idéntico muestra a muestra.

use std::f64::consts::PI;

pub const BANDAS: usize = 15;
pub const FRECUENCIAS: [f64; BANDAS] =
    [25.0, 40.0, 63.0, 100.0, 160.0, 250.0, 400.0, 630.0, 1000.0, 1600.0, 2500.0, 4000.0, 6300.0, 10000.0, 16000.0];
pub const GANANCIA_MAX: f64 = 12.0;

/// Lo que marcan los deslizadores.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Ajustes {
    pub encendido: bool,
    pub ganancias: [f64; BANDAS],
    pub preamp: f64,
    /// Bajar el volumen lo justo para que la curva nunca pase de 0 dB.
    pub margen_automatico: bool,
}

impl Ajustes {
    pub fn nuevos(encendido: bool, ganancias: &[f64], preamp: f64, margen_automatico: bool) -> Self {
        let mut g = [0.0; BANDAS];
        for (d, s) in g.iter_mut().zip(ganancias) {
            *d = s.clamp(-GANANCIA_MAX, GANANCIA_MAX);
        }
        Self { encendido, ganancias: g, preamp: preamp.clamp(-GANANCIA_MAX, GANANCIA_MAX), margen_automatico }
    }

    /// Encendido y con algo que hacer (todo a 0 dB no toca ni una muestra).
    pub fn activo(&self) -> bool {
        self.encendido && (self.preamp.abs() > 0.001 || self.ganancias.iter().any(|g| g.abs() > 0.001))
    }
}

/// Coeficientes de un filtro: b0, b1, b2, a1, a2 (a0 = 1).
type Seccion = [f64; 5];

/// Los filtros que hacen sonar lo que marcan los deslizadores.
///
/// Cada banda empuja un poco a sus vecinas: con las ganancias tal cual la suma se pasa (todo a +6 sonaba a +9). Se mide cuánto
/// se pisan y se resuelve por mínimos cuadrados, dos veces (método de Liski y Välimäki, Universidad Aalto). El ancho de cada
/// banda va corregido para que no se estreche cerca del límite agudo del archivo. Se calcula al cambiar un ajuste, nunca por
/// muestra ni en el hilo de audio.
pub struct Diseno {
    pub hz: f64,
    secciones: Vec<Seccion>,
    /// Lo que baja el margen automático (0 o negativo).
    pub margen_db: f64,
    ganancia: f64,
}

const OCTAVAS: f64 = 1.0;
const GANANCIA_PRUEBA: f64 = 12.0;
const GANANCIA_FILTRO_MAX: f64 = 24.0;
const MARGEN_EXTRA: f64 = 0.3;

impl Diseno {
    pub fn nuevo(eq: &Ajustes, hz: f64) -> Self {
        // solo las bandas que caben en la frecuencia del archivo
        let bandas: Vec<usize> = (0..BANDAS).filter(|&i| FRECUENCIAS[i] < hz * 0.45).collect();
        let ganancias: Vec<f64> = bandas.iter().map(|&i| eq.ganancias[i]).collect();
        let filtros =
            if ganancias.iter().any(|g| g.abs() > 0.001) { resolver(&bandas, &ganancias, hz) } else { vec![0.0; bandas.len()] };
        let secciones: Vec<Seccion> = bandas.iter().zip(&filtros).map(|(&b, &g)| pico(FRECUENCIAS[b], g, hz)).collect();
        let mut margen_db = 0.0;
        if eq.margen_automatico {
            // el pico queda 0,3 dB por debajo del techo del limitador, que así no llega a actuar
            let maximo = curva(&secciones, hz, &frecuencias_curva(hz, 256)).into_iter().fold(f64::NEG_INFINITY, f64::max);
            let maximo = maximo + eq.preamp + MARGEN_EXTRA;
            if maximo > 0.0 {
                margen_db = -maximo;
            }
        }
        Self { hz, secciones, margen_db, ganancia: 10f64.powf((eq.preamp + margen_db) / 20.0) }
    }

    /// Respuesta de los filtros (sin preamplificador ni margen), en dB, en cada frecuencia.
    pub fn respuesta(&self, frecuencias: &[f64]) -> Vec<f64> {
        curva(&self.secciones, self.hz, frecuencias)
    }
}

/// Frecuencias repartidas en escala logarítmica de 20 Hz a 20 kHz (o lo que quepa en el archivo).
pub fn frecuencias_curva(hz: f64, n: usize) -> Vec<f64> {
    let (abajo, arriba) = (20.0f64, 20000f64.min(hz * 0.49));
    (0..n).map(|i| abajo * (arriba / abajo).powf(i as f64 / (n as f64 - 1.0))).collect()
}

fn curva(secciones: &[Seccion], hz: f64, frecuencias: &[f64]) -> Vec<f64> {
    frecuencias.iter().map(|&f| secciones.iter().fold(0.0, |db, s| db + seccion_db(s, f, hz))).collect()
}

/// Ganancia de cada filtro para que la cascada dé la curva pedida en los centros de las bandas y a medio camino entre ellas.
fn resolver(bandas: &[usize], ganancias: &[f64], hz: f64) -> Vec<f64> {
    let n = bandas.len();
    let freqs: Vec<f64> = bandas.iter().map(|&b| FRECUENCIAS[b]).collect();
    let (mut puntos, mut meta) = (Vec::new(), Vec::new());
    for k in 0..n {
        puntos.push(freqs[k]);
        meta.push(ganancias[k]);
        if k + 1 < n {
            puntos.push((freqs[k] * freqs[k + 1]).sqrt());
            meta.push((ganancias[k] + ganancias[k + 1]) / 2.0);
        }
    }
    let mut prueba = vec![GANANCIA_PRUEBA; n];
    for _ in 0..2 {
        // matriz de interacción: cuántos dB pone cada filtro en cada punto, por cada dB de su ganancia
        let mut a = vec![0.0; puntos.len() * n];
        for k in 0..n {
            let p = if prueba[k].abs() < 0.1 { GANANCIA_PRUEBA } else { prueba[k] };
            let s = pico(freqs[k], p, hz);
            for (r, &punto) in puntos.iter().enumerate() {
                a[r * n + k] = seccion_db(&s, punto, hz) / p;
            }
        }
        // segunda pasada: con la forma que tendrá cada filtro de verdad
        prueba = minimos_cuadrados(&a, n, &meta);
    }
    prueba.into_iter().map(|x| x.clamp(-GANANCIA_FILTRO_MAX, GANANCIA_FILTRO_MAX)).collect()
}

/// Mínimos cuadrados por las ecuaciones normales (AᵀA·x = Aᵀb), con un pelín de regularización.
fn minimos_cuadrados(a: &[f64], n: usize, y: &[f64]) -> Vec<f64> {
    let filas = y.len();
    let w = n + 1;
    let mut m = vec![0.0; n * w];
    for i in 0..n {
        for j in 0..n {
            let mut s = 0.0;
            for r in 0..filas {
                s += a[r * n + i] * a[r * n + j];
            }
            m[i * w + j] = s + if i == j { 1e-9 } else { 0.0 };
        }
        let mut t = 0.0;
        for r in 0..filas {
            t += a[r * n + i] * y[r];
        }
        m[i * w + n] = t;
    }
    // Gauss con pivote parcial
    for c in 0..n {
        let mut piv = c;
        for r in c + 1..n {
            if m[r * w + c].abs() > m[piv * w + c].abs() {
                piv = r;
            }
        }
        if piv != c {
            for j in 0..w {
                m.swap(c * w + j, piv * w + j);
            }
        }
        for r in c + 1..n {
            let f = m[r * w + c] / m[c * w + c];
            for j in c..w {
                m[r * w + j] -= f * m[c * w + j];
            }
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let mut s = m[r * w + n];
        for j in r + 1..n {
            s -= m[r * w + j] * x[j];
        }
        x[r] = s / m[r * w + r];
    }
    x
}

/// Filtro de pico (recetario de RBJ) con el ancho en octavas corregido para la transformación bilineal.
fn pico(f0: f64, db: f64, hz: f64) -> Seccion {
    let a = 10f64.powf(db / 40.0);
    let w0 = 2.0 * PI * f0 / hz;
    let (sin, cos) = (w0.sin(), w0.cos());
    let alfa = sin * (2f64.ln() / 2.0 * OCTAVAS * w0 / sin).sinh();
    let a0 = 1.0 + alfa / a;
    [(1.0 + alfa * a) / a0, -2.0 * cos / a0, (1.0 - alfa * a) / a0, -2.0 * cos / a0, (1.0 - alfa / a) / a0]
}

fn seccion_db(s: &Seccion, f: f64, hz: f64) -> f64 {
    let w = 2.0 * PI * f / hz;
    let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
    let (nr, ni) = (s[0] + s[1] * c1 + s[2] * c2, -(s[1] * s1 + s[2] * s2));
    let (dr, di) = (1.0 + s[3] * c1 + s[4] * c2, -(s[3] * s1 + s[4] * s2));
    10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).log10()
}

/// Los filtros de un diseño con su memoria, listos para usarse. Se prepara fuera del hilo de audio (reserva memoria) y se le
/// entrega hecho.
pub struct Cadena {
    secciones: Vec<Seccion>,
    ganancia: f64,
    /// Dos números por filtro y canal, canal a canal.
    memoria: Vec<f64>,
}

impl Cadena {
    pub fn nueva(eq: &Ajustes, hz: u32, canales: u16) -> Box<Self> {
        if !eq.activo() {
            return Box::new(Self { secciones: Vec::new(), ganancia: 1.0, memoria: Vec::new() });
        }
        let d = Diseno::nuevo(eq, hz as f64);
        let memoria = vec![0.0; d.secciones.len() * canales.max(1) as usize * 2];
        Box::new(Self { secciones: d.secciones, ganancia: d.ganancia, memoria })
    }

    fn neutra(&self) -> bool {
        self.secciones.is_empty() && (self.ganancia - 1.0).abs() < 1e-9
    }

    #[inline(always)]
    fn pasar(&mut self, x: f64, canal: usize) -> f64 {
        let mut x = x * self.ganancia;
        let n = self.secciones.len() * 2;
        let mem = &mut self.memoria[canal * n..(canal + 1) * n];
        for (s, z) in self.secciones.iter().zip(mem.chunks_exact_mut(2)) {
            let y = s[0] * x + z[0];
            z[0] = s[1] * x - s[3] * y + z[1];
            z[1] = s[2] * x - s[4] * y;
            x = y;
        }
        x
    }

    /// Los dos canales a la vez con SSE2 (lo tiene todo procesador de 64 bits): las mismas cuentas, a mitad de coste.
    #[cfg(target_arch = "x86_64")]
    #[inline(always)]
    fn pasar_dos(&mut self, x: std::arch::x86_64::__m128d) -> std::arch::x86_64::__m128d {
        use std::arch::x86_64::*;
        let n = self.secciones.len() * 2;
        let (izq, der) = self.memoria.split_at_mut(n);
        // SAFETY: SSE2 viene con x86-64; las lecturas y escrituras son de los trozos de 2 números que dan los iteradores
        unsafe {
            let mut x = _mm_mul_pd(x, _mm_set1_pd(self.ganancia));
            for ((s, zi), zd) in self.secciones.iter().zip(izq.chunks_exact_mut(2)).zip(der.chunks_exact_mut(2)) {
                let (a, b) = (_mm_loadu_pd(zi.as_ptr()), _mm_loadu_pd(zd.as_ptr()));
                let (z0, z1) = (_mm_unpacklo_pd(a, b), _mm_unpackhi_pd(a, b));
                let y = _mm_add_pd(_mm_mul_pd(_mm_set1_pd(s[0]), x), z0);
                let n0 = _mm_add_pd(_mm_sub_pd(_mm_mul_pd(_mm_set1_pd(s[1]), x), _mm_mul_pd(_mm_set1_pd(s[3]), y)), z1);
                let n1 = _mm_sub_pd(_mm_mul_pd(_mm_set1_pd(s[2]), x), _mm_mul_pd(_mm_set1_pd(s[4]), y));
                _mm_storeu_pd(zi.as_mut_ptr(), _mm_unpacklo_pd(n0, n1));
                _mm_storeu_pd(zd.as_mut_ptr(), _mm_unpackhi_pd(n0, n1));
                x = y;
            }
            x
        }
    }

    /// Memorias diminutas (silencio): a cero, que los números desnormalizados son lentísimos.
    fn limpiar(&mut self) {
        for v in &mut self.memoria {
            if v.abs() < 1e-25 {
                *v = 0.0;
            }
        }
    }
}

const TECHO: f64 = 0.989; // −0,1 dBFS

/// Aplica el ecualizador, la normalización y el limitador a audio en coma flotante de 32 bits, en el sitio. Al cambiar un
/// ajuste pasa del diseño anterior al nuevo en 10 ms, sin chasquido. No reserva ni suelta memoria: las cadenas que ya no hacen
/// falta las devuelve [`Procesador::sobrante`].
pub struct Procesador {
    canales: usize,
    tramas_cambio: u32,
    vuelta: f64,
    paso_ganancia: f64,
    actual: Option<Box<Cadena>>,
    anterior: Option<Box<Cadena>>,
    sobrante: Option<Box<Cadena>>,
    cambio: u32,
    limite: f64,
    ganancia: f64,
    ganancia_meta: f64,
}

impl Procesador {
    pub fn nuevo(hz: u32, canales: u16) -> Self {
        let fs = hz as f64;
        Self {
            canales: canales.max(1) as usize,
            tramas_cambio: ((fs * 0.010) as u32).max(1),
            vuelta: 1.0 - (-1.0 / (fs * 0.150)).exp(),
            paso_ganancia: 1.0 - (-1.0 / (fs * 0.005)).exp(),
            actual: None,
            anterior: None,
            sobrante: None,
            cambio: 0,
            limite: 1.0,
            ganancia: 1.0,
            ganancia_meta: 1.0,
        }
    }

    /// Normalización de la canción (lineal). De golpe al cargarla; si no, en unos milisegundos.
    pub fn poner_ganancia(&mut self, lineal: f64, de_golpe: bool) {
        self.ganancia_meta = lineal;
        if de_golpe {
            self.ganancia = lineal;
        }
    }

    /// Tras un salto: los filtros empiezan de cero.
    pub fn reiniciar(&mut self) {
        if let Some(c) = &mut self.actual {
            c.memoria.fill(0.0);
        }
        self.retirar_anterior();
        self.cambio = 0;
        self.limite = 1.0;
    }

    fn retirar_anterior(&mut self) {
        if let Some(c) = self.anterior.take() {
            self.sobrante = Some(c);
        }
    }

    /// ¿Se le puede dar ya otra cadena? No mientras dura un cambio (10 ms: así nunca se corta a medias) ni sin haber recogido
    /// la sobrante.
    pub fn admite_cadena(&self) -> bool {
        self.cambio == 0 && self.sobrante.is_none()
    }

    /// Diseño nuevo (solo si [`Procesador::admite_cadena`]).
    pub fn poner_cadena(&mut self, mut nueva: Box<Cadena>) {
        if let Some(a) = &self.actual {
            // la memoria de los filtros pasa al diseño nuevo (mismas bandas): arranca casi donde iba el anterior
            if a.memoria.len() == nueva.memoria.len() {
                nueva.memoria.copy_from_slice(&a.memoria);
            }
        }
        let era_neutra = self.actual.as_ref().is_none_or(|c| c.neutra());
        if era_neutra && nueva.neutra() {
            self.sobrante = self.actual.replace(nueva);
            return;
        }
        self.anterior = self.actual.replace(nueva);
        self.cambio = self.tramas_cambio;
    }

    /// La cadena que ya no se usa, para soltarla en otro hilo.
    pub fn sobrante(&mut self) -> Option<Box<Cadena>> {
        self.sobrante.take()
    }

    pub fn procesar(&mut self, muestras: &mut [f32]) {
        let neutra = self.actual.as_ref().is_none_or(|c| c.neutra());
        // apagado y sin normalización: la señal pasa intacta
        if self.cambio == 0 && neutra && self.limite >= 1.0 && self.ganancia == 1.0 && self.ganancia_meta == 1.0 {
            return;
        }
        #[cfg(target_arch = "x86_64")]
        if self.canales == 2 && self.cambio == 0 {
            self.estereo(muestras);
            self.limpiar();
            return;
        }
        self.general(muestras);
        self.limpiar();
    }

    fn limpiar(&mut self) {
        for c in [&mut self.actual, &mut self.anterior].into_iter().flatten() {
            c.limpiar();
        }
    }

    #[inline(always)]
    fn mover_ganancia(&mut self) {
        if self.ganancia != self.ganancia_meta {
            self.ganancia += (self.ganancia_meta - self.ganancia) * self.paso_ganancia;
            if (self.ganancia - self.ganancia_meta).abs() < 1e-5 {
                self.ganancia = self.ganancia_meta;
            }
        }
    }

    /// Baja al momento lo que haga falta para no pasar del techo y vuelve despacio. Devuelve por cuánto multiplicar.
    #[inline(always)]
    fn limitar(&mut self, pico: f64) -> Option<f64> {
        let hace_falta = if pico * self.limite > TECHO { TECHO / pico } else { 1.0 };
        self.limite = if hace_falta < self.limite { hace_falta } else { self.limite + (1.0 - self.limite) * self.vuelta };
        if self.limite < 0.99999 {
            return Some(self.limite);
        }
        self.limite = 1.0;
        None
    }

    #[cfg(target_arch = "x86_64")]
    fn estereo(&mut self, muestras: &mut [f32]) {
        use std::arch::x86_64::*;
        let mut actual = self.actual.take();
        for t in muestras.chunks_exact_mut(2) {
            self.mover_ganancia();
            // SAFETY: SSE2 viene con x86-64; no se toca más memoria que variables locales
            let (a, b) = unsafe {
                let x = _mm_mul_pd(_mm_set_pd(t[1] as f64, t[0] as f64), _mm_set1_pd(self.ganancia));
                let y = match &mut actual {
                    Some(c) if !c.secciones.is_empty() => c.pasar_dos(x),
                    Some(c) => _mm_mul_pd(x, _mm_set1_pd(c.ganancia)),
                    None => x,
                };
                (_mm_cvtsd_f64(y), _mm_cvtsd_f64(_mm_unpackhi_pd(y, y)))
            };
            (t[0], t[1]) = (a as f32, b as f32);
            if let Some(l) = self.limitar(a.abs().max(b.abs())) {
                t[0] = (t[0] as f64 * l) as f32;
                t[1] = (t[1] as f64 * l) as f32;
            }
        }
        self.actual = actual;
    }

    fn general(&mut self, muestras: &mut [f32]) {
        let mut actual = self.actual.take();
        for trama in muestras.chunks_exact_mut(self.canales) {
            let mezcla = self.cambio as f64 / self.tramas_cambio as f64; // peso de la cadena anterior, de 1 a 0
            self.mover_ganancia();
            let mut pico = 0.0f64;
            for (ch, m) in trama.iter_mut().enumerate() {
                let x = *m as f64 * self.ganancia;
                let mut y = actual.as_mut().map_or(x, |c| c.pasar(x, ch));
                if self.cambio > 0 {
                    // sin anterior (primera cadena de la canción) se viene de la señal intacta
                    let antes = self.anterior.as_mut().map_or(x, |c| c.pasar(x, ch));
                    y += (antes - y) * mezcla;
                }
                *m = y as f32;
                pico = pico.max(y.abs());
            }
            if self.cambio > 0 {
                self.cambio -= 1;
                if self.cambio == 0 {
                    self.retirar_anterior();
                }
            }
            if let Some(l) = self.limitar(pico) {
                for m in trama {
                    *m = (*m as f64 * l) as f32;
                }
            }
        }
        self.actual = actual;
    }
}
