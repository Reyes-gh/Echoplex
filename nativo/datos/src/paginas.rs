//! Lo que lleva cada página: qué canciones, en qué orden, en qué grupos y qué dice su cabecera. Los iconos los pone la interfaz
//! según la clase de página, el tipo de tarjeta o el nombre de la propiedad.

use crate::ajustes::Ajustes;
use crate::azar::AzarNet;
use crate::biblioteca::{Biblioteca, RUTA_TODA, TODA};
use crate::cancion::marca;
use crate::catalogo::{self, Album, Albumes, Grupitos, Grupo, agrupar, ano_de, clave_album, clave_album_de};
use crate::fechas::Fecha;
use crate::filtro::Filtro;
use crate::formato::{canciones as n_canciones, dia_corto, dia_largo, dia_mes_ano, dia_semana, duracion, hace, hoy_es, miles};
use crate::listas::Puestos;
use crate::rutas::nombre;
use crate::texto::{Grupos, Textos, iguales};
use crate::usuario::{DatosUsuario, Playlist};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

// ======================================================================
// Tarjetas
// ======================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tipo {
    Carpeta,
    Album,
    Artista,
    Playlist,
    Cancion,
    Favoritas,
    Toda,
    Historial,
    Recientes,
    Genero,
}

#[derive(Clone, Debug)]
pub struct Tarjeta {
    pub tipo: Tipo,
    /// Ruta de la carpeta o la canción, clave del álbum, nombre del artista o del género, id de la playlist.
    pub clave: String,
    pub titulo: String,
    pub subtitulo: String,
    /// De la que sale la portada.
    pub cancion: Option<u32>,
}

impl Tarjeta {
    fn nueva(tipo: Tipo, clave: &str, titulo: &str, subtitulo: String) -> Self {
        Self { tipo, clave: clave.to_owned(), titulo: titulo.to_owned(), subtitulo, cancion: None }
    }

    fn con(self, cancion: Option<&u32>) -> Self {
        Self { cancion: cancion.copied(), ..self }
    }

    pub fn carpeta(b: &Biblioteca, id: u32) -> Self {
        let c = b.carpeta(id);
        let n = n_canciones(c.total as usize);
        let sub = match b.hijas(id).len() {
            0 => n,
            1 => format!("1 carpeta · {n}"),
            k => format!("{k} carpetas · {n}"),
        };
        Self::nueva(Tipo::Carpeta, &b.ruta_carpeta(id), &b.nombre_visible(id), sub)
    }

    pub fn album(b: &Biblioteca, a: &Album, suyas: &[u32]) -> Self {
        Self::nueva(Tipo::Album, &clave_album(b, a), b.textos.ver(a.nombre), b.textos.ver(a.artista).to_owned()).con(suyas.first())
    }

    pub fn artista(b: &Biblioteca, g: &Grupo, suyas: &[u32]) -> Self {
        let n = b.textos.ver(g.nombre);
        let cuantas = if suyas.len() == 1 { "1 canción".into() } else { format!("{} canciones", suyas.len()) };
        Self::nueva(Tipo::Artista, n, n, cuantas).con(suyas.first())
    }

    /// Con la carátula de su álbum más grande.
    pub fn genero(b: &Biblioteca, g: &Grupo, suyas: &[u32]) -> Self {
        let n = b.textos.ver(g.nombre);
        let (ids, grupos) = por_album(b, suyas);
        let grande = grupos.iter().copied().reduce(|x, y| if y.1 > x.1 { y } else { x });
        Self::nueva(Tipo::Genero, n, n, n_canciones(suyas.len())).con(grande.and_then(|g| ids.get(g.0 as usize)))
    }

    pub fn playlist(p: &Playlist) -> Self {
        Self::nueva(Tipo::Playlist, &p.id, &p.nombre, p.cuantas())
    }

    pub fn cancion(b: &Biblioteca, id: u32) -> Self {
        Self::nueva(Tipo::Cancion, &b.ruta(id), b.titulo(id), b.artista(id).to_owned()).con(Some(&id))
    }

    fn favoritas(u: &DatosUsuario) -> Self {
        Self::nueva(Tipo::Favoritas, "favorites", "Favoritas", format!("{} canciones", u.favoritas().len()))
    }

    fn toda(b: &Biblioteca) -> Self {
        Self::nueva(Tipo::Toda, RUTA_TODA, "Toda tu música", format!("{} canciones", miles(b.len() as i64)))
    }
}

fn por_album(b: &Biblioteca, ids: &[u32]) -> (Vec<u32>, Vec<(u32, u32)>) {
    let mut g = Grupos::nuevos(&b.textos);
    agrupar(ids.iter().map(|i| {
        let c = b.cancion(*i);
        (*i, (b.carpeta(c.carpeta).de_album, g.de(c.album)))
    }))
}

