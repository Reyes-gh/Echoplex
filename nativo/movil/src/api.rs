//! Las llamadas que devuelven datos (con la biblioteca en exclusiva y el índice al día).

use crate::datos::{Biblioteca, Ficha, Lista, Usuario, Verso};
use crate::indice::{Album, Artista, Indice, mas_repetido, texto_id};
use crate::nodo::{Nodo, Sobre, Valor, escapar_json};
use crate::servidor::tipo_contenido;
use crate::win::{self, ancha, igual, nombre, padre};
use red::httplite::Request;
use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::Path;

const ARTICULOS: &str = "The El La Los Las Le Les Die Der Das";

/// Ganancia y pico.
type Sonoridad = (Option<f64>, Option<f64>);

/// Lo que el servidor recuerda entre peticiones.
#[derive(Default)]
pub struct Memoria {
    /// Ruta, cuándo (UTC) y app.
    sonando: Option<(String, i64, String)>,
    cola: Option<Option<Cola>>,
}

/// La cola que guardó una app, como en `movil-cola.json`.
#[derive(Default, Clone)]
struct Cola {
    canciones: Vec<String>,
    actual: Option<String>,
    posicion: i64,
    cambiada: i64,
    por: String,
}

impl Cola {
    fn leer(archivo: &Path) -> Option<Cola> {
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(archivo).ok()?).ok()?;
        let o = v.as_object()?;
        Some(Cola {
            canciones: o.get("Songs").and_then(|s| s.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
            actual: v["Current"].as_str().map(String::from),
            posicion: v["Position"].as_i64().unwrap_or(0),
            cambiada: v["Changed"].as_str().and_then(win::de_iso).unwrap_or(0),
            por: v["ChangedBy"].as_str().unwrap_or("").into(),
        })
    }

    fn json(&self) -> String {
        let mut s = String::from("{\"Songs\":[");
        for (i, c) in self.canciones.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            escapar_json(&mut s, c);
        }
        s.push_str("],\"Current\":");
        match &self.actual {
            Some(a) => escapar_json(&mut s, a),
            None => s.push_str("null"),
        }
        s += &format!(",\"Position\":{},\"Changed\":", self.posicion);
        escapar_json(&mut s, &win::iso_local(self.cambiada));
        s.push_str(",\"ChangedBy\":");
        escapar_json(&mut s, &self.por);
        s.push('}');
        s
    }
}

pub fn entero(req: &Request, clave: &str, si_no: i32, max: i32) -> usize {
    req.get(clave).and_then(|v| v.trim().parse::<i32>().ok()).map_or(si_no, |v| v.clamp(0, max)) as usize
}

fn numero(req: &Request, clave: &str) -> Option<i64> {
    req.get(clave)?.trim().parse::<i32>().ok().map(i64::from)
}

/// Sin «The», «El», «Los»… delante, para ordenar y agrupar por letra.
fn para_ordenar(n: &str) -> &str {
    ARTICULOS
        .split(' ')
        .find(|a| n.encode_utf16().count() > a.len() + 1 && win::empieza(n, a) && n.as_bytes().get(a.len()) == Some(&b' '))
        .map_or(n, |a| &n[a.len() + 1..])
}

fn letra_indice(b: &dyn Biblioteca, n: &str) -> String {
    match b.plegar(para_ordenar(n)).chars().next() {
        Some(c) if c.len_utf16() == 1 && c.is_alphabetic() => win::mayuscula(c).to_string(),
        _ => "#".into(),
    }
}

/// Agrupa por letra, «#» al final, y dentro por nombre.
/// Cada letra con los suyos (y su nombre).
type Letras<T> = Vec<(String, Vec<(T, String)>)>;

fn por_letras<T>(b: &dyn Biblioteca, v: impl Iterator<Item = (T, String)>) -> Letras<T> {
    let mut grupos: Letras<T> = Vec::new();
    for x in v {
        let l = letra_indice(b, &x.1);
        match grupos.iter_mut().find(|g| g.0 == l) {
            Some(g) => g.1.push(x),
            None => grupos.push((l, vec![x])),
        }
    }
    grupos.sort_by(|a, b| {
        let k = |s: &str| if s == "#" { "~".encode_utf16().collect::<Vec<_>>() } else { s.encode_utf16().collect() };
        k(&a.0).cmp(&k(&b.0))
    });
    for g in &mut grupos {
        win::por_natural(&mut g.1, |x| ancha(para_ordenar(&x.1)));
    }
    grupos
}

fn barajar<T>(v: &mut [T]) {
    for i in (1..v.len()).rev() {
        v.swap(i, win::al_azar(i + 1));
    }
}

fn segundos(f: &Ficha) -> f64 {
    f.ms.map_or(0.0, |ms| f64::from(ms) / 1000.0)
}

fn duracion_total(b: &dyn Biblioteca, ids: &[u32]) -> i64 {
    ids.iter().map(|&i| segundos(&b.cancion(i))).sum::<f64>().round_ties_even() as i64
}

fn genero_es(f: &Ficha, genero: &str) -> bool {
    igual(f.genero.trim(), genero.trim())
}

pub struct Api<'a> {
    pub b: &'a dyn Biblioteca,
    pub u: &'a mut dyn Usuario,
    pub ix: &'a mut Indice,
    pub usuario: &'a str,
    pub sobre: Sobre<'a>,
    pub datos: &'a Path,
    pub memoria: &'a mut Memoria,
    /// Sonoridad de cada álbum: una vez por petición.
    pub sonoridad: HashMap<u32, Option<Sonoridad>>,
}

