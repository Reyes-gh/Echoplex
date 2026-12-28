//! Lo que el reproductor pide (canciones, radio, portada) y lo que se hace con lo que cuenta: escuchas, Last.fm, Discord,
//! volumen y BPM medidos.

use crate::linea::AbridorRed;
use crate::nucleo::{Nucleo, Oyendo, hilo, para_red, tomar};
use crate::Aviso;
use audio::origen::Origen;
use audio::reproductor::{self as rep, Id};
use audio::sonoridad::{Etiquetas, Medida, de_album, en_bruto, normalizar};
use datos::biblioteca::{Biblioteca, RUTA_TODA};
use datos::cancion::{Cancion, marca};
use datos::portadas::Candidata;
use datos::{catalogo, fechas, listas};
use red::Listen;
use red::discord::NowPlaying;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Weak};

/// Cuántas añade la radio al acabarse la lista.
const DE_RADIO: usize = 25;

/// Las canciones, para el reproductor.
pub(crate) struct Musica(pub Weak<Nucleo>);

impl rep::Biblioteca for Musica {
    fn cancion(&self, id: Id) -> Option<rep::Cancion> {
        let n = self.0.upgrade()?;
        let (b, i) = n.cancion_de(id)?;
        let c = b.cancion(i);
        let ruta = b.ruta(i);
        let en_linea = c.es(marca::EN_LINEA);
        let mut clave = DefaultHasher::new();
        catalogo::clave_album_de(&b, i).to_lowercase().hash(&mut clave);
        Some(rep::Cancion {
            id,
            titulo: b.titulo(i).into(),
            artista: b.artista(i).into(),
            album: b.album(i).into(),
            duracion: c.segundos(),
            ganancia_db: n.ganancia(&b, i),
            medir_tempo: n.tempos.quiere(&ruta, en_linea),
            clave_album: clave.finish(),
            disco: c.disco,
            pista: c.pista,
            texto_carga: if c.es(marca::NUBE) {
                Some("Descargando de OneDrive…".into())
            } else if en_linea {
                n.linea.0.source_of(&ruta).map(|s| format!("Cargando desde {}…", s.name))
            } else {
                None
            },
            origen: if en_linea {
                Origen::Flujo(Arc::new(AbridorRed { linea: n.linea.0.clone(), ruta }))
            } else {
                Origen::archivo(b.camino(i))
            },
        })
    }

    fn radio(&self, actual: Id, contexto: &[Id]) -> Vec<Id> {
        let Some(n) = self.0.upgrade() else { return Vec::new() };
        let Some((b, i)) = n.cancion_de(actual) else { return Vec::new() };
        // los de la lista son de la misma biblioteca que la que suena
        let fuera: Vec<u32> = contexto.iter().filter_map(|&x| n.cancion_de(x)).map(|x| x.1).collect();
        let v = listas::radio(&b, &tomar(&n.usuario), i, &fuera, DE_RADIO, &mut tomar(&n.azar));
        n.ids(&v)
    }

    fn portada(&self, id: Id) -> Option<Vec<u8>> {
        let n = self.0.upgrade()?;
        let (b, i) = n.cancion_de(id)?;
        n.portada_original(&b, i)
    }
}

fn si(v: f32) -> Option<f64> {
    (!v.is_nan()).then_some(v as f64)
}

pub(crate) fn etiquetas_de(c: &Cancion) -> Etiquetas {
    Etiquetas { pista: si(c.ganancia), pico_pista: si(c.pico), album: si(c.ganancia_album), pico_album: si(c.pico_album) }
}

impl Nucleo {
    // ---------- volumen ----------

    pub(crate) fn medida(&self, b: &Biblioteca, i: u32) -> Option<Medida> {
        let c = b.cancion(i);
        tomar(&self.sonoridad).medida(&b.ruta(i), c.tam as i64, c.modificada)
    }