/// Las que pasan el filtro de una galería, por su título y su subtítulo.
pub fn filtrar<'a>(n: usize, filtro: &str, textos: impl Fn(usize) -> [&'a str; 2]) -> Vec<u32> {
    let f = Filtro::nuevo(filtro);
    (0..n).filter(|i| f.vacio() || f.encaja(&textos(*i))).map(|i| i as u32).collect()
}

/// Explorar → Carpetas: las de primer nivel de cada carpeta de música, por nombre.
pub fn carpetas_de_primer_nivel(b: &Biblioteca) -> Vec<u32> {
    let v: Vec<u32> = b.presentes().iter().flat_map(|r| b.hijas(*r)).copied().collect();
    let p = Puestos::nuevos(v.iter().map(|c| b.carpeta(*c).nombre), &b.textos);
    let mut v = v;
    v.sort_by_key(|c| p.de(b.carpeta(*c).nombre));
    v
}

// ======================================================================
// Inicio
// ======================================================================

pub struct Inicio {
    pub saludo: &'static str,
    /// Luna en vez de sol.
    pub noche: bool,
    pub fecha: String,
    pub accesos: Vec<Tarjeta>,
    pub secciones: Vec<(&'static str, Vec<Tarjeta>)>,
}

pub fn inicio(b: &Biblioteca, u: &DatosUsuario, a: &Ajustes, albumes: &Albumes, ahora: Fecha) -> Inicio {
    let hora = ahora.partes().hora;
    let noche = !(6..21).contains(&hora);
    let mut s = Vec::new();
    // con «Mostrar solo locales», fuera lo que está entero en la nube (y cada sección se rellena con lo siguiente)
    let solo_local = a.only_local_folders;
    let nube = if solo_local { b.solo_en_la_nube() } else { Vec::new() };
    let en_nube = |c: u32| nube.get(c as usize).copied().unwrap_or(false);
    let aqui = |ids: &[u32]| ids.iter().any(|i| !b.cancion(*i).es(marca::NUBE));
    let hay_aqui = |t: &Tarjeta| match t.tipo {
        Tipo::Carpeta => b.buscar_carpeta(&t.clave).is_none_or(|c| !en_nube(c)),
        Tipo::Album => catalogo::album(b, &t.clave).is_none_or(|x| aqui(&x.1)),
        Tipo::Artista => aqui(&catalogo::canciones_de_artista(b, &t.clave)),
        _ => true,
    };
    let mut poner = |titulo, v: Vec<Tarjeta>| {
        if !v.is_empty() {
            s.push((titulo, v));
        }
    };
    let recientes = a.recent_contexts.iter().filter_map(|c| tarjeta_de_contexto(b, u, c)).filter(|t| !solo_local || hay_aqui(t));
    poner("Reproducido recientemente", recientes.take(12).collect());

    let mut top: Vec<_> = u.escuchas().filter(|e| e.1.veces > 0).collect();
    top.sort_by(|x, y| y.1.veces.cmp(&x.1.veces).then(y.1.segundos.total_cmp(&x.1.segundos)));
    let top = top.into_iter().filter_map(|e| b.buscar(e.0)).filter(|i| !solo_local || !b.cancion(*i).es(marca::NUBE));
    poner("Tus más escuchadas", top.take(12).map(|i| Tarjeta::cancion(b, i)).collect());
    poner("Tus playlists", u.playlists().iter().map(Tarjeta::playlist).collect());

    let alb: Vec<&Album> = albumes.items.iter().filter(|a| !solo_local || aqui(albumes.canciones(a))).collect();
    let tarjetas = |v: Vec<(i64, u32)>| v.iter().take(12).map(|x| Tarjeta::album(b, alb[x.1 as usize], albumes.canciones(alb[x.1 as usize]))).collect();
    let creado = |a: &Album| albumes.canciones(a).iter().map(|i| b.cancion(*i).creada).max().unwrap_or(0);
    poner("Añadido recientemente", tarjetas(primeros(alb.iter().map(|a| -creado(a)))));
    let p = ahora.partes();
    let mut azar = AzarNet::nuevo((ahora.dia_del_ano() as i32) + p.ano * 400);
    poner("Redescubre", tarjetas(primeros(alb.iter().map(|_| azar.siguiente() as i64))));

    let carpetas = b.presentes().iter().flat_map(|r| b.hijas(*r)).copied().filter(|c| !en_nube(*c));
    poner("Carpetas", carpetas.map(|c| Tarjeta::carpeta(b, c)).collect());
    Inicio {
        saludo: match hora {
            6..13 => "Buenos días",
            13..21 => "Buenas tardes",
            _ => "Buenas noches",
        },
        noche,
        fecha: hoy_es(ahora),
        accesos: vec![
            Tarjeta::favoritas(u),
            Tarjeta::toda(b),
            Tarjeta::nueva(Tipo::Historial, "history", "Historial", "Lo último que escuchaste".into()),
            Tarjeta::nueva(Tipo::Recientes, "recent", "Añadidas recientemente", "Novedades en tu carpeta".into()),
        ],
        secciones: s,
    }
}

/// Los doce de menor valor (y su sitio), en orden; si empatan, el que iba antes.
fn primeros(v: impl Iterator<Item = i64>) -> Vec<(i64, u32)> {
    let mut v: Vec<(i64, u32)> = v.enumerate().map(|(i, x)| (x, i as u32)).collect();
    if v.len() > 12 {
        v.select_nth_unstable(12);
        v.truncate(12);
    }
    v.sort_unstable();
    v
}

// ======================================================================
// Contextos: «folder:C:\…», «album:…», «artist:…», «favorites»…
// ======================================================================

fn partir(id: &str) -> (&str, &str) {
    id.split_once(':').unwrap_or((id, ""))
}

fn tarjeta_de_contexto(b: &Biblioteca, u: &DatosUsuario, id: &str) -> Option<Tarjeta> {
    let (tipo, clave) = partir(id);
    match tipo {
        "folder" => b.buscar_carpeta(clave).map(|c| if c == TODA { Tarjeta::toda(b) } else { Tarjeta::carpeta(b, c) }),
        "playlist" => u.playlist(clave).map(Tarjeta::playlist),
        "album" => catalogo::album(b, clave).map(|(a, v)| Tarjeta::album(b, &a, &v)),
        "artist" => {
            let v = catalogo::canciones_de_artista(b, clave);
            v.first().map(|c| Tarjeta::nueva(Tipo::Artista, clave, clave, "Artista".into()).con(Some(c)))
        }
        "favorites" => Some(Tarjeta::favoritas(u)),
        _ => None,
    }
}

/// Las canciones de un contexto, en el orden en que suenan. (Una playlist inteligente se refresca antes, con
/// [`crate::listas::refrescar`].)
pub fn canciones_de_contexto(b: &Biblioteca, u: &DatosUsuario, a: &Ajustes, id: &str) -> Option<Vec<u32>> {
    let (tipo, clave) = partir(id);
    Some(match tipo {
        "folder" => canciones_de_carpeta(b, a, b.buscar_carpeta(clave)?),
        "playlist" => b.resolver(u.canciones_de(u.playlist(clave)?)),
        "album" => catalogo::album(b, clave)?.1,
        "artist" => catalogo::canciones_de_artista(b, clave),
        "genre" => canciones_de_genero(b, clave),
        "favorites" => b.resolver(u.favoritas()),
        "history" => u.historial().take(500).filter_map(|h| b.buscar(h.0)).collect(),
        "recent" => anadidas(b),
        _ => return None,
    })
}

pub fn nombre_de_contexto(b: &Biblioteca, u: &DatosUsuario, id: &str) -> String {
    let (tipo, clave) = partir(id);
    match tipo {
        "folder" => b.buscar_carpeta(clave).map_or_else(|| nombre(clave).to_owned(), |c| b.nombre_visible(c)),
        "playlist" => u.playlist(clave).map_or("Playlist", |p| &p.nombre).to_owned(),
        "album" => catalogo::album(b, clave).map_or("Álbum", |a| b.textos.ver(a.0.nombre)).to_owned(),
        "artist" | "genre" => clave.to_owned(),
        "favorites" => "Favoritas".into(),
        "history" => "Historial".into(),
        "recent" => "Añadidas recientemente".into(),
        _ => "Cola".into(),
    }
}

/// Lo que sonaba al cerrar: contexto, canciones y cuál de ellas. Si ya no está en su contexto, su carpeta.
pub fn ultima_sesion(b: &Biblioteca, u: &DatosUsuario, a: &Ajustes) -> Option<(String, Vec<u32>, usize)> {
    let c = b.buscar(a.last_song.as_deref()?)?;
    let en = |v: &[u32]| v.iter().position(|i| *i == c);
    if let Some(ctx) = &a.last_context
        && let Some(v) = canciones_de_contexto(b, u, a, ctx)
        && let Some(i) = en(&v)
    {
        return Some((ctx.clone(), v, i));
    }
    let dir = b.cancion(c).carpeta;
    let v = b.canciones_bajo(dir);
    let i = en(&v)?;
    Some((format!("folder:{}", b.ruta_carpeta(dir)), v, i))
}

/// Lo que se ve y suena de una carpeta: con «Solo favoritas», solo sus favoritas. Toda tu música va siempre entera.
fn canciones_de_carpeta(b: &Biblioteca, a: &Ajustes, id: u32) -> Vec<u32> {
    let mut v = b.canciones_bajo(id);
    if a.folder_favorites_only && id != TODA {
        v.retain(|i| b.cancion(*i).es(marca::FAVORITA));
    }
    v
}

/// Las 300 que llegaron más tarde.
fn anadidas(b: &Biblioteca) -> Vec<u32> {
    let mut v: Vec<u32> = (0..b.len() as u32).collect();
    let k = |i: &u32| (Reverse(b.cancion(*i).creada), *i);
    if v.len() > 300 {
        v.select_nth_unstable_by_key(300, k);
        v.truncate(300);
    }
    v.sort_unstable_by_key(k);
    v
}

/// Un género, por álbumes (cada uno en su orden de discos y pistas).
fn canciones_de_genero(b: &Biblioteca, genero: &str) -> Vec<u32> {
    let suyas = catalogo::canciones_de_genero(b, genero);
    let (ids, mut grupos) = por_album(b, &suyas);
    let una = |g: &(u32, u32)| b.cancion(ids[g.0 as usize]);
    let p = Puestos::nuevos(grupos.iter().flat_map(|g| [una(g).de_artista, una(g).album]), &b.textos);
    grupos.sort_by_key(|g| (p.de(una(g).de_artista), una(g).ano, p.de(una(g).album)));
    let mut v = Vec::with_capacity(suyas.len());
    for g in grupos {
        let Some((_, todas)) = catalogo::album_de(b, ids[g.0 as usize]) else { continue };
        v.extend(todas.into_iter().filter(|i| iguales(b.genero(*i), genero)));
    }
    v
}

// ======================================================================
// Páginas de canciones
// ======================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clase {
    Carpeta,
    Playlist,
    Favoritas,
    Historial,
    Recientes,
    Artista,
    Album,
    Busqueda,
    Genero,
    Salud,
}

