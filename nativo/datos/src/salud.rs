//! Revisa la biblioteca: canciones repetidas, álbumes sin carátula, etiquetas que faltan, archivos que no se pueden leer y carpetas
//! vacías. Solo mira: no cambia, mueve ni borra nada, y no baja nada de la nube.

use crate::biblioteca::Biblioteca;
use crate::cancion::{Cancion, marca};
use crate::en_linea::EnLinea;
use crate::formato::miles;
use crate::portadas::Portadas;
use crate::rutas::{del_disco, unir};
use crate::texto::{ordinal, plegar};
use std::collections::HashMap;

/// Un tipo de problema y las canciones que lo tienen.
#[derive(Debug, Clone)]
pub struct Problema {
    pub clave: &'static str,
    pub titulo: &'static str,
    pub explicacion: &'static str,
    pub canciones: Vec<u32>,
    /// En las repetidas, de cuántas copias es cada una (si no, vacío).
    pub copias: Vec<u32>,
    pub cuantos: usize,
    pub unidad: &'static str,
    pub por_carpeta: bool,
}

impl Problema {
    pub fn cuenta(&self) -> String {
        if self.cuantos == 0 { "Todo bien".into() } else { format!("{} {}", miles(self.cuantos as i64), self.unidad) }
    }

    /// Como se enseñan: las que van por carpeta, ordenadas por ella, disco, pista y archivo.
    pub fn en_orden(&self, b: &Biblioteca) -> Vec<u32> {
        let mut v = self.canciones.clone();
        if self.por_carpeta {
            v.sort_by_cached_key(|i| {
                let c = b.cancion(*i);
                (crate::texto::clave(&b.ruta_carpeta(c.carpeta)), c.disco, c.pista, crate::texto::clave(b.textos.ver(c.archivo)))
            });
        }
        v
    }
}

#[derive(Debug, Default)]
pub struct Informe {
    pub problemas: Vec<Problema>,
    /// Rutas de las carpetas sin ningún archivo dentro, tampoco en sus subcarpetas (solo la de más arriba).
    pub vacias: Vec<String>,
    /// Canciones que aún no tienen las etiquetas leídas: no se han revisado.
    pub sin_leer: usize,
}