    fn medida_album(&self, b: &Biblioteca, i: u32) -> Option<Medida> {
        let (_, v) = catalogo::album_de(b, i)?;
        de_album(v.into_iter().map(|j| self.medida(b, j)))
    }

    fn ganancia(&self, b: &Biblioteca, i: u32) -> f64 {
        let modo = tomar(&self.ajustes).normalization.clone();
        if modo == "off" {
            return 0.0;
        }
        let por_album = modo == "album" || modo == "smart" && {
            let m = tomar(&self.modo);
            !m.1 && (m.0.starts_with("album:") || m.0.starts_with("folder:"))
        };
        normalizar(&etiquetas_de(b.cancion(i)), self.medida(b, i), por_album, || self.medida_album(b, i))
    }

    /// Los valores sin limitar, para que normalice el móvil: de las etiquetas o, si no, medidos.
    pub(crate) fn ganancias_en_bruto(&self, b: &Biblioteca, i: u32) -> Etiquetas {
        let e = etiquetas_de(b.cancion(i));
        if e.pista.is_some() { e } else { en_bruto(&e, self.medida(b, i), None) }
    }

    pub(crate) fn medida_nueva(self: &Arc<Self>, ruta: &str, m: Medida) {
        let b = self.biblioteca();
        let Some(c) = b.buscar(ruta).map(|i| *b.cancion(i)) else { return };
        if !c.ganancia.is_nan() {
            return;
        }
        let primera = {
            let mut s = tomar(&self.sonoridad);
            let primera = s.medida(ruta, c.tam as i64, c.modificada).is_none();
            s.poner(ruta, c.tam as i64, c.modificada, m);
            primera
        };
        self.sonoridad_nueva.store(true, SeqCst);
        self.apuntar();
        if primera {
            // también si es la siguiente, ya preparada: que entre con su volumen
            self.con_reproductor(|r| r.refrescar_ganancia());
        }
    }

    // ---------- portada ----------

    /// La imagen tal cual está en el disco (Discord y los controles de Windows): la de su carpeta o la de dentro.
    pub(crate) fn portada_original(&self, b: &Biblioteca, i: u32) -> Option<Vec<u8>> {
        let c = b.cancion(i);
        let elegidas = tomar(&self.portadas).clone();
        let de_carpeta = elegidas.archivo(&b.ruta_carpeta(c.carpeta), &self.linea).and_then(|f| self.bytes(b, &Candidata::Archivo(f)));
        de_carpeta.or_else(|| if c.es(marca::NUBE) { None } else { self.bytes(b, &Candidata::Incrustada(i)) })
    }

    /// Los bytes de una candidata; las de internet, de la copia del disco si ya se bajaron.
    pub(crate) fn bytes(&self, b: &Biblioteca, c: &Candidata) -> Option<Vec<u8>> {
        match c {
            Candidata::Archivo(f) if self.linea.0.is_online(f) => self.linea.0.image_cover(f, &red::Cancel::new()),
            Candidata::Incrustada(i) if b.cancion(*i).es(marca::EN_LINEA) => self.linea.incrustada(&b.ruta(*i)),
            _ => datos::portadas::bytes(b, c, &self.linea),
        }
    }

    // ---------- Discord ----------

    pub(crate) fn a_discord(&self) {
        let Some(d) = self.discord.get().filter(|d| d.enabled()) else { return };
        let ahora = self.con_reproductor(|r| (r.estado(), r.posicion()));
        d.update(ahora.and_then(|(e, posicion)| {
            let (b, i) = self.cancion_de(e.actual?)?;
            Some(NowPlaying {
                song: Arc::new(para_red(&b, i)),
                title: b.titulo(i).into(),
                artist: b.artista(i).into(),
                album: b.album(i).into(),
                playing: e.sonando,
                position: posicion,
                duration: e.duracion,
            })
        }));
    }

    // ---------- lo que cuenta el reproductor ----------