pub struct Pagina {
    /// Su contexto de reproducción.
    pub id: String,
    pub clase: Clase,
    pub titulo: String,
    /// «Carpetas / Rock / Disco».
    pub migas: String,
    pub descripcion: Option<String>,
    pub canciones: Vec<u32>,
    /// La columna de más (cuándo se escuchó o se añadió): su nombre y lo de cada canción.
    pub extra: Option<(&'static str, Vec<String>)>,
    /// Lo propio de la cabecera; el resto lo pone [`Pagina::propiedades`].
    pub propias: Vec<(&'static str, String)>,
    /// Dividida por carpetas mientras no haya un orden puesto.
    pub por_carpeta: bool,
    /// Título de cada grupo: el del álbum (artistas y géneros) o el de la carpeta.
    pub grupos_de_album: bool,
    /// La carpeta de la página.
    pub carpeta: Option<u32>,
    /// La carpeta cuya carátula lleva la cabecera, y a la que se le puede poner una a mano.
    pub portada: Option<u32>,
    /// Enseña nombres de archivo.
    pub nombres: bool,
    pub solo_favoritas: bool,
}

impl Pagina {
    fn nueva(id: String, clase: Clase, titulo: &str, migas: String, canciones: Vec<u32>) -> Self {
        Self {
            id, clase, titulo: titulo.to_owned(), migas, descripcion: None, canciones, extra: None, propias: Vec::new(), por_carpeta: false,
            grupos_de_album: false, carpeta: None, portada: None, nombres: false, solo_favoritas: false,
        }
    }

    pub fn carpeta(b: &Biblioteca, a: &Ajustes, id: u32) -> Self {
        let (toda, raiz) = (id == TODA, b.es_raiz(id));
        let v = canciones_de_carpeta(b, a, id);
        let c = b.carpeta(id);
        let ruta = b.ruta_carpeta(id);
        let mut propias = vec![
            ("Tipo", if toda { "Biblioteca" } else if raiz { "Carpeta de música" } else { "Carpeta" }.to_owned()),
            ("Ubicación", if toda { format!("{} carpetas de música", b.presentes().len()) } else if raiz { ruta.clone() } else { b.ruta_visible(id) }),
        ];
        let hijas = !b.hijas(id).is_empty();
        if hijas {
            propias.push(("Discos", v.iter().map(|i| b.cancion(*i).carpeta).collect::<HashSet<_>>().len().to_string()));
        }
        Self {
            descripcion: (raiz && c.en_linea && !c.conectada).then(|| {
                "Desconectada: sus canciones no se ven ni suenan y no se le pide nada a la nube. Pulsa el mundo para conectarla.".into()
            }),
            propias,
            por_carpeta: hijas,
            carpeta: Some(id),
            portada: (!toda).then_some(id),
            nombres: !toda && a.usa_nombres(&ruta),
            solo_favoritas: !toda && a.folder_favorites_only,
            ..Self::nueva(
                format!("folder:{ruta}"), Clase::Carpeta, &b.nombre_visible(id),
                if toda { "Carpetas".into() } else { format!("Carpetas / {}", b.ruta_visible(id)) }, v,
            )
        }
    }

    pub fn playlist(b: &Biblioteca, u: &DatosUsuario, p: &Playlist) -> Self {
        let mut propias = vec![("Tipo", "Playlist".to_owned()), ("Creada", dia_largo(p.creada))];
        if let Some(r) = &p.reglas {
            propias.push(("Reglas", r.describir()));
        }
        let v = b.resolver(u.canciones_de(p));
        Self { propias, ..Self::nueva(p.contexto(), Clase::Playlist, &p.nombre, format!("Playlists / {}", p.nombre), v) }
    }

    pub fn favoritas(b: &Biblioteca, u: &DatosUsuario) -> Self {
        Self {
            descripcion: Some("Las canciones que has marcado con el corazón.".into()),
            propias: vec![("Tipo", "Colección".into())],
            ..Self::nueva("favorites".into(), Clase::Favoritas, "Favoritas", "Favoritas".into(), b.resolver(u.favoritas()))
        }
    }

    pub fn historial(b: &Biblioteca, u: &DatosUsuario, ahora: Fecha) -> Self {
        let (v, extra) = u.historial().take(500).filter_map(|h| Some((b.buscar(h.0)?, hace(h.1, ahora)))).unzip();
        Self {
            descripcion: Some("Lo último que has escuchado (cuenta a partir de 30 segundos).".into()),
            extra: Some(("Escuchada", extra)),
            propias: vec![("Tipo", "Historial".into())],
            ..Self::nueva("history".into(), Clase::Historial, "Historial", "Historial".into(), v)
        }
    }

    pub fn recientes(b: &Biblioteca) -> Self {
        let v = anadidas(b);
        Self {
            descripcion: Some("Las 300 canciones que llegaron más tarde a tu carpeta de música.".into()),
            extra: Some(("Añadida", v.iter().map(|i| dia_mes_ano(Fecha::de_utc(b.cancion(*i).creada))).collect())),
            propias: vec![("Tipo", "Colección".into())],
            ..Self::nueva("recent".into(), Clase::Recientes, "Añadidas recientemente", "Añadidas recientemente".into(), v)
        }
    }

    /// Su discografía de la más antigua a la más nueva (los discos sin año, al final), cada disco en su orden.
    pub fn artista(b: &Biblioteca, nombre: &str) -> Self {
        let suyas = catalogo::canciones_de_artista(b, nombre);
        let mias: HashSet<u32> = suyas.iter().copied().collect();
        let (ids, grupos) = por_album(b, &suyas);
        let mut discos: Vec<(Vec<u32>, u32)> = grupos
            .into_iter()
            .filter_map(|g| {
                let v: Vec<u32> = catalogo::album_de(b, ids[g.0 as usize])?.1.into_iter().filter(|i| mias.contains(i)).collect();
                let ano = ano_de(b, &v);
                (!v.is_empty()).then_some((v, ano))
            })
            .collect();
        let album = |d: &(Vec<u32>, u32)| b.cancion(d.0[0]).album;
        let p = Puestos::nuevos(discos.iter().map(album), &b.textos);
        discos.sort_by_key(|d| (if d.1 == 0 { u32::MAX } else { d.1 }, p.de(album(d))));
        let mut propias = vec![("Tipo", "Artista".to_owned()), ("Álbumes", discos.len().to_string())];
        let anos = || discos.iter().map(|d| d.1).filter(|a| *a > 0);
        if let (Some(x), Some(y)) = (anos().min(), anos().max()) {
            propias.push(("Años", if x == y { x.to_string() } else { format!("{x} – {y}") }));
        }
        let v: Vec<u32> = discos.into_iter().flat_map(|d| d.0).collect();
        let mut g = Grupos::nuevos(&b.textos);
        let con = v.iter().map(|i| (*i, b.cancion(*i).genero)).filter(|x| x.1 != 0);
        let (ids, mut grupos) = agrupar(con.map(|(i, t)| (i, g.de(t))));
        grupos.sort_by_key(|g| Reverse(g.1));
        let generos: Vec<&str> = grupos.iter().take(3).map(|g| b.genero(ids[g.0 as usize])).collect();
        if !generos.is_empty() {
            propias.push(("Géneros", generos.join(", ")));
        }
        Self {
            propias, por_carpeta: true, grupos_de_album: true,
            ..Self::nueva(format!("artist:{nombre}"), Clase::Artista, nombre, format!("Artistas / {nombre}"), v)
        }
    }

    /// `None` si ya no existe. Si le han cambiado el nombre (o acaba de leerse), vale la clave de una de sus canciones:
    /// [`clave_album_de`].
    pub fn album(b: &Biblioteca, clave: &str) -> Option<Self> {
        let (a, v) = catalogo::album(b, clave)?;
        let n = b.textos.ver(a.nombre);
        Some(Self {
            propias: vec![
                ("Tipo", "Álbum".into()),
                ("Artista", b.textos.ver(a.artista).to_owned()),
                ("Carpeta", b.ruta_visible(a.carpeta)),
            ],
            portada: Some(a.carpeta),
            ..Self::nueva(format!("album:{clave}"), Clase::Album, n, format!("Álbumes / {n}"), v)
        })
    }

    pub fn genero(b: &Biblioteca, nombre: &str) -> Self {
        let v = canciones_de_genero(b, nombre);
        let mut g = Grupos::nuevos(&b.textos);
        let artistas: HashSet<u32> = v.iter().map(|i| g.de(b.cancion(*i).de_artista)).collect();
        Self {
            propias: vec![
                ("Tipo", "Género".into()),
                ("Artistas", artistas.len().to_string()),
                ("Álbumes", por_album(b, &v).1.len().to_string()),
            ],
            por_carpeta: true,
            grupos_de_album: true,
            ..Self::nueva(format!("genre:{nombre}"), Clase::Genero, nombre, format!("Géneros / {nombre}"), v)
        }
    }

    /// Todas las canciones encontradas en una búsqueda.
    pub fn busqueda(consulta: &str, canciones: Vec<u32>) -> Self {
        let q = consulta.trim();
        Self {
            propias: vec![("Tipo", "Resultados de búsqueda".into())],
            ..Self::nueva(format!("search:{q}"), Clase::Busqueda, &format!("«{q}»"), "Buscar / Canciones".into(), canciones)
        }
    }

    /// Las canciones de un problema de la revisión.
    pub fn salud(b: &Biblioteca, p: &crate::salud::Problema) -> Self {
        Self {
            extra: (!p.copias.is_empty()).then(|| ("Repetida", p.copias.iter().map(|n| format!("{n} copias")).collect())),
            propias: vec![("Qué pasa", p.explicacion.to_owned())],
            por_carpeta: p.por_carpeta,
            ..Self::nueva(format!("health:{}", p.clave), Clase::Salud, p.titulo, format!("Salud de la biblioteca / {}", p.titulo), p.en_orden(b))
        }
    }

    /// Lo que se dice cuando no hay canciones.
    pub fn vacia(&self) -> &'static str {
        match self.clase {
            Clase::Carpeta if self.solo_favoritas => {
                "No hay favoritas en esta carpeta ni en sus subcarpetas. Apaga «Solo favoritas» para ver todas sus canciones."
            }
            Clase::Playlist => "Esta playlist está vacía. Haz clic derecho en cualquier canción → Añadir a playlist.",
            Clase::Favoritas => "Aún no tienes favoritas. Pulsa el corazón de una canción para guardarla aquí.",
            Clase::Historial => "Todavía no has escuchado nada.",
            _ => "No hay canciones.",
        }
    }

    /// Las propiedades de la cabecera, con las que cambian al ir leyendo etiquetas.
    pub fn propiedades(&self, b: &Biblioteca) -> Vec<(&'static str, String)> {
        let n = self.canciones.len();
        let mut p = self.propias.clone();
        p.push(("Canciones", n_canciones(n)));
        let (mut ms, mut sin, mut nube, mut linea) = (0u64, 0, 0, 0);
        for c in self.canciones.iter().map(|i| b.cancion(*i)) {
            ms += c.ms as u64;
            sin += (c.ms == 0) as usize;
            if c.es(marca::NUBE) {
                nube += 1;
            } else if c.es(marca::EN_LINEA) {
                linea += 1;
            }
        }
        if ms > 0 {
            let s = ms / 1000;
            let d = if s >= 3600 { format!("{} h {} min", s / 3600, s / 60 % 60) } else { format!("{} min {} s", s / 60, s % 60) };
            p.push(("Duración", if sin > 0 { format!("más de {d}") } else { d }));
        }
        if n > 0 && self.clase != Clase::Historial {
            let aqui = n - nube - linea;
            p.push(("Disponibilidad", if linea == n {
                "En línea: suena desde la nube, sin descargarse".into()
            } else if nube == 0 && linea == 0 {
                "Todo en este dispositivo".into()
            } else if aqui == 0 && linea == 0 {
                "Todo en OneDrive (se descarga al reproducir)".into()
            } else {
                let partes = [(aqui, "en el dispositivo"), (nube, "en OneDrive"), (linea, "en línea")];
                partes.iter().filter(|x| x.0 > 0).map(|(k, t)| format!("{} {t}", miles(*k as i64))).collect::<Vec<_>>().join(" · ")
            }));
        }
        p
    }
}

// ======================================================================
// Filtrar, ordenar y agrupar una lista
// ======================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Columna {
    Titulo,
    Artista,
    Album,
    Duracion,
    Formato,
    Bpm,
    /// La columna de más: el orden que trae la lista.
    Extra,
}