/// `avance`: el texto de por dónde va; si da `false`, se deja (y sale `None`).
pub fn revisar(b: &Biblioteca, portadas: &Portadas, linea: &dyn EnLinea, avance: &mut dyn FnMut(Option<&str>) -> bool) -> Option<Informe> {
    let mut problemas = Vec::new();

    // --- repetidas: mismo artista y título (sin acentos ni signos) y casi la misma duración
    let mut plegados: HashMap<u32, u32> = HashMap::new();
    let mut textos: Vec<String> = Vec::new();
    let mut por_texto: HashMap<String, u32> = HashMap::new();
    let mut plegado = |t: u32| {
        *plegados.entry(t).or_insert_with(|| {
            let p = plegar(b.textos.ver(t));
            *por_texto.entry(p).or_insert_with_key(|p| {
                textos.push(p.clone());
                textos.len() as u32 - 1
            })
        })
    };
    let con = b.canciones.iter().enumerate().filter(|(_, c)| c.artista != 0 && c.titulo != 0);
    let (ids, grupos) = crate::catalogo::agrupar(con.map(|(i, c)| (i as u32, (plegado(c.principal), plegado(c.titulo)))));
    let mut grupos: Vec<_> = grupos.into_iter().filter(|g| g.1 > 1).filter_map(|g| ids.get(g.0 as usize..(g.0 + g.1) as usize)).collect();
    let mut clave_de = |i: &u32| {
        let c = b.cancion(*i);
        (plegado(c.principal), plegado(c.titulo))
    };
    let claves: Vec<_> = grupos.iter().map(|g| g.first().map_or((0, 0), &mut clave_de)).collect();
    let mut orden: Vec<usize> = (0..grupos.len()).collect();
    let ver = |k: (u32, u32)| format!("{}\n{}", textos[k.0 as usize], textos[k.1 as usize]);
    orden.sort_by(|x, y| ordinal(&ver(claves[*x]), &ver(claves[*y])));
    grupos = orden.into_iter().map(|i| grupos[i]).collect();
    let (mut canciones, mut copias, mut cuantos) = (Vec::new(), Vec::new(), 0);
    for g in grupos {
        // dentro del grupo, por duración: una versión en directo de 7 minutos no es la misma que la de 4
        let mut g = g.to_vec();
        g.sort_by_key(|i| b.cancion(*i).ms);
        for t in g.chunk_by(|x, y| {
            let (x, y) = (b.cancion(*x).ms, b.cancion(*y).ms);
            // las que no se sabe cuánto duran, solo entre ellas
            y == 0 || x != 0 && y - x <= 3000
        }) {
            if t.len() > 1 {
                cuantos += 1;
                canciones.extend_from_slice(t);
                copias.extend(t.iter().map(|_| t.len() as u32));
            }
        }
    }
    let cancion = |n: usize| if n == 1 { "canción" } else { "canciones" };
    problemas.push(Problema {
        clave: "duplicates",
        titulo: "Canciones repetidas",
        explicacion: "El mismo artista y título con casi la misma duración, en más de un archivo. A veces es a propósito (un recopilatorio, una edición especial).",
        canciones, copias, cuantos,
        unidad: cancion(cuantos),
        por_carpeta: false,
    });
    if !avance(None) {
        return None;
    }

    // --- archivos que no se pudieron leer y etiquetas que faltan (solo las ya leídas con la versión actual)
    let sin_leer = b.canciones.iter().filter(|c| !c.es(marca::ACTUAL)).count();
    let mut falta = |clave, titulo, explicacion, si: &dyn Fn(&Cancion) -> bool| {
        let v: Vec<u32> = b.canciones.iter().enumerate().filter(|(_, c)| c.es(marca::ACTUAL) && si(c)).map(|(i, _)| i as u32).collect();
        let n = v.len();
        let unidad = if clave == "unreadable" { if n == 1 { "archivo" } else { "archivos" } } else { cancion(n) };
        problemas.push(Problema { clave, titulo, explicacion, canciones: v, copias: Vec::new(), cuantos: n, unidad, por_carpeta: true });
    };
    let bien = |c: &Cancion| !c.es(marca::ILEGIBLE);
    falta("unreadable", "Archivos que no se pueden leer",
        "Echoplex no entiende su formato o están dañados: puede que no suenen. Prueba a abrirlos con otro programa.",
        &|c| c.es(marca::ILEGIBLE));
    falta("notags", "Sin título o sin artista",
        "Les falta el título o el artista en las etiquetas: Echoplex los saca del nombre del archivo y de la carpeta.",
        &|c| bien(c) && c.es(marca::SIN_TITULO | marca::SIN_ARTISTA));
    falta("noalbum", "Sin álbum", "No dicen de qué disco son: se agrupan por el nombre de su carpeta.", &|c| bien(c) && c.es(marca::SIN_ALBUM));
    falta("notrack", "Sin número de pista", "Son de un álbum pero no dicen su posición: el disco se ordena por el nombre del archivo.",
        &|c| bien(c) && c.es(marca::SIN_PISTA) && !c.es(marca::SIN_ALBUM));
    falta("noyear", "Sin año", "No salen ordenadas por años en la página de su artista.", &|c| bien(c) && c.ano == 0);
    falta("nogenre", "Sin género", "No salen en Explorar → Géneros.", &|c| bien(c) && c.genero == 0);
    if !avance(None) {
        return None;
    }

    // --- álbumes sin carátula (ni imagen en la carpeta ni incrustada); solo las del PC ya descargadas
    let mut dirs: Vec<u32> = Vec::new();
    let mut vista = vec![false; b.carpetas.len()];
    for c in b.canciones.iter().filter(|c| !c.es(marca::EN_LINEA)) {
        if vista.get_mut(c.carpeta as usize).is_some_and(|v| !std::mem::replace(v, true)) {
            dirs.push(c.carpeta);
        }
    }
    let mut sin = Vec::new();
    let mut cuantas = 0;
    for (i, &d) in dirs.iter().enumerate() {
        let sigue = if (i + 1) % 25 == 0 {
            avance(Some(&format!("Revisando carátulas: {} de {} carpetas…", miles(i as i64 + 1), miles(dirs.len() as i64))))
        } else {
            avance(None)
        };
        if !sigue {
            return None;
        }
        let del_album = b.carpeta(d).de_album;
        if portadas.archivo(&b.ruta_carpeta(d), linea).is_some()
            || del_album != d && portadas.archivo(&b.ruta_carpeta(del_album), linea).is_some()
        {
            continue;
        }
        let suyas = b.canciones_de(d);
        // todas en la nube: abrir una la descargaría
        let Some(&una) = suyas.iter().find(|i| !b.cancion(**i).es(marca::NUBE)) else { continue };
        let camino = b.camino(una);
        let dentro = std::fs::File::open(&camino).and_then(|mut f| crate::etiquetas::imagen(&mut f, &camino.to_string_lossy()));
        if !matches!(dentro, Ok(p) if p.as_ref().is_none_or(|p| p.is_empty())) {
            continue;
        }
        cuantas += 1;
        let mut v = suyas.to_vec();
        v.sort_by_key(|i| (b.cancion(*i).disco, b.cancion(*i).pista));
        sin.extend(v);
    }
    problemas.push(Problema {
        clave: "nocover",
        titulo: "Álbumes sin carátula",
        explicacion: "Ni imagen en la carpeta ni carátula dentro de los archivos. Puedes ponerle una con el clic derecho en la portada de la carpeta.",
        canciones: sin,
        copias: Vec::new(),
        cuantos: cuantas,
        unidad: if cuantas == 1 { "carpeta" } else { "carpetas" },
        por_carpeta: true,
    });

    // --- carpetas vacías
    if !avance(Some("Buscando carpetas vacías…")) {
        return None;
    }
    let mut vacias = Vec::new();
    for r in b.raices.iter().filter(|r| !linea.es(r) && del_disco(r).is_dir()) {
        vacia(r, &mut vacias, avance)?;
    }
    Some(Informe { problemas, vacias, sin_leer })
}

/// Si la carpeta no tiene ningún archivo, tampoco en sus subcarpetas (la apunta quien pregunta, o la de encima si también está
/// vacía). Si no, apunta sus subcarpetas vacías de más arriba. `None` si se ha pedido dejarlo.
fn vacia(dir: &str, fuera: &mut Vec<String>, avance: &mut dyn FnMut(Option<&str>) -> bool) -> Option<bool> {
    if !avance(None) {
        return None;
    }
    let Some(l) = crate::escaneo::Listado::abrir(&del_disco(dir)) else { return Some(false) };
    let (mut archivos, mut todas) = (false, true);
    let mut dentro = Vec::new();
    let mut subs = Vec::new();
    for x in l.filter(|x| x.atributos & 0x4 == 0) {
        if x.atributos & 0x10 == 0 {
            archivos = true;
        } else if x.atributos & 0x400 != 0 {
            todas = false; // enlaces: no se siguen
        } else {
            subs.push(unir(dir, &x.nombre.to_string_lossy()));
        }
    }
    for s in subs {
        if vacia(&s, &mut dentro, avance)? { dentro.push(s) } else { todas = false }
    }
    if !archivos && todas {
        return Some(true);
    }
    fuera.append(&mut dentro);
    Some(false)
}