    /// Desde el hilo del reproductor: nada de aquí espera al disco ni a la red.
    pub(crate) fn del_reproductor(self: &Arc<Self>, a: rep::Aviso) {
        match &a {
            rep::Aviso::Estado => {
                self.mirar_modo();
                self.a_discord();
            }
            rep::Aviso::Abierta(id) => self.abierta(*id),
            rep::Aviso::ContextoEmpezado(c) => {
                tomar(&self.ajustes).apuntar_reciente(c);
                self.apuntar_ajustes();
            }
            rep::Aviso::Escuchado(id, s) => self.escuchado(*id, *s),
            rep::Aviso::Contada(id) => {
                if let Some(ruta) = self.ruta_de(*id) {
                    tomar(&self.usuario).apuntar_reproduccion(&ruta);
                    self.apuntar();
                }
            }
            rep::Aviso::Duracion(id, d) => {
                if let Some(ruta) = self.ruta_de(*id) {
                    let ms = (d * 1000.0) as u32;
                    self.cambiar_cancion(&ruta, |c| {
                        if c.ms == 0 {
                            c.ms = ms;
                        }
                    });
                }
                self.a_discord();
            }
            rep::Aviso::Medida(id, m) => {
                if let Some(ruta) = self.ruta_de(*id) {
                    self.medida_nueva(&ruta, *m);
                }
            }
            rep::Aviso::Tempo(id, t) => {
                if let Some(ruta) = self.ruta_de(*id) {
                    self.tempo_medido(&ruta, *t);
                }
            }
            rep::Aviso::Cola | rep::Aviso::Nota(_) | rep::Aviso::Fallo(..) => {}
        }
        self.aviso(Aviso::Reproductor(a));
    }

    pub(crate) fn ruta_de(&self, id: Id) -> Option<String> {
        self.cancion_de(id).map(|(b, i)| b.ruta(i))
    }

    /// Con otra lista o el aleatorio, la normalización inteligente puede ser otra.
    fn mirar_modo(&self) {
        let Some(e) = self.con_reproductor(|r| r.estado()) else { return };
        let cambia = {
            let mut m = tomar(&self.modo);
            let ahora = (e.contexto, e.aleatorio);
            let cambia = *m != ahora;
            *m = ahora;
            cambia
        };
        if cambia && tomar(&self.ajustes).normalization == "smart" {
            self.con_reproductor(|r| r.refrescar_ganancia());
        }
    }

    fn abierta(self: &Arc<Self>, id: Id) {
        let Some((b, i)) = self.cancion_de(id) else { return };
        let ruta = b.ruta(i);
        let c = *b.cancion(i);
        {
            let mut o = tomar(&self.oyendo);
            let ultima = o.ultima;
            *o = Oyendo { ruta: ruta.clone(), cancion: para_red(&b, i), inicio: ahora_unix(), ultima, ..Default::default() };
        }
        drop(b);
        self.tempo_en_linea(&ruta);
        // estaba solo en la nube, o aún no se sabía nada de ella: ahora ya se puede leer
        if c.es(marca::NUBE) || !c.es(marca::LEIDA) {
            let n = self.clone();
            hilo("releer", move || n.releer(&ruta));
        }
        self.a_discord();
    }

    fn escuchado(self: &Arc<Self>, id: Id, s: f64) {
        let ahora = self.cancion_de(id);
        let duracion = self.con_reproductor(|r| r.estado().duracion).unwrap_or(0.0);
        let ruta = {
            let mut o = tomar(&self.oyendo);
            o.ultima = fechas::ahora_utc();
            match &ahora {
                Some((b, i)) => b.ruta(*i),
                // ya no está en la biblioteca, pero sigue sonando
                None => o.ruta.clone(),
            }
        };
        if ruta.is_empty() {
            return;
        }
        tomar(&self.usuario).apuntar_segundos(&ruta, s);
        self.apuntar();
        self.escucha_a_cuentas(&ruta, ahora, s, duracion);
        self.a_discord();
    }