/// Qué filas se ven y en qué orden: posiciones en `ids`. Sin orden, el que trae.
pub fn arreglar(b: &Biblioteca, ids: &[u32], filtro: &str, orden: Option<(Columna, bool)>) -> Vec<u32> {
    let f = Filtro::nuevo(filtro);
    let mut v: Vec<u32> = (0..ids.len() as u32).collect();
    if !f.vacio() {
        v.retain(|i| f.encaja(&[b.titulo(ids[*i as usize]), b.artista(ids[*i as usize]), b.album(ids[*i as usize])]));
    }
    let Some((columna, al_reves)) = orden else { return v };
    let por = |i: u32| ids[i as usize];
    // el valor de cada una, en número: los textos, por su puesto en el orden del Explorador
    let textos = |v: &[u32], texto: &dyn Fn(u32) -> String| {
        let mut t = Textos::nuevos(v.len());
        let k: Vec<u32> = v.iter().map(|i| t.poner(&texto(por(*i)))).collect();
        let p = Puestos::nuevos(k.iter().copied(), &t);
        k.into_iter().map(|x| p.de(x)).collect::<Vec<_>>()
    };
    let suyos = |v: &[u32], texto: &dyn Fn(u32) -> u32| {
        let p = Puestos::nuevos(v.iter().map(|i| texto(por(*i))), &b.textos);
        v.iter().map(|i| p.de(texto(por(*i)))).collect::<Vec<_>>()
    };
    let k: Vec<u32> = match columna {
        Columna::Titulo => textos(&v, &|c| b.titulo(c).to_owned()),
        Columna::Formato => textos(&v, &|c| b.formato(c)),
        Columna::Artista => suyos(&v, &|c| b.cancion(c).artista),
        Columna::Album => suyos(&v, &|c| b.cancion(c).album),
        Columna::Duracion => v.iter().map(|i| b.cancion(por(*i)).ms).collect(),
        Columna::Bpm => v.iter().map(|i| b.cancion(por(*i)).bpm()).collect(),
        Columna::Extra => v.clone(),
    };
    let mut o: Vec<(u32, u32)> = k.into_iter().zip(v).collect();
    // al revés, los empates siguen en su orden
    if al_reves { o.sort_by_key(|x| Reverse(x.0)) } else { o.sort_by_key(|x| x.0) }
    o.into_iter().map(|x| x.1).collect()
}

