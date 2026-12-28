//! El BPM: el de Deezer (`red`) y el que se calcula aquí, de las canciones que no lo traen en sus etiquetas.

use crate::nucleo::{Nucleo, hilo, para_red, tomar};
use audio::analisis::{Que, analizar, ceder};
use audio::bpm::Tempo;
use audio::origen::{Abridor, Flujo, Freno, Origen};
use datos::cancion::{Cancion, marca};
use red::{BpmLibrary, Cancel, DownloadedStream, Song};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Ficha {
    len: i64,
    ticks: i64,
    /// 0 = no se pudo calcular.
    bpm: f64,
    conf: f64,
}

#[derive(Default)]
struct Dentro {
    /// Por la ruta en minúsculas: la ruta tal cual y lo suyo.
    fichas: HashMap<String, (String, Ficha)>,
    sin_guardar: u32,
    encendido: bool,
    /// Por cuál va el repaso de la biblioteca.
    siguiente: u32,
    en_marcha: bool,
    /// El cálculo de la que suena en línea, para pararlo.
    oyendo: Option<(Cancel, String)>,
}

/// `bpm-local.json`, y qué se está calculando.
pub(crate) struct Tempos {
    archivo: PathBuf,
    dentro: Mutex<Dentro>,
}

fn redondear(v: f64, k: f64) -> f64 {
    (v * k).round_ties_even() / k
}

impl Tempos {
    pub fn abrir(dir: &Path) -> Self {
        let archivo = dir.join("bpm-local.json");
        let leido: HashMap<String, Ficha> = std::fs::read(&archivo).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let fichas = leido.into_iter().map(|(r, f)| (r.to_lowercase(), (r, f))).collect();
        Self { archivo, dentro: Mutex::new(Dentro { fichas, ..Default::default() }) }
    }

    pub fn encendido(&self) -> bool {
        tomar(&self.dentro).encendido
    }

    /// ¿Se mide mientras suena? Las en línea no: se calculan al empezar ([`Nucleo::tempo_en_linea`]).
    pub fn quiere(&self, ruta: &str, en_linea: bool) -> bool {
        let d = tomar(&self.dentro);
        d.encendido && !en_linea && !d.fichas.contains_key(&ruta.to_lowercase())
    }

    pub fn guardar(&self) {
        let bytes = {
            let mut d = tomar(&self.dentro);
            if std::mem::take(&mut d.sin_guardar) == 0 {
                return;
            }
            let m: BTreeMap<&str, &Ficha> = d.fichas.values().map(|(r, f)| (r.as_str(), f)).collect();
            serde_json::to_vec(&m).unwrap_or_default()
        };
        let tmp = self.archivo.with_extension("json.tmp");
        if std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, &self.archivo)).is_err() {
            tomar(&self.dentro).sin_guardar += 1; // la próxima vez
        }
    }
}

impl Dentro {
    /// Lo de este mismo archivo (si cambió, se vuelve a calcular).
    fn de(&self, ruta: &str, c: &Cancion) -> Option<Ficha> {
        self.fichas.get(&ruta.to_lowercase()).map(|x| x.1).filter(|f| f.len == c.tam as i64 && f.ticks == c.modificada)
    }
}

fn poner_en(c: &mut Cancion, f: Option<Ficha>) {
    let f = f.filter(|f| f.bpm > 0.0);
    c.bpm_calculado = f.map_or(0, |f| f.bpm.round_ties_even() as u16);
    c.poner(marca::BPM_SEGURO, f.is_some_and(|f| Tempo { bpm: f.bpm, seguridad: f.conf }.seguro()));
}

impl Nucleo {
    /// Enciende o apaga el cálculo y pone a las canciones lo ya sabido.
    pub(crate) fn poner_tempos(self: &Arc<Self>, si: bool) {
        {
            let mut d = tomar(&self.tempos.dentro);
            d.encendido = si;
            d.siguiente = 0;
            if si && d.fichas.is_empty() {
                // nada que poner: no se recorre la biblioteca
            } else {
                self.cambiar_biblioteca(|b| {
                    for i in 0..b.len() as u32 {
                        let c = *b.cancion(i);
                        let f = if si { d.de(&b.ruta(i), &c) } else { None };
                        if f.is_some() || c.bpm_calculado != 0 {
                            poner_en(&mut b.canciones[i as usize], f);
                        }
                    }
                });
            }
        }
        if si {
            self.calcular_tempos();
            let ruta = tomar(&self.oyendo).ruta.clone();
            self.tempo_en_linea(&ruta);
        } else {
            self.dejar_tempo_en_linea();
        }
    }