impl Api<'_> {
    // ---------- elementos ----------

    pub fn cancion(&mut self, etiqueta: &'static str, n: u32) -> Nodo {
        let b = self.b;
        let f = b.cancion(n);
        let ruta = b.ruta(n);
        let id = self.ix.id_de(n);
        let al = self.ix.album_de(n);
        let album = &self.ix.albumes[al as usize];
        let album_id = texto_id("al", album.id);
        let artista = self.ix.artista_de(al).map(|a| texto_id("ar", a.id));
        let carpeta = self.ix.id_carpeta(padre(&ruta).unwrap_or(""));
        let segs = segundos(&f);
        let escucha = self.u.escucha(&ruta);
        let genero = f.genero.trim();
        let mut s = Nodo::new(etiqueta);
        s.pon("id", id).pon("parent", carpeta).pon("isDir", false).pon("title", f.titulo).pon("album", f.album).pon("artist", f.artista);
        if f.pista > 0 {
            s.pon("track", f.pista as i32);
        }
        if f.ano > 0 {
            s.pon("year", f.ano as i32);
        }
        let ext = win::extension(&ruta);
        s.pon("genre", genero)
            .pon("coverArt", album_id.clone())
            .pon("size", f.tam as i64)
            .pon("contentType", tipo_contenido(&ruta))
            .pon("suffix", win::minusculas(ext.trim_start_matches('.')));
        if segs > 0.0 {
            s.pon("duration", segs.round_ties_even() as i64);
            s.pon("bitRate", (f.tam as f64 * 8.0 / segs / 1000.0).round_ties_even() as i64);
        }
        s.pon("path", b.relativa(n).replace('\\', "/")).pon("isVideo", false);
        if let Some(e) = escucha.filter(|e| e.veces > 0) {
            s.pon("playCount", e.veces).pon("played", win::iso(e.ultima));
        }
        if f.disco > 0 {
            s.pon("discNumber", f.disco as i32);
        }
        let creada = win::iso(if f.creada > 0 { win::a_utc(f.creada) } else { win::ahora_utc() });
        s.pon("created", creada.clone());
        if self.u.es_favorita(&ruta) {
            s.pon("starred", creada); // no se guarda cuándo: basta con que esté
        }
        s.pon("albumId", album_id).pon_si("artistId", artista).pon("type", "music").pon("mediaType", "song");

        let (mut ag, mut ap) = (f.ganancia_album, f.pico_album);
        if ag.is_none() {
            let (ix, canciones) = (al, &self.ix.albumes[al as usize].canciones);
            let todo = *self.sonoridad.entry(ix).or_insert_with(|| {
                // la de las etiquetas de esta manda; si no la tiene, la medida del álbum entero
                b.medida_album(canciones).map(|(g, p)| (Some(g), Some(p)))
            });
            if let Some(t) = todo {
                (ag, ap) = t;
            }
        }
        if f.ganancia.is_some() || ag.is_some() {
            let r = s.hijo("replayGain");
            r.pon_si("trackGain", f.ganancia.map(Valor::D))
                .pon_si("albumGain", ag.map(Valor::D))
                .pon_si("trackPeak", f.pico.map(Valor::D))
                .pon_si("albumPeak", ap.map(Valor::D));
        }
        s
    }

    fn escuchas(&self, ids: &[u32]) -> Vec<crate::datos::Escucha> {
        ids.iter().filter_map(|&i| self.u.escucha(&self.b.ruta(i))).collect()
    }

    pub fn album(&mut self, etiqueta: &'static str, i: u32) -> Nodo {
        let b = self.b;
        let a: &Album = &self.ix.albumes[i as usize];
        let id = texto_id("al", a.id);
        let artista = self.ix.artista_de(i).map(|x| texto_id("ar", x.id));
        let escuchas = self.escuchas(&a.canciones);
        // los géneros que solo cambian en mayúsculas cuentan juntos, con el nombre del primero
        let generos: Vec<&str> = a.canciones.iter().map(|&c| b.cancion(c).genero).filter(|g| !g.is_empty()).map(str::trim).collect();
        let genero = mas_repetido(generos.iter().map(|g| generos.iter().position(|x| igual(x, g)).unwrap_or(0))).map(|p| generos[p]);
        let creada = a.canciones.iter().map(|&c| b.cancion(c).creada).min().unwrap_or(0);
        let mut n = Nodo::new(etiqueta);
        let visible = if a.nombre.is_empty() { nombre(&a.carpeta) } else { &a.nombre };
        n.pon("id", id.clone())
            .pon("name", visible)
            .pon("title", &*a.nombre)
            .pon("album", &*a.nombre)
            .pon("artist", &*a.artista)
            .pon_si("artistId", artista)
            .pon("coverArt", id)
            .pon("songCount", a.canciones.len())
            .pon("duration", duracion_total(b, &a.canciones))
            .pon("created", win::iso(win::a_utc(creada)))
            .pon("isDir", true);
        let (carpeta, ano) = (padre(&a.carpeta).unwrap_or(&a.carpeta).to_string(), a.ano);
        n.pon("parent", self.ix.id_carpeta(&carpeta));
        if ano > 0 {
            n.pon("year", ano as i32);
        }
        n.pon_si("genre", genero);
        if !escuchas.is_empty() {
            n.pon("playCount", escuchas.iter().map(|e| i64::from(e.veces)).sum::<i64>());
            n.pon("played", win::iso(escuchas.iter().map(|e| e.ultima).max().unwrap_or(0)));
        }
        n
    }

    /// Un álbum como carpeta (para las llamadas «por carpetas»).
    pub fn album_carpeta(&mut self, i: u32) -> Nodo {
        let carpeta = self.ix.albumes[i as usize].carpeta.to_string();
        let id = self.ix.id_carpeta(&carpeta);
        let encima = self.ix.id_carpeta(padre(&carpeta).unwrap_or(&carpeta));
        let a = &self.ix.albumes[i as usize];
        let mut n = Nodo::new("album");
        n.pon("id", id)
            .pon("parent", encima)
            .pon("isDir", true)
            .pon("title", if a.nombre.is_empty() { nombre(&a.carpeta) } else { &a.nombre })
            .pon("album", &*a.nombre)
            .pon("artist", &*a.artista)
            .pon("coverArt", texto_id("al", a.id));
        n
    }

    pub fn artista(&self, i: u32) -> Nodo {
        let a: &Artista = &self.ix.artistas[i as usize];
        let id = texto_id("ar", a.id);
        let mut n = Nodo::new("artist");
        n.pon("id", id.clone()).pon("name", &*a.nombre).pon("coverArt", id).pon("albumCount", a.albumes.len());
        n
    }

    fn resolver(&self, lista: &str) -> Vec<u32> {
        self.u.canciones_de(lista).filter_map(|r| self.b.buscar(r)).collect()
    }

    fn lista(&mut self, id: &str, con_canciones: bool) -> Option<Nodo> {
        let (nom, creada, inteligente) = {
            let Lista { nombre, creada, inteligente, .. } = self.u.listas().find(|l| l.id == id)?;
            (nombre.to_string(), win::iso(creada), inteligente)
        };
        let canciones = self.resolver(id);
        let mut huellas = String::from("mosaico|");
        for (i, r) in self.u.canciones_de(id).take(200).enumerate() {
            if i > 0 {
                huellas.push('|');
            }
            huellas += r;
        }
        let portada = format!("pl-{id}-{}", win::hex(&win::sha1(win::minusculas(&huellas).as_bytes())[..4]));
        let mut n = Nodo::new("playlist");
        n.pon("id", format!("pl-{id}"))
            .pon("name", nom)
            .pon_si("comment", inteligente.then_some("Inteligente: se rellena sola en Echoplex"))
            .pon("owner", self.usuario)
            .pon("public", false)
            .pon("songCount", canciones.len())
            .pon("duration", duracion_total(self.b, &canciones))
            .pon("created", creada.clone())
            .pon("changed", creada)
            .pon("coverArt", portada)
            .pon("readonly", inteligente);
        if con_canciones {
            n.lista("entry");
            for c in canciones {
                let nodo = self.cancion("entry", c);
                n.add(nodo);
            }
        }
        Some(n)
    }

    /// El identificador de la playlist «pl-…» (o el suyo a secas) y si es inteligente.
    fn lista_por_id(&self, id: Option<&str>) -> Option<(String, bool)> {
        let id = id?;
        self.u.listas().find(|l| id.strip_prefix("pl-") == Some(l.id) || l.id == id).map(|l| (l.id.to_string(), l.inteligente))
    }

    // ---------- listas ----------

    /// Los álbumes de una carpeta de música (musicFolderId) o todos.
    fn filtrados(&self, req: &Request) -> Vec<u32> {
        let carpeta = numero(req, "musicFolderId");
        (0..self.ix.albumes.len() as u32)
            .filter(|&i| carpeta.is_none_or(|c| self.ix.numero_carpeta(&self.ix.albumes[i as usize].carpeta) as i64 == c))
            .collect()
    }

    fn canciones_de_albumes<'s>(&'s self, albumes: &'s [u32]) -> impl Iterator<Item = u32> + 's {
        albumes.iter().flat_map(|&a| self.ix.albumes[a as usize].canciones.iter().copied())
    }

    fn lista_albumes(&self, req: &Request) -> Option<Vec<u32>> {
        let mut v = self.filtrados(req);
        let b = self.b;
        let al = |i: u32| &self.ix.albumes[i as usize];
        match req.get("type")? {
            "random" => barajar(&mut v),
            "newest" => v.sort_by_cached_key(|&i| Reverse(al(i).canciones.iter().map(|&c| b.cancion(c).creada).max())),
            "frequent" | "highest" => {
                let veces = |i: u32| self.escuchas(&al(i).canciones).iter().map(|e| i64::from(e.veces)).sum::<i64>();
                v.retain(|&i| veces(i) > 0);
                v.sort_by_cached_key(|&i| Reverse(veces(i)));
            }
            "recent" => {
                let ultima = |i: u32| self.escuchas(&al(i).canciones).iter().map(|e| e.ultima).max().unwrap_or(0);
                v.retain(|&i| ultima(i) > 0);
                v.sort_by_cached_key(|&i| Reverse(ultima(i)));
            }
            "alphabeticalByName" => win::por_natural(&mut v, |&i| ancha(&al(i).nombre)),
            "alphabeticalByArtist" => {
                win::por_natural(&mut v, |&i| ancha(&al(i).nombre));
                v.sort_by_key(|&i| al(i).ano);
                win::por_natural(&mut v, |&i| ancha(para_ordenar(&al(i).artista)));
            }
            "starred" => v.retain(|&i| al(i).canciones.iter().all(|&c| self.u.es_favorita(&b.ruta(c)))),
            "byYear" => {
                let (de, a) = (entero(req, "fromYear", 0, 9999) as u32, entero(req, "toYear", 9999, 9999) as u32);
                v.retain(|&i| (de.min(a)..=de.max(a)).contains(&al(i).ano));
                v.sort_by_key(|&i| if de <= a { i64::from(al(i).ano) } else { -i64::from(al(i).ano) });
            }
            "byGenre" => {
                let g = req.get("genre").unwrap_or("");
                v.retain(|&i| al(i).canciones.iter().any(|&c| genero_es(&b.cancion(c), g)));
            }
            _ => return None,
        }
        Some(v.into_iter().skip(entero(req, "offset", 0, i32::MAX)).take(entero(req, "size", 10, 500)).collect())
    }

    fn carpeta(&mut self, dir: &str) -> Nodo {
        let b = self.b;
        let es_raiz = self.ix.raices.iter().any(|r| igual(r, dir));
        let id = self.ix.id_carpeta(dir);
        let mut n = Nodo::new("directory");
        n.pon("id", id.clone()).pon("name", if es_raiz { b.nombre_raiz(dir) } else { Cow::Borrowed(nombre(dir)) }.as_ref());
        if let Some(p) = padre(dir).filter(|_| !es_raiz) {
            n.pon("parent", self.ix.id_carpeta(p));
        }
        n.lista("child");
        let mut hijas = b.hijas(dir);
        win::por_natural(&mut hijas, |d| ancha(nombre(d)));
        for sub in hijas {
            let primera = primera_de(b, &sub);
            let artista = primera.map(|p| b.cancion(p).artista);
            let sub_id = self.ix.id_carpeta(&sub);
            let h = n.item("child");
            h.pon("id", sub_id.clone()).pon("parent", id.clone()).pon("isDir", true).pon("title", nombre(&sub)).pon_si("artist", artista).pon("coverArt", sub_id);
        }
        for c in sueltas(b, dir) {
            let nodo = self.cancion("child", c);
            n.add(nodo);
        }
        n
    }

    fn indices(&mut self, n: &mut Nodo, req: &Request) {
        let b = self.b;
        n.lista("index");
        let todas: Vec<String> = self.ix.raices.iter().map(|r| r.to_string()).collect();
        let raices = match numero(req, "musicFolderId") {
            Some(f) if f >= 1 && f <= todas.len() as i64 => vec![todas[f as usize - 1].clone()],
            _ => todas,
        };
        let carpetas = raices.iter().flat_map(|r| b.hijas(r)).map(|d| {
            let n = nombre(&d).to_string();
            (d, n)
        });
        for (letra, grupo) in por_letras(b, carpetas) {
            let indice = n.item("index");
            indice.pon("name", letra);
            for (d, nom) in grupo {
                let id = self.ix.id_carpeta(&d);
                indice.item("artist").pon("id", id).pon("name", nom);
            }
        }
        for r in &raices {
            for c in sueltas(b, r) {
                let nodo = self.cancion("child", c);
                n.add(nodo);
            }
        }
    }

    fn escuchado(&mut self, req: &Request) {
        let envio = !req.get("submission").is_some_and(|s| s.eq_ignore_ascii_case("false"));
        let horas: Vec<&str> = req.all("time").collect();
        for (i, id) in req.all("id").enumerate() {
            let Some(n) = self.ix.cancion(id) else { continue };
            let ahora = win::ahora_utc();
            let ms = horas.get(i).and_then(|t| t.trim().parse::<i64>().ok()).unwrap_or_else(|| win::unix_ms(ahora));
            let ruta = self.b.ruta(n);
            if envio {
                self.u.escuchada(self.b, &ruta, ms);
                crate::servidor::registrar(self.datos, &format!("escuchada en el móvil: {}", nombre(&ruta)));
            } else {
                self.memoria.sonando = Some((ruta.to_string(), ahora, req.get("c").unwrap_or("móvil").into()));
                self.u.sonando(self.b, &ruta, ms);
            }
        }
    }

    // ---------- cola: seguir donde se dejó ----------

    fn guardar_cola(&mut self, req: &Request) {
        let canciones: Vec<String> = req.all("id").filter_map(|i| self.ix.cancion(i)).map(|c| self.b.ruta(c).into_owned()).collect();
        let cola = Cola {
            actual: req.get("current").and_then(|i| self.ix.cancion(i)).map(|c| self.b.ruta(c).into_owned()).or_else(|| canciones.first().cloned()),
            canciones,
            posicion: req.get("position").and_then(|p| p.trim().parse::<i64>().ok()).unwrap_or(0).max(0),
            cambiada: win::ahora_utc(),
            por: req.get("c").unwrap_or("móvil").into(),
        };
        let _ = std::fs::write(self.datos.join("movil-cola.json"), cola.json()); // sin guardar: vale para esta sesión
        self.memoria.cola = Some(Some(cola));
    }

    /// Lo último que sonó, sea en una app (lo que guardó) o en el PC.
    fn cola(&mut self, raiz: &mut Nodo) {
        let datos = self.datos;
        let guardada = self.memoria.cola.get_or_insert_with(|| Cola::leer(&datos.join("movil-cola.json"))).clone();
        let b = self.b;
        if let Some(pc) = self.u.cola_pc().filter(|pc| guardada.as_ref().is_none_or(|g| pc.cambiada >= g.cambiada))
            && let Some(actual) = b.buscar(&pc.actual)
        {
            let q = raiz.hijo("playQueue");
            q.pon("current", self.ix.id_de(actual))
                .pon("position", (pc.posicion * 1000.0) as i64)
                .pon("username", self.usuario)
                .pon("changed", win::iso(pc.cambiada))
                .pon("changedBy", "Echoplex (PC)")
                .lista("entry");
            for c in std::iter::once(actual).chain(pc.siguientes.iter().filter_map(|r| b.buscar(r))) {
                let nodo = self.cancion("entry", c);
                q.add(nodo);
            }
            return;
        }
        let Some(g) = guardada else { return };
        let canciones: Vec<u32> = g.canciones.iter().filter_map(|r| b.buscar(r)).collect();
        if canciones.is_empty() {
            return;
        }
        let q = raiz.hijo("playQueue");
        q.pon("position", g.posicion).pon("username", self.usuario).pon("changed", win::iso(g.cambiada)).pon("changedBy", g.por).lista("entry");
        if let Some(c) = g.actual.and_then(|a| b.buscar(&a)) {
            q.pon("current", self.ix.id_de(c));
        }
        for c in canciones {
            let nodo = self.cancion("entry", c);
            q.add(nodo);
        }
    }

    /// Parecidas (la radio) a una canción, o a una al azar de un álbum, artista o carpeta.
    fn similares(&mut self, n: &mut Nodo, req: &Request) {
        let b = self.b;
        let id = req.get("id").unwrap_or("");
        let una = |v: Vec<u32>| (!v.is_empty()).then(|| v[win::al_azar(v.len())]);
        let semilla = self
            .ix
            .cancion(id)
            .or_else(|| self.ix.album(id).and_then(|a| una(self.ix.albumes[a as usize].canciones.clone())))
            .or_else(|| self.ix.artista(id).and_then(|a| una(self.canciones_de_albumes(&self.ix.artistas[a as usize].albumes).collect())))
            .or_else(|| {
                let dir = self.ix.carpeta(b, id)?;
                una((0..b.canciones()).filter(|&i| win::dentro(&b.ruta(i), &dir)).collect())
            });
        let Some(semilla) = semilla else { return };
        let parecidas = self.u.radio(b, &b.ruta(semilla), entero(req, "count", 50, 500));
        for c in parecidas.iter().filter_map(|r| b.buscar(r)) {
            let nodo = self.cancion("song", c);
            n.add(nodo);
        }
    }

    // ---------- letras ----------

    pub fn por_artista_y_titulo(&self, artista: Option<&str>, titulo: Option<&str>) -> Option<u32> {
        let titulo = titulo.filter(|t| !t.trim().is_empty())?;
        let (t, a) = (self.b.plegar(titulo), self.b.plegar(artista.unwrap_or("")));
        (0..self.b.canciones()).find(|&i| {
            let f = self.b.cancion(i);
            self.b.plegar(f.titulo_meta) == t && (a.is_empty() || self.b.plegar(f.artista).contains(&a))
        })
    }

    // ---------- buscar ----------

    /// Con la búsqueda que perdona. Sin texto (o «""») devuelve todo, por páginas: así sincronizan la biblioteca algunas apps.
    pub fn buscar(&mut self, req: &Request, id3: bool) -> Nodo {
        let b = self.b;
        let texto = req.get("query").unwrap_or("").trim().trim_matches('"').trim();
        let albumes = self.filtrados(req);
        let dentro: HashSet<u32> = albumes.iter().copied().collect();
        let artistas: Vec<u32> =
            (0..self.ix.artistas.len() as u32).filter(|&a| self.ix.artistas[a as usize].albumes.iter().any(|x| dentro.contains(x))).collect();
        let pagina = |que: &str| (entero(req, &format!("{que}Offset"), 0, i32::MAX), entero(req, &format!("{que}Count"), 20, 5000));
        let trozo = |v: &mut dyn Iterator<Item = u32>, (de, n): (usize, usize)| v.skip(de).take(n).collect::<Vec<u32>>();
        let (artistas, albumes, canciones) = if b.plegar(texto).is_empty() {
            (
                trozo(&mut artistas.into_iter(), pagina("artist")),
                trozo(&mut albumes.iter().copied(), pagina("album")),
                trozo(&mut self.canciones_de_albumes(&albumes), pagina("song")),
            )
        } else {
            let q = b.consulta(texto);
            let mejores = |v: &mut dyn Iterator<Item = u32>, puntos: &dyn Fn(u32) -> f64| {
                let mut p: Vec<(f64, u32)> = v.map(|i| (puntos(i), i)).filter(|x| x.0 > 0.0).collect();
                p.sort_by(|a, b| b.0.total_cmp(&a.0));
                p.into_iter().map(|x| x.1).collect::<Vec<_>>().into_iter()
            };
            let artistas = mejores(&mut artistas.into_iter(), &|a| q(&[(&b.plegar(&self.ix.artistas[a as usize].nombre), 3.0)]));
            let mut artistas = artistas;
            let buenos: Vec<u32> = mejores(&mut albumes.iter().copied(), &|a| {
                let x = &self.ix.albumes[a as usize];
                q(&[(&b.plegar(&x.nombre), 3.0), (&b.plegar(&x.artista), 2.0)])
            })
            .collect();
            // las canciones, de todos los álbumes (no solo de los que encajan), como en C#
            let mut canciones = mejores(&mut self.canciones_de_albumes(&albumes), &|c| {
                let f = b.cancion(c);
                q(&[(&b.plegar(f.titulo), 3.0), (&b.plegar(f.artista), 2.0), (&b.plegar(f.album), 1.5), (&b.plegar(f.genero), 1.0)])
            });
            (trozo(&mut artistas, pagina("artist")), trozo(&mut buenos.iter().copied(), pagina("album")), trozo(&mut canciones, pagina("song")))
        };
        let mut raiz = self.sobre.ok();
        let n = raiz.hijo(if id3 { "searchResult3" } else { "searchResult2" });
        n.lista("artist").lista("album").lista("song");
        for a in artistas {
            if id3 {
                n.add(self.artista(a));
            } else {
                let x = &self.ix.artistas[a as usize];
                n.item("artist").pon("id", texto_id("ar", x.id)).pon("name", &*x.nombre);
            }
        }
        for a in albumes {
            let nodo = if id3 { self.album("album", a) } else { self.album_carpeta(a) };
            n.add(nodo);
        }
        for c in canciones {
            let nodo = self.cancion("song", c);
            n.add(nodo);
        }
        raiz
    }

    // ---------- las llamadas ----------

    pub fn atender(&mut self, metodo: &str, req: &Request) -> Nodo {
        let b = self.b;
        let sobre = self.sobre;
        let mut raiz = sobre.ok();
        let no_existe = |que: &str| sobre.error(70, &format!("No existe ese {que}"));
        let inteligente = || sobre.error(50, "Es una playlist inteligente: se rellena sola");
        let id = req.get("id").unwrap_or("");
        match metodo {
            "ping" | "setrating" | "createbookmark" | "deletebookmark" => {}
            "getlicense" => _ = raiz.hijo("license").pon("valid", true),
            "getopensubsonicextensions" => {
                for nombre in ["formPost", "transcodeOffset", "songLyrics"] {
                    let e = raiz.item("openSubsonicExtensions");
                    e.pon("name", nombre).item("versions").texto = Some("1".into());
                }
            }
            "getmusicfolders" => {
                let l = raiz.hijo("musicFolders");
                l.lista("musicFolder");
                for (i, r) in self.ix.raices.iter().enumerate() {
                    l.item("musicFolder").pon("id", i + 1).pon("name", b.nombre_raiz(r).as_ref());
                }
            }
            "getuser" | "getusers" => {
                let u = if metodo == "getusers" { raiz.hijo("users").item("user") } else { raiz.hijo("user") };
                u.pon("username", self.usuario);
                for (k, v) in [
                    ("scrobblingEnabled", true), ("adminRole", false), ("settingsRole", false), ("downloadRole", true),
                    ("uploadRole", false), ("playlistRole", true), ("coverArtRole", true), ("commentRole", false),
                    ("podcastRole", false), ("streamRole", true), ("jukeboxRole", false), ("shareRole", false),
                    ("videoConversionRole", false),
                ] {
                    u.pon(k, v);
                }
                for i in 0..self.ix.raices.len() {
                    u.item("folder").texto = Some((i + 1).to_string());
                }
            }
            "getscanstatus" | "startscan" => _ = raiz.hijo("scanStatus").pon("scanning", false).pon("count", b.canciones()),

            // por etiquetas
            "getartists" => {
                let dentro: HashSet<u32> = self.filtrados(req).into_iter().collect();
                let n = raiz.hijo("artists");
                n.pon("ignoredArticles", ARTICULOS).lista("index");
                let cuantos = |a: u32| self.ix.artistas[a as usize].albumes.iter().filter(|x| dentro.contains(x)).count();
                let v = (0..self.ix.artistas.len() as u32).filter(|&a| cuantos(a) > 0).map(|a| (a, self.ix.artistas[a as usize].nombre.to_string()));
                for (letra, grupo) in por_letras(b, v) {
                    let i = n.item("index");
                    i.pon("name", letra);
                    for (a, _) in grupo {
                        i.add(self.artista(a)).pon("albumCount", cuantos(a));
                    }
                }
            }
            "getartist" => {
                let Some(a) = self.ix.artista(id) else { return no_existe("artista") };
                let mut n = self.artista(a);
                for al in self.ix.artistas[a as usize].albumes.clone() {
                    n.add(self.album("album", al));
                }
                raiz.unico(n);
            }
            "getalbum" => {
                let Some(a) = self.ix.album(id) else { return no_existe("álbum") };
                let mut n = self.album("album", a);
                for c in self.ix.albumes[a as usize].canciones.clone() {
                    n.add(self.cancion("song", c));
                }
                raiz.unico(n);
            }
            "getsong" => {
                let Some(c) = self.ix.cancion(id) else { return no_existe("canción") };
                raiz.unico(self.cancion("song", c));
            }
            "getalbumlist2" | "getalbumlist" => {
                let id3 = metodo == "getalbumlist2";
                let Some(albumes) = self.lista_albumes(req) else { return sobre.error(10, "Falta o no vale el tipo de lista (type)") };
                let l = raiz.hijo(if id3 { "albumList2" } else { "albumList" });
                l.lista("album");
                for a in albumes {
                    let nodo = if id3 { self.album("album", a) } else { self.album_carpeta(a) };
                    l.add(nodo);
                }
            }
            "getrandomsongs" => {
                let genero = req.get("genre").filter(|g| !g.is_empty());
                let (de, a) = (numero(req, "fromYear"), numero(req, "toYear"));
                let mut v: Vec<u32> = self
                    .canciones_de_albumes(&self.filtrados(req))
                    .filter(|&c| {
                        let f = b.cancion(c);
                        let ano = i64::from(f.ano);
                        genero.is_none_or(|g| genero_es(&f, g)) && de.is_none_or(|d| ano >= d) && a.is_none_or(|a| ano != 0 && ano <= a)
                    })
                    .collect();
                barajar(&mut v);
                let l = raiz.hijo("randomSongs");
                l.lista("song");
                for c in v.into_iter().take(entero(req, "size", 10, 500)) {
                    l.add(self.cancion("song", c));
                }
            }
            "getgenres" => {
                // nombre (del primero), canciones y álbumes
                let mut v: Vec<(&str, usize, HashSet<u32>)> = Vec::new();
                let mut de_clave: HashMap<String, usize> = HashMap::new();
                for i in 0..b.canciones() {
                    let g = b.cancion(i).genero;
                    if g.is_empty() {
                        continue;
                    }
                    let k = *de_clave.entry(win::clave(g.trim())).or_insert_with(|| {
                        v.push((g.trim(), 0, HashSet::new()));
                        v.len() - 1
                    });
                    v[k].1 += 1;
                    v[k].2.insert(self.ix.album_de(i));
                }
                win::por_natural(&mut v, |g| ancha(g.0));
                let l = raiz.hijo("genres");
                l.lista("genre");
                for (g, canciones, albumes) in v {
                    let n = l.item("genre");
                    n.texto = Some(g.into());
                    n.pon("songCount", canciones).pon("albumCount", albumes.len());
                }
            }
            "getsongsbygenre" => {
                let genero = req.get("genre").unwrap_or("");
                let l = raiz.hijo("songsByGenre");
                l.lista("song");
                let v = (0..b.canciones()).filter(|&i| genero_es(&b.cancion(i), genero));
                for c in v.skip(entero(req, "offset", 0, i32::MAX)).take(entero(req, "count", 10, 500)) {
                    l.add(self.cancion("song", c));
                }
            }
            "gettopsongs" => {
                let artista = req.get("artist").unwrap_or("");
                let l = raiz.hijo("topSongs");
                l.lista("song");
                let mut v: Vec<(i32, u32)> = (0..b.canciones())
                    .filter_map(|i| {
                        let f = b.cancion(i);
                        if !igual(f.de_artista, artista) && !igual(f.principal, artista) {
                            return None;
                        }
                        Some((self.u.escucha(&b.ruta(i)).map_or(0, |e| e.veces), i))
                    })
                    .filter(|x| x.0 > 0)
                    .collect();
                v.sort_by_key(|x| Reverse(x.0));
                for (_, c) in v.into_iter().take(entero(req, "count", 50, 500)) {
                    l.add(self.cancion("song", c));
                }
            }

            // por carpetas
            "getindexes" => {
                let n = raiz.hijo("indexes");
                n.pon("ignoredArticles", ARTICULOS).pon("lastModified", win::unix_ms(self.ix.hecho_utc));
                self.indices(n, req);
            }
            "getmusicdirectory" => {
                let Some(dir) = req.get("id").and_then(|i| self.ix.carpeta(b, i)) else { return no_existe("carpeta") };
                raiz.unico(self.carpeta(&dir));
            }

            // favoritas
            "getstarred2" | "getstarred" => {
                let l = raiz.hijo(if metodo == "getstarred2" { "starred2" } else { "starred" });
                l.lista("song").lista("album").lista("artist");
                let v: Vec<u32> = self.u.favoritas().filter_map(|r| b.buscar(r)).collect();
                for c in v {
                    l.add(self.cancion("song", c));
                }
            }
            "star" | "unstar" => {
                // favoritas de canciones; las estrellas de álbumes y artistas se aceptan sin más
                for c in req.all("id").filter_map(|i| self.ix.cancion(i)).collect::<Vec<_>>() {
                    self.u.poner_favorita(&b.ruta(c), metodo == "star");
                }
            }

            // playlists
            "getplaylists" => {
                let ids: Vec<String> = self.u.listas().map(|p| p.id.to_string()).collect();
                let l = raiz.hijo("playlists");
                l.lista("playlist");
                for p in ids {
                    if let Some(n) = self.lista(&p, false) {
                        l.add(n);
                    }
                }
            }
            "getplaylist" => {
                let Some(n) = self.lista_por_id(req.get("id")).and_then(|p| self.lista(&p.0, true)) else { return no_existe("playlist") };
                raiz.unico(n);
            }
            "createplaylist" => {
                let nuevas: Vec<String> = req.all("songId").filter_map(|i| self.ix.cancion(i)).map(|c| b.ruta(c).into_owned()).collect();
                let pedido = req.get("name").filter(|n| !n.is_empty());
                let p = if let Some(existente) = req.get("playlistId") {
                    let Some((p, sola)) = self.lista_por_id(Some(existente)) else { return sobre.error(0, "No existe esa playlist") };
                    if sola {
                        return inteligente();
                    }
                    let antes: Vec<String> = self.u.canciones_de(&p).map(String::from).collect();
                    self.u.poner_canciones(&p, &conservar_ausentes(&antes, nuevas, |r| b.buscar(r).is_some()));
                    if let Some(n) = pedido {
                        self.u.renombrar(&p, n);
                    }
                    p
                } else {
                    self.u.crear_lista(pedido.unwrap_or("Playlist nueva"), &nuevas)
                };
                if let Some(n) = self.lista(&p, true) {
                    raiz.unico(n);
                }
            }
            "updateplaylist" => {
                let Some((p, sola)) = self.lista_por_id(req.get("playlistId")) else { return no_existe("playlist") };
                if let Some(n) = req.get("name").filter(|n| !n.is_empty()) {
                    self.u.renombrar(&p, n);
                }
                if sola {
                    if req.all("songIdToAdd").next().is_some() || req.all("songIndexToRemove").next().is_some() {
                        return inteligente();
                    }
                    return raiz;
                }
                let quitar: HashSet<usize> = req.all("songIndexToRemove").filter_map(|x| x.trim().parse::<i32>().ok()).filter_map(|x| usize::try_from(x).ok()).collect();
                if !quitar.is_empty() {
                    // los índices cuentan solo las presentes (las que ve el móvil)
                    let mut i = 0;
                    let quedan: Vec<String> = self
                        .u
                        .canciones_de(&p)
                        .filter(|r| {
                            if b.buscar(r).is_none() {
                                return true;
                            }
                            i += 1;
                            !quitar.contains(&(i - 1))
                        })
                        .map(String::from)
                        .collect();
                    self.u.poner_canciones(&p, &quedan);
                }
                let mas: Vec<String> = req.all("songIdToAdd").filter_map(|i| self.ix.cancion(i)).map(|c| b.ruta(c).into_owned()).collect();
                if !mas.is_empty() {
                    self.u.anadir(&p, &mas);
                }
            }
            "deleteplaylist" => {
                let Some((p, _)) = self.lista_por_id(req.get("id")) else { return no_existe("playlist") };
                self.u.borrar(&p);
            }

            // escuchas
            "scrobble" => self.escuchado(req),
            "getnowplaying" => {
                let l = raiz.hijo("nowPlaying");
                l.lista("entry");
                let ahora = win::ahora_utc();
                if let Some((ruta, cuando, app)) = self.memoria.sonando.clone().filter(|s| ahora - s.1 < 9_000_000_000)
                    && let Some(c) = b.buscar(&ruta)
                {
                    let nodo = self.cancion("entry", c);
                    l.add(nodo).pon("username", self.usuario).pon("minutesAgo", (ahora - cuando) / 600_000_000).pon("playerId", 1).pon("playerName", app);
                }
            }

            "getplayqueue" => self.cola(&mut raiz),
            "saveplayqueue" => self.guardar_cola(req),

            // lo que Echoplex no tiene: vacío, para que las apps no se quejen
            "getartistinfo" => _ = raiz.hijo("artistInfo"),
            "getartistinfo2" => _ = raiz.hijo("artistInfo2"),
            "getalbuminfo" | "getalbuminfo2" => _ = raiz.hijo("albumInfo"),
            "getsimilarsongs" | "getsimilarsongs2" => {
                let n = raiz.hijo(if metodo == "getsimilarsongs" { "similarSongs" } else { "similarSongs2" });
                n.lista("song");
                self.similares(n, req);
            }
            "getpodcasts" => _ = raiz.hijo("podcasts").lista("channel"),
            "getnewestpodcasts" => _ = raiz.hijo("newestPodcasts").lista("episode"),
            "getinternetradiostations" => _ = raiz.hijo("internetRadioStations").lista("internetRadioStation"),
            "getbookmarks" => _ = raiz.hijo("bookmarks").lista("bookmark"),
            "getshares" => _ = raiz.hijo("shares").lista("share"),
            "getchatmessages" => _ = raiz.hijo("chatMessages").lista("chatMessage"),
            _ => {
                let c = req.get("c").unwrap_or("");
                crate::servidor::registrar(self.datos, &format!("{} {c} pidió «{metodo}», que Echoplex aún no sabe hacer", req.remote));
                return sobre.error(0, &format!("Echoplex aún no sabe hacer «{metodo}»"));
            }
        }
        raiz
    }
}