/// Cabecera de un disco o subcarpeta en mitad de la lista.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cabecera {
    /// La fila (de las que se ven) delante de la que va.
    pub fila: u32,
    pub carpeta: u32,
    /// «Álbum · 1999», «Carpeta · Rock».
    pub encima: String,
    pub titulo: String,
    pub subtitulo: String,
}

/// Los grupos de una página sin orden puesto. `filas`: lo que da [`arreglar`]. El número que se enseña en cada fila empieza de nuevo
/// en cada grupo.
pub fn cabeceras(b: &Biblioteca, p: &Pagina, filas: &[u32]) -> Vec<Cabecera> {
    if !p.por_carpeta {
        return Vec::new();
    }
    let (ids, grupos) = agrupar(p.canciones.iter().map(|i| (*i, b.cancion(*i).carpeta)));
    let de: HashMap<u32, (u32, u32)> = grupos.into_iter().map(|g| (b.cancion(ids[g.0 as usize]).carpeta, g)).collect();
    let mut v: Vec<Cabecera> = Vec::new();
    let mut dir = None;
    for (n, i) in filas.iter().enumerate() {
        let d = b.cancion(p.canciones[*i as usize]).carpeta;
        if dir == Some(d) {
            continue;
        }
        dir = Some(d);
        let g = de.get(&d).copied().unwrap_or((0, 0));
        let suyas = &ids[g.0 as usize..(g.0 + g.1) as usize];
        let (encima, titulo) = if p.grupos_de_album {
            let ano = ano_de(b, suyas);
            (if ano > 0 { format!("Álbum · {ano}") } else { "Álbum".into() }, suyas.first().map_or("", |i| b.album(*i)).to_owned())
        } else {
            (encima_de(b, p.carpeta, d), b.nombre_carpeta(d).to_owned())
        };
        let ms: u64 = suyas.iter().map(|i| b.cancion(*i).ms as u64).sum();
        let n_suyas = if suyas.len() == 1 { "1 canción".into() } else { format!("{} canciones", suyas.len()) };
        let s = ms / 1000;
        let subtitulo = match s {
            _ if ms == 0 => n_suyas,
            3600.. => format!("{n_suyas} · {} h {} min", s / 3600, s / 60 % 60),
            _ => format!("{n_suyas} · {} min", s / 60),
        };
        v.push(Cabecera { fila: n as u32, carpeta: d, encima, titulo, subtitulo });
    }
    v
}