    /// Cuenta lo escuchado de verdad (sin pausas ni saltos): con la mitad o 4 minutos, se apunta en Last.fm y ListenBrainz.
    fn escucha_a_cuentas(&self, ruta: &str, ahora: Option<(Arc<Biblioteca>, u32)>, s: f64, duracion: f64) {
        let Some(cuentas) = self.cuentas() else { return };
        let mut o = tomar(&self.oyendo);
        if o.ruta != ruta || o.enviada {
            return;
        }
        if let Some((b, i)) = ahora {
            o.cancion = para_red(&b, i);
        }
        if !std::mem::replace(&mut o.avisada, true)
            && let Some(l) = Listen::of(&o.cancion, o.inicio)
        {
            cuentas.now_playing(&l);
        }
        o.oido += s;
        let d = o.cancion.duration.unwrap_or(duracion);
        if d > 0.0 && d < 30.0 {
            return; // regla de Last.fm
        }
        if o.oido < if d > 0.0 { (d / 2.0).min(240.0) } else { 240.0 } {
            return;
        }
        o.enviada = true;
        if let Some(l) = Listen::of(&o.cancion, o.inicio) {
            cuentas.scrobble(l);
        }
    }

    // ---------- listas ----------

    /// Las canciones de una lista por su clave: `folder:…`, `playlist:…`, `album:…`, `artist:…`, `genre:…`, `favorites`, `history` o
    /// `recent`.
    pub fn canciones_de_contexto(self: &Arc<Self>, contexto: &str) -> Option<Vec<u32>> {
        let b = self.biblioteca();
        let (tipo, clave) = contexto.split_once(':').unwrap_or((contexto, ""));
        Some(match tipo {
            "folder" => {
                let mut v = b.canciones_bajo(b.buscar_carpeta(clave)?);
                if clave != RUTA_TODA && tomar(&self.ajustes).folder_favorites_only {
                    v.retain(|i| b.cancion(*i).es(marca::FAVORITA));
                }
                v
            }
            "playlist" => {
                let mut u = tomar(&self.usuario);
                if listas::refrescar(&b, &mut u, clave, false, &mut tomar(&self.azar)) {
                    self.apuntar();
                }
                b.resolver(u.canciones_de(u.playlist(clave)?))
            }
            "album" => catalogo::album(&b, clave)?.1,
            "artist" => catalogo::canciones_de_artista(&b, clave),
            "genre" => catalogo::canciones_de_genero(&b, clave),
            "favorites" => b.resolver(tomar(&self.usuario).favoritas()),
            "history" => b.resolver(tomar(&self.usuario).historial().take(500).map(|h| h.0)),
            "recent" => {
                let mut v: Vec<u32> = (0..b.len() as u32).collect();
                v.sort_by_key(|i| std::cmp::Reverse(b.cancion(*i).creada));
                v.truncate(300);
                v
            }
            _ => return None,
        })
    }

    pub fn nombre_de_contexto(&self, contexto: &str) -> String {
        let b = self.biblioteca();
        let (tipo, clave) = contexto.split_once(':').unwrap_or((contexto, ""));
        match tipo {
            "folder" if clave == RUTA_TODA => "Toda tu música".into(),
            "folder" => b.buscar_carpeta(clave).map_or_else(|| datos::rutas::nombre(clave).into(), |c| b.nombre_visible(c)),
            "playlist" => tomar(&self.usuario).playlist(clave).map_or("Playlist".into(), |p| p.nombre.clone()),
            "album" => catalogo::album(&b, clave).map_or("Álbum".into(), |(a, _)| b.textos.ver(a.nombre).into()),
            "artist" | "genre" => clave.into(),
            "favorites" => "Favoritas".into(),
            "history" => "Historial".into(),
            "recent" => "Añadidas recientemente".into(),
            _ => "Cola".into(),
        }
    }
}

pub(crate) fn ahora_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