/// Las canciones que están justo en una carpeta: por disco, pista y nombre.
fn sueltas(b: &dyn Biblioteca, carpeta: &str) -> Vec<u32> {
    let mut v = b.canciones_en(carpeta).into_owned();
    win::por_natural(&mut v, |&i| ancha(nombre(&b.ruta(i))));
    v.sort_by_key(|&i| {
        let f = b.cancion(i);
        let ultimo = |n: u32| if n == 0 { u32::MAX } else { n };
        (ultimo(f.disco), ultimo(f.pista))
    });
    v
}

/// La primera canción de la carpeta en el orden de la biblioteca, sin recorrerla entera.
fn primera_de(b: &dyn Biblioteca, dir: &str) -> Option<u32> {
    let mut mejor: Option<(String, u32)> = None;
    let mut faltan = vec![dir.to_string()];
    while let Some(d) = faltan.pop() {
        match b.canciones_en(&d).first() {
            None => faltan.extend(b.hijas(&d).into_iter().map(Cow::into_owned)),
            Some(&c) if mejor.as_ref().is_none_or(|m| win::natural(&d, &m.0).is_lt()) => mejor = Some((d, c)),
            _ => {}
        }
    }
    mejor.map(|m| m.1)
}

/// Al reordenar o sustituir, las ausentes (que el móvil no puede mandar) se quedan donde estaban.
fn conservar_ausentes(antes: &[String], mut nuevas: Vec<String>, presente: impl Fn(&str) -> bool) -> Vec<String> {
    let hay: HashSet<String> = nuevas.iter().map(|r| win::clave(r)).collect();
    for (i, r) in antes.iter().enumerate() {
        if !presente(r) && !hay.contains(&win::clave(r)) {
            nuevas.insert(i.min(nuevas.len()), r.clone());
        }
    }
    nuevas
}