/// El camino desde la carpeta de la página hasta un grupo suyo.
fn encima_de(b: &Biblioteca, pagina: Option<u32>, d: u32) -> String {
    if pagina == Some(d) {
        return "Canciones sueltas".into();
    }
    let Some(tope) = pagina else { return "Carpeta".into() };
    let mut partes = Vec::new();
    let mut x = b.carpeta(d).padre;
    while x != tope && x != TODA && (x as usize) < b.carpetas.len() {
        partes.push(b.nombre_visible(x));
        x = b.carpeta(x).padre;
    }
    partes.reverse();
    if partes.is_empty() { "Carpeta".into() } else { format!("Carpeta · {}", partes.join(" / ")) }
}

// ======================================================================
// Tu resumen
// ======================================================================

#[derive(Clone, Debug)]
pub struct Puesto {
    pub titulo: String,
    pub subtitulo: String,
    /// «12 reproducciones».
    pub veces: String,
    pub cancion: Option<u32>,
    /// El nombre del artista o la carpeta.
    pub clave: Option<String>,
}

pub struct Resumen {
    pub tiempo: String,
    pub ultimo_mes: String,
    pub reproducciones: String,
    pub distintas: String,
    pub canciones: Vec<Puesto>,
    pub artistas: Vec<Puesto>,
    pub carpetas: Vec<Puesto>,
    /// Los últimos 14 días: «lu», la altura de su barra (2 a 120) y «lunes 5 ene: 34 min».
    pub dias: Vec<(String, f64, String)>,
}