    /// Repasa las del PC sin BPM, en un hilo de prioridad mínima que se va al acabar.
    pub(crate) fn calcular_tempos(self: &Arc<Self>) {
        {
            let mut d = tomar(&self.tempos.dentro);
            d.siguiente = 0;
            if !d.encendido || std::mem::replace(&mut d.en_marcha, true) {
                return;
            }
        }
        let n = self.clone();
        hilo("calcular BPM", move || {
            while let Some((ruta, camino)) = n.siguiente_tempo() {
                let que = Que { tempo: true, ..Default::default() };
                let r = analizar(&Origen::archivo(&camino), que, &Freno::default(), || {
                    ceder(n.en_fondo.load(SeqCst));
                    !n.cerrado.load(SeqCst) && n.tempos.encendido()
                });
                if n.cerrado.load(SeqCst) || !n.tempos.encendido() {
                    continue;
                }
                match r.ok().and_then(|a| a.tempo) {
                    Some(t) => n.tempo_medido(&ruta, t),
                    // ilegible o muy corta: se apunta sin BPM para no volver a intentarlo, salvo que ya no esté
                    None if camino.exists() => n.tempo_medido(&ruta, Tempo { bpm: 0.0, seguridad: 0.0 }),
                    None => {}
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        });
    }

    fn siguiente_tempo(self: &Arc<Self>) -> Option<(String, PathBuf)> {
        let b = self.biblioteca();
        let mut d = tomar(&self.tempos.dentro);
        while d.encendido && !self.cerrado.load(SeqCst) && (d.siguiente as usize) < b.len() {
            let i = d.siguiente;
            d.siguiente += 1;
            let c = b.cancion(i);
            if c.es(marca::LEIDA) && c.bpm_etiqueta == 0 && !c.es(marca::EN_LINEA) && !c.es(marca::NUBE) {
                let ruta = b.ruta(i);
                if d.de(&ruta, c).is_none() {
                    return Some((ruta, b.camino(i)));
                }
            }
        }
        d.en_marcha = false;
        None
    }

    /// Lo calculado de una. Las que traen BPM en sus etiquetas, no.
    pub(crate) fn tempo_medido(self: &Arc<Self>, ruta: &str, t: Tempo) {
        let b = self.biblioteca();
        let Some(c) = b.buscar(ruta).map(|i| *b.cancion(i)) else { return };
        drop(b);
        let f = Ficha { len: c.tam as i64, ticks: c.modificada, bpm: redondear(t.bpm, 100.0), conf: redondear(t.seguridad, 1000.0) };
        {
            let mut d = tomar(&self.tempos.dentro);
            if c.bpm_etiqueta > 0 || d.de(ruta, &c).is_some() {
                return;
            }
            d.fichas.insert(ruta.to_lowercase(), (ruta.into(), f));
            d.sin_guardar += 1;
            if !d.encendido {
                return;
            }
        }
        self.apuntar();
        if f.bpm > 0.0 {
            self.cambiar_cancion(ruta, |c| poner_en(c, Some(f)));
            self.aviso(crate::Aviso::Bpm);
        }
    }

    /// La que empieza a sonar es de una carpeta en línea: su BPM se calcula con la copia que se baja para reproducirla.
    pub(crate) fn tempo_en_linea(self: &Arc<Self>, ruta: &str) {
        self.dejar_tempo_en_linea();
        let b = self.biblioteca();
        let Some(c) = b.buscar(ruta).map(|i| *b.cancion(i)) else { return };
        let ct = Cancel::new();
        {
            let mut d = tomar(&self.tempos.dentro);
            if !d.encendido || !c.es(marca::EN_LINEA) || c.bpm_etiqueta > 0 || c.bpm_red > 0 || d.de(ruta, &c).is_some() {
                return;
            }
            d.oyendo = Some((ct.clone(), ruta.into()));
        }
        self.cambiar_cancion(ruta, |c| c.poner(marca::BPM_CALCULANDO, true));
        self.aviso(crate::Aviso::Bpm);
        let (n, ruta) = (self.clone(), ruta.to_owned());
        hilo("calcular BPM en línea", move || {
            if let Some(t) = n.analizar_descarga(&ruta, &ct) {
                n.tempo_medido(&ruta, t);
            }
            let mia = {
                let mut d = tomar(&n.tempos.dentro);
                d.oyendo.take_if(|(_, r)| *r == ruta && !ct.is_cancelled()).is_some()
            };
            if mia {
                n.cambiar_cancion(&ruta, |c| c.poner(marca::BPM_CALCULANDO, false));
                n.aviso(crate::Aviso::Bpm);
            }
        });
    }

    pub(crate) fn dejar_tempo_en_linea(&self) {
        let antes = tomar(&self.tempos.dentro).oyendo.take();
        if let Some((ct, ruta)) = antes {
            ct.cancel();
            self.cambiar_cancion(&ruta, |c| c.poner(marca::BPM_CALCULANDO, false));
            self.aviso(crate::Aviso::Bpm);
        }
    }

    fn analizar_descarga(&self, ruta: &str, ct: &Cancel) -> Option<Tempo> {
        /// Lo que se espera a tener bajado antes de decodificar más: si esperase el decodificador de Windows, que usa unos
        /// pocos hilos para todo, podría parar también a la que suena.
        const DELANTE: u64 = 1 << 20;
        let abrir = || self.linea.0.open_downloaded(ruta, ct);
        let mut espera = abrir()?;
        espera.wait_ahead(DELANTE).ok()?;
        let donde = Arc::new(AtomicU64::new(0));
        let origen = Origen::Flujo(Arc::new(Bajado(Mutex::new(Some(abrir()?)), donde.clone(), datos::rutas::nombre(ruta).into())));
        let mut cortada = false;
        let r = analizar(&origen, Que { tempo: true, ..Default::default() }, &Freno::default(), || {
            ceder(self.en_fondo.load(SeqCst));
            let _ = espera.seek(SeekFrom::Start(donde.load(SeqCst)));
            cortada = espera.wait_ahead(DELANTE).is_err() || ct.is_cancelled();
            !cortada
        });
        // sin leerla entera (dejó de sonar o se apagó) no vale; muy corta, vale sin BPM
        let r = r.ok()?;
        (!cortada && !ct.is_cancelled()).then(|| r.tempo.unwrap_or(Tempo { bpm: 0.0, seguridad: 0.0 }))
    }
}

/// Lo ya bajado de la que suena, y por dónde lo va leyendo el decodificador.
struct Bajado(Mutex<Option<DownloadedStream>>, Arc<AtomicU64>, String);

impl Abridor for Bajado {
    fn abrir(&self) -> io::Result<Box<dyn Flujo>> {
        let f = tomar(&self.0).take().ok_or(io::ErrorKind::Unsupported)?;
        Ok(Box::new(FlujoBajado(f, self.1.clone())))
    }
    fn nombre(&self) -> &str {
        &self.2
    }
}

struct FlujoBajado(DownloadedStream, Arc<AtomicU64>);
impl Read for FlujoBajado {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(b)?;
        self.1.fetch_add(n as u64, SeqCst);
        Ok(n)
    }
}
impl Seek for FlujoBajado {
    fn seek(&mut self, a: SeekFrom) -> io::Result<u64> {
        let p = self.0.seek(a)?;
        self.1.store(p, SeqCst);
        Ok(p)
    }
}
impl Flujo for FlujoBajado {
    fn largo(&self) -> u64 {
        self.0.len()
    }
}

/// La biblioteca vista por el servicio de BPM de Deezer.
pub(crate) struct ParaBpm(pub Weak<Nucleo>);

impl BpmLibrary for ParaBpm {
    fn len(&self) -> usize {
        self.0.upgrade().map_or(0, |n| n.biblioteca().len())
    }
    fn song(&self, i: usize) -> Option<Song> {
        let b = self.0.upgrade()?.biblioteca();
        (i < b.len()).then(|| para_red(&b, i as u32))
    }
    fn found(&self, ruta: &str, bpm: u32) {
        if let Some(n) = self.0.upgrade()
            && n.cambiar_cancion(ruta, |c| c.bpm_red = bpm.min(u16::MAX as u32) as u16)
        {
            n.aviso(crate::Aviso::Bpm);
        }
    }
}