/// getLyrics (solo texto) y getLyricsBySongId (con tiempos).
pub fn letras(sobre: Sobre, cancion: Option<(&str, &str)>, versos: Option<Vec<Verso>>, por_id: bool) -> Nodo {
    let mut raiz = sobre.ok();
    let hay = cancion.zip(versos.filter(|v| !v.is_empty()));
    if !por_id {
        let n = raiz.hijo("lyrics");
        if let Some(((artista, titulo), v)) = hay {
            n.pon("artist", artista).pon("title", titulo);
            n.texto = Some(v.iter().map(|l| l.texto.as_str()).collect::<Vec<_>>().join("\n"));
        }
        return raiz;
    }
    let l = raiz.hijo("lyricsList");
    l.lista("structuredLyrics");
    if let Some(((artista, titulo), v)) = hay {
        let sinc = v.iter().any(|x| x.ms.is_some());
        let s = l.item("structuredLyrics");
        s.pon("displayArtist", artista).pon("displayTitle", titulo).pon("lang", "und").pon("offset", 0).pon("synced", sinc);
        for x in v {
            if sinc && x.ms.is_none() {
                continue;
            }
            let linea = s.item("line");
            if let Some(ms) = x.ms.filter(|_| sinc) {
                linea.pon("start", ms.max(0));
            }
            linea.texto = Some(x.texto);
        }
    }
    raiz
}