pub fn resumen(b: &Biblioteca, u: &DatosUsuario, ahora: Fecha) -> Resumen {
    let veces = |n: i64| if n == 1 { "1 reproducción".to_owned() } else { format!("{n} reproducciones") };
    let oidas: Vec<(u32, i64, f64)> =
        u.escuchas().filter(|e| e.1.veces > 0).filter_map(|e| Some((b.buscar(e.0)?, e.1.veces as i64, e.1.segundos))).collect();
    let mut top = oidas.clone();
    top.sort_by(|x, y| y.1.cmp(&x.1).then(y.2.total_cmp(&x.2)));
    let canciones = top.iter().take(10).map(|x| Puesto {
        titulo: b.titulo(x.0).to_owned(), subtitulo: b.artista(x.0).to_owned(), veces: veces(x.1), cancion: Some(x.0), clave: None,
    });

    // por artista y por carpeta de primer nivel, sumando
    let sumar = |de: &mut dyn FnMut(u32) -> Option<u32>| {
        let mut sitio: HashMap<u32, usize> = HashMap::new();
        let mut v: Vec<(u32, i64, f64)> = Vec::new();
        for (c, n, s) in &oidas {
            let Some(k) = de(*c) else { continue };
            let i = *sitio.entry(k).or_insert(v.len());
            if i == v.len() {
                v.push((*c, 0, 0.0));
            }
            v[i].1 += n;
            v[i].2 += s;
        }
        v.sort_by_key(|x| Reverse(x.1));
        v.truncate(10);
        v
    };
    let mut g = Grupos::nuevos(&b.textos);
    let artistas = sumar(&mut |c| Some(g.de(b.cancion(c).principal))).into_iter().map(|(c, n, s)| {
        let a = b.textos.ver(b.cancion(c).principal).to_owned();
        Puesto { titulo: a.clone(), subtitulo: duracion(s), veces: veces(n), cancion: None, clave: Some(a) }
    });
    let carpetas = sumar(&mut |c| b.primer_nivel(c)).into_iter().filter_map(|(c, n, _)| {
        let d = b.primer_nivel(c)?;
        Some(Puesto {
            titulo: b.nombre_carpeta(d).to_owned(), subtitulo: "Carpeta".into(), veces: veces(n), cancion: None, clave: Some(b.ruta_carpeta(d)),
        })
    });
    let hoy = ahora.dia();
    let dias: Vec<(Fecha, f64)> = (0..14)
        .map(|i| {
            let d = hoy.mas_dias(i - 13);
            let k = d.clave_dia();
            (d, u.dias().iter().find(|x| x.0 == k).map_or(0.0, |x| x.1) / 60.0)
        })
        .collect();
    let max = dias.iter().map(|d| d.1).fold(1.0, f64::max);
    Resumen {
        tiempo: duracion(u.escuchas().map(|e| e.1.segundos).sum()),
        ultimo_mes: duracion(u.segundos_de(30)),
        reproducciones: miles(u.escuchas().map(|e| e.1.veces as i64).sum()),
        distintas: miles(oidas.len() as i64),
        canciones: canciones.collect(),
        artistas: artistas.collect(),
        carpetas: carpetas.collect(),
        dias: dias
            .into_iter()
            .map(|(d, m)| {
                (dia_semana(d).chars().take(2).collect(), (m / max * 120.0).max(2.0), format!("{}: {} min", dia_corto(d), m.round_ties_even()))
            })
            .collect(),
    }
}

/// Lo que se enseña de cada artista, álbum o género en Explorar, sin hacer todas las tarjetas: `que` es su posición.
pub fn tarjeta_de<'a>(b: &'a Biblioteca, l: &'a Grupitos, que: usize) -> Option<(&'a str, &'a [u32])> {
    l.items.get(que).map(|g| (b.textos.ver(g.nombre), l.canciones(g)))
}

/// El álbum al que lleva una tarjeta. Su clave lleva el nombre, que cambia al leer las etiquetas: si ya no existe, el de su canción.
pub fn album_de_tarjeta(b: &Biblioteca, t: &Tarjeta) -> String {
    match t.cancion {
        Some(c) if catalogo::album(b, &t.clave).is_none() => clave_album_de(b, c),
        _ => t.clave.clone(),
    }
}
