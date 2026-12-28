//! Las páginas: listas de canciones, galerías, Inicio, la búsqueda, el resumen y la revisión de la biblioteca.
use crate::app::{App, app};
use crate::modelos::*;
use datos::Biblioteca;
use datos::biblioteca::RUTA_TODA;
use datos::fechas::Fecha;
use datos::formato::miles;
use datos::paginas::{self as dp, Clase, Columna, Pagina, Tarjeta};
use datos::salud::Informe;
use motor::arbol::{Lista, Modelo, V};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Con qué se vuelve a hacer una página.
#[derive(Clone, PartialEq, Debug)]
pub enum Destino {
    Inicio,
    Buscar,
    Contexto(String),
    Artistas,
    Albumes,
    Generos,
    Carpetas,
    Resumen,
    Salud,
    /// Todas las canciones de una búsqueda.
    Encontradas(String),
    /// Un problema de la revisión, por su clave.
    Problema(&'static str),
}

pub struct Pag {
    yo: Weak<Pag>,
    pub destino: Destino,
    pub titulo: String,
    pub glifo: &'static str,
    pub migas: String,
    pub cuerpo: Cuerpo,
    pub filtro: RefCell<String>,
    /// Con qué biblioteca se hizo.
    pub vuelta: u32,
    /// Por dónde iba al irse.
    pub bajada: Cell<f64>,
}

pub enum Cuerpo {
    Canciones(Box<Canciones>),
    Galeria(Galeria),
    Inicio(Vec<(&'static str, V)>),
    Buscar(Buscar),
    Resumen(Vec<(&'static str, V)>),
    Salud(RefCell<Option<Informe>>, RefCell<String>),
}

pub struct Canciones {
    pub p: Pagina,
    pub orden: Cell<Option<(Columna, bool)>>,
    /// Las que se ven, en su orden.
    pub visibles: RefCell<Vec<u32>>,
    items: RefCell<V>,
    props: RefCell<V>,
    cabeza: V,
    arriba: Cell<bool>,
}
pub struct Galeria {
    fichas: Vec<V>,
    textos: Vec<[String; 2]>,
    filas: RefCell<V>,
    cabeza: V,
    cuantas: usize,
}
#[derive(Default)]
pub struct Buscar {
    pub texto: RefCell<String>,
    sale: RefCell<Vec<(&'static str, V)>>,
    /// Las canciones que se enseñan.
    pub vistas: RefCell<Vec<u32>>,
}

/// La cabecera de una lista o de una galería.
struct Cabeza(&'static str, Weak<Pag>);
impl Modelo for Cabeza {
    fn tipo(&self) -> &str {
        self.0
    }
    fn dame(&self, p: &str) -> V {
        if p == "Page" { self.1.upgrade().map_or(V::Nada, |p| V::Modelo(p)) } else { V::Nada }
    }
}

const GRUPO: u32 = 1 << 31;
/// Cabecera, títulos de grupo y canciones.
struct Filas {
    cabeza: V,
    ids: Vec<u32>,
    extras: Vec<Rc<str>>,
    /// Vacío si no hay grupos. Con ellos: qué hay en cada fila y qué número lleva.
    items: Vec<(u32, u32)>,
    grupos: Vec<V>,
    hechas: Hechas<Fila>,
}
impl Lista for Filas {
    fn cuantos(&self) -> usize {
        1 + if self.items.is_empty() { self.ids.len() } else { self.items.len() }
    }
    fn clase(&self, i: usize) -> u32 {
        match i {
            0 => 0,
            _ if self.items.get(i - 1).is_some_and(|x| x.0 & GRUPO != 0) => 2,
            _ => 1,
        }
    }
    fn elemento(&self, i: usize) -> V {
        if i == 0 {
            return self.cabeza.clone();
        }
        let (k, numero) = self.items.get(i - 1).copied().unwrap_or((i as u32 - 1, i as u32));
        if k & GRUPO != 0 {
            return self.grupos[(k & !GRUPO) as usize].clone();
        }
        V::Modelo(self.hechas.dame(i, || Fila { cancion: Rc::new(Cancion(self.ids[k as usize])), indice: k, numero, extra: self.extras.get(k as usize).cloned() }))
    }
}

/// El título de un disco o de una subcarpeta en mitad de la lista.
struct Grupo {
    c: dp::Cabecera,
    ruta: String,
    pagina: Weak<Pag>,
}
impl Modelo for Grupo {
    fn tipo(&self) -> &str {
        "GroupHeader"
    }
    fn dame(&self, p: &str) -> V {
        match p {
            "Kicker" => t(&self.c.encima),
            "Title" => t(&self.c.titulo),
            "Subtitle" => t(&self.c.subtitulo),
            "Cover" => app().tapa('f', 160, &self.ruta),
            "Page" => self.pagina.upgrade().map_or(V::Nada, |p| V::Modelo(p)),
            "Carpeta" => num(self.c.carpeta),
            "Contexto" => t(format!("folder:{}", self.ruta)),
            _ => V::Nada,
        }
    }
}

struct Tarjetas {
    cabeza: V,
    fichas: Vec<V>,
    columnas: usize,
    hechas: Hechas<Lst>,
}
impl Lista for Tarjetas {
    fn cuantos(&self) -> usize {
        1 + self.fichas.len().div_ceil(self.columnas)
    }
    fn clase(&self, i: usize) -> u32 {
        (i > 0) as u32
    }
    fn elemento(&self, i: usize) -> V {
        if i == 0 {
            return self.cabeza.clone();
        }
        let de = (i - 1) * self.columnas;
        V::Lista(self.hechas.dame(i, || Lst(self.fichas[de..(de + self.columnas).min(self.fichas.len())].to_vec())))
    }
}

/// Una fila de tarjetas de Inicio: solo las que caben.
struct Seccion {
    titulo: &'static str,
    fichas: Vec<V>,
    ve: RefCell<(usize, V)>,
}
impl Modelo for Seccion {
    fn tipo(&self) -> &str {
        "HomeSection"
    }
    fn dame(&self, p: &str) -> V {
        match p {
            "Title" => t(self.titulo),
            "Visible" => {
                let n = app().ancho_inicio.get().min(self.fichas.len());
                let mut v = self.ve.borrow_mut();
                if v.0 != n || matches!(v.1, V::Nada) {
                    *v = (n, lista(self.fichas[..n].to_vec()));
                }
                v.1.clone()
            }
            _ => V::Nada,
        }
    }
}

fn icono(etiqueta: &str, p: &Pagina, valor: &str) -> &'static str {
    match etiqueta {
        "Tipo" => glifo_de_clase(p.clase, p.carpeta),
        "Ubicación" | "Carpeta" => "\u{E838}",
        "Discos" | "Álbumes" => "\u{E93C}",
        "Creada" | "Años" => "\u{E787}",
        "Reglas" => "\u{E945}",
        "Géneros" | "Canciones" => "\u{E8D6}",
        "Artista" | "Artistas" => "\u{E77B}",
        "Duración" => "\u{E823}",
        "Disponibilidad" => if valor == "Todo en este dispositivo" { "\u{E8F7}" } else { "\u{E753}" },
        _ => "\u{E946}",
    }
}
fn glifo_de_clase(c: Clase, carpeta: Option<u32>) -> &'static str {
    match c {
        Clase::Carpeta => if carpeta.is_none_or(|c| c == datos::biblioteca::TODA) { "\u{E8D6}" } else { "\u{E8B7}" },
        Clase::Playlist => "\u{E90B}",
        Clase::Favoritas => "\u{EB52}",
        Clase::Historial => "\u{E81C}",
        Clase::Recientes => "\u{E710}",
        Clase::Artista => "\u{E77B}",
        Clase::Album => "\u{E93C}",
        Clase::Busqueda => "\u{E721}",
        Clase::Genero => "\u{E8D6}",
        Clase::Salud => "\u{E9D2}",
    }
}

fn fichas(v: Vec<Tarjeta>) -> Vec<V> {
    v.into_iter().map(ficha).collect()
}

impl Pag {
    /// La página de ese destino, si existe.
    pub fn hace(a: &App, d: Destino) -> Option<Rc<Pag>> {
        let b = a.nucleo.biblioteca();
        let b = &*b;
        let nueva = |titulo: &str, glifo: &'static str, migas: &str, cuerpo: &dyn Fn(Weak<Pag>) -> Cuerpo| {
            Rc::new_cyclic(|yo| Pag {
                yo: yo.clone(), destino: d.clone(), titulo: titulo.into(), glifo, migas: migas.into(), cuerpo: cuerpo(yo.clone()), filtro: Default::default(), vuelta: a.vuelta.get(), bajada: Cell::new(0.0),
            })
        };
        let galeria = |titulo: &str, glifo, v: Vec<Tarjeta>| {
            let textos: Vec<_> = v.iter().map(|t| [t.titulo.clone(), t.subtitulo.clone()]).collect();
            let f = fichas(v);
            let p = nueva(titulo, glifo, titulo, &|yo| Cuerpo::Galeria(Galeria { cuantas: f.len(), fichas: f.clone(), textos: textos.clone(), filas: RefCell::new(V::Nada), cabeza: V::Modelo(Rc::new(Cabeza("GalleryHeader", yo))) }));
            p.rehace();
            Some(p)
        };
        let canciones = |p: Pagina| {
            let (titulo, migas) = (p.titulo.clone(), p.migas.clone());
            let glifo = match &d {
                Destino::Contexto(c) if c.starts_with("folder:") => p.carpeta.filter(|c| *c != datos::biblioteca::TODA && !b.es_raiz(*c)).map_or("\u{E8D6}", |_| "\u{E8B7}"),
                _ => glifo_de_clase(p.clase, p.carpeta),
            };
            let p = RefCell::new(Some(p));
            let x = nueva(&titulo, glifo, &migas, &|yo| {
                Cuerpo::Canciones(Box::new(Canciones { p: p.take().unwrap(), orden: Cell::new(None), visibles: Default::default(), items: RefCell::new(V::Nada), props: RefCell::new(V::Nada), cabeza: V::Modelo(Rc::new(Cabeza("ListHeader", yo))), arriba: Cell::new(false) }))
            });
            x.rehace();
            x.cuenta(b);
            Some(x)
        };
        match &d {
            Destino::Inicio => {
                let ajustes = a.ajustes.borrow();
                let i = a.con_usuario(|u| dp::inicio(b, u, &ajustes, &datos::catalogo::albumes(b), Fecha::ahora()));
                let letras = i.saludo.chars().enumerate().map(|(k, c)| dato("GreetChar", vec![("Ch", t(c.to_string())), ("Index", num(k as u32))])).collect();
                let v = vec![
                    ("DateText", t(&i.fecha)), ("GreetingGlyph", t(if i.noche { "\u{E708}" } else { "\u{E706}" })), ("IsNight", i.noche.into()), ("GreetingChars", lista(letras)), ("QuickLinks", lista(fichas(i.accesos))),
                    ("Sections", lista(i.secciones.into_iter().map(|(titulo, v)| V::Modelo(Rc::new(Seccion { titulo, fichas: fichas(v), ve: RefCell::new((0, V::Nada)) }))).collect())),
                ];
                Some(nueva("Inicio", "\u{E80F}", "Inicio", &|_| Cuerpo::Inicio(v.clone())))
            }
            Destino::Buscar => Some(nueva("Buscar", "\u{E721}", "Buscar", &|_| Cuerpo::Buscar(Buscar::default()))),
            Destino::Artistas => { let l = datos::catalogo::artistas(b); galeria("Artistas", "\u{E77B}", l.items.iter().map(|g| Tarjeta::artista(b, g, l.canciones(g))).collect()) }
            Destino::Generos => { let l = datos::catalogo::generos(b); galeria("Géneros", "\u{E8D6}", l.items.iter().map(|g| Tarjeta::genero(b, g, l.canciones(g))).collect()) }
            Destino::Albumes => { let l = datos::catalogo::albumes(b); galeria("Álbumes", "\u{E93C}", l.items.iter().map(|g| Tarjeta::album(b, g, l.canciones(g))).collect()) }
            Destino::Carpetas => galeria("Carpetas", "\u{E8B7}", dp::carpetas_de_primer_nivel(b).into_iter().map(|c| Tarjeta::carpeta(b, c)).collect()),
            Destino::Resumen => {
                let r = a.con_usuario(|u| dp::resumen(b, u, Fecha::ahora()));
                let puestos = |v: Vec<dp::Puesto>, de: &str| lista(v.into_iter().enumerate().map(|(i, x)| dato("RankItem", vec![("Rank", t((i + 1).to_string())), ("Title", t(&x.titulo)), ("Subtitle", t(&x.subtitulo)), ("Value", t(&x.veces)), ("N", x.cancion.map_or(V::Nada, num)), ("Contexto", x.clave.map_or(V::Nada, |c| t(format!("{de}:{c}"))))])).collect());
                let hay = !r.canciones.is_empty();
                let v = vec![
                    ("TotalTime", t(&r.tiempo)), ("MonthTime", t(&r.ultimo_mes)), ("PlayCount", t(&r.reproducciones)), ("DistinctSongs", t(&r.distintas)), ("HasData", hay.into()),
                    ("Days", lista(r.dias.iter().map(|(e, h, x)| dato("BarItem", vec![("Label", t(e)), ("Height", num(*h)), ("Tip", t(x))])).collect())),
                    ("TopSongs", puestos(r.canciones, "")), ("TopArtists", puestos(r.artistas, "artist")), ("TopFolders", puestos(r.carpetas, "folder")),
                ];
                Some(nueva("Tu resumen", "\u{E9D2}", "Tu resumen", &|_| Cuerpo::Resumen(v.clone())))
            }
            Destino::Salud => Some(nueva("Salud de la biblioteca", "\u{E95E}", "Resumen / Salud de la biblioteca", &|_| Cuerpo::Salud(RefCell::new(None), RefCell::new("Revisando la biblioteca…".into())))),
            Destino::Encontradas(q) => canciones(Pagina::busqueda(q, a.encuentra(b, q).canciones)),
            Destino::Problema(k) => {
                let v = a.atras.borrow();
                let de = |p: &Rc<Pag>| match &p.cuerpo { Cuerpo::Salud(i, _) => i.borrow().as_ref().and_then(|i| i.problemas.iter().find(|x| x.clave == *k)).map(|x| Pagina::salud(b, x)), _ => None };
                canciones(a.pagina.borrow().as_ref().and_then(de).or_else(|| v.iter().rev().find_map(de))?)
            }
            Destino::Contexto(c) => {
                let (que, clave) = c.split_once(':').unwrap_or((c, ""));
                canciones(match que {
                    "folder" => Pagina::carpeta(b, &a.ajustes.borrow(), if clave == RUTA_TODA { datos::biblioteca::TODA } else { b.buscar_carpeta(clave)? }),
                    "album" => Pagina::album(b, clave)?,
                    "artist" => Pagina::artista(b, clave),
                    "genre" => Pagina::genero(b, clave),
                    "playlist" => a.con_usuario(|u| u.playlist(clave).map(|p| Pagina::playlist(b, u, p)))?,
                    "favorites" => a.con_usuario(|u| Pagina::favoritas(b, u)),
                    "history" => a.con_usuario(|u| Pagina::historial(b, u, Fecha::ahora())),
                    "recent" => Pagina::recientes(b),
                    _ => return None,
                })
            }
        }
    }

    /// La cuenta de la cabecera (canciones, duración…): cambia al llegar etiquetas.
    pub fn cuenta(&self, b: &Biblioteca) {
        if let Cuerpo::Canciones(c) = &self.cuerpo {
            *c.props.borrow_mut() = lista(c.p.propiedades(b).into_iter().map(|(k, v)| propiedad(icono(k, &c.p, &v), k, &v)).collect());
        }
    }

    /// Vuelve a filtrar, ordenar y agrupar.
    pub fn rehace(&self) {
        let filtro = self.filtro.borrow();
        match &self.cuerpo {
            Cuerpo::Canciones(c) => app().con_biblioteca(|b| {
                let orden = c.orden.get();
                let puestos = dp::arreglar(b, &c.p.canciones, &filtro, orden);
                let ids: Vec<u32> = puestos.iter().map(|i| c.p.canciones[*i as usize]).collect();
                let extras = c.p.extra.as_ref().map_or(vec![], |e| puestos.iter().map(|i| e.1.get(*i as usize).map_or("".into(), |x| x.as_str().into())).collect());
                let (mut items, mut grupos) = (vec![], vec![]);
                if orden.is_none() {
                    let cab = dp::cabeceras(b, &c.p, &puestos);
                    if !cab.is_empty() {
                        items.reserve(ids.len() + cab.len());
                        let mut sig = cab.iter().peekable();
                        let mut n = 0;
                        for i in 0..ids.len() as u32 {
                            while let Some(g) = sig.next_if(|g| g.fila == i) {
                                items.push((GRUPO | grupos.len() as u32, 0));
                                grupos.push(V::Modelo(Rc::new(Grupo { c: g.clone(), ruta: b.ruta_carpeta(g.carpeta), pagina: self.yo.clone() })));
                                n = 0;
                            }
                            n += 1;
                            items.push((i, n));
                        }
                    }
                }
                c.arriba.set(!c.p.canciones.is_empty() && !matches!(items.first(), Some(x) if x.0 & GRUPO != 0));
                *c.items.borrow_mut() = V::Lista(Rc::new(Filas { cabeza: c.cabeza.clone(), ids: ids.clone(), extras, items, grupos, hechas: Hechas::nuevas() }));
                *c.visibles.borrow_mut() = ids;
            }),
            Cuerpo::Galeria(g) => {
                let v = if filtro.trim().is_empty() { g.fichas.clone() } else { dp::filtrar(g.fichas.len(), &filtro, |i| [&g.textos[i][0], &g.textos[i][1]]).into_iter().map(|i| g.fichas[i as usize].clone()).collect() };
                *g.filas.borrow_mut() = V::Lista(Rc::new(Tarjetas { cabeza: g.cabeza.clone(), fichas: v, columnas: app().columnas.get(), hechas: Hechas::nuevas() }));
            }
            _ => {}
        }
    }

    pub fn ordena(&self, por: Option<Columna>) {
        let Cuerpo::Canciones(c) = &self.cuerpo else { return };
        c.orden.set(match (por, c.orden.get()) {
            (None, _) => None,
            (Some(k), Some((q, bajando))) if q == k => if bajando { None } else { Some((k, true)) },
            (Some(k), _) => Some((k, false)),
        });
        self.rehace();
    }
    /// Lo que se había puesto en la de antes.
    pub fn como(&self, antes: &Pag) {
        *self.filtro.borrow_mut() = antes.filtro.borrow().clone();
        if let (Cuerpo::Canciones(a), Cuerpo::Canciones(c)) = (&antes.cuerpo, &self.cuerpo) {
            c.orden.set(a.orden.get());
        }
        if let (Cuerpo::Buscar(_), Cuerpo::Buscar(a)) = (&self.cuerpo, &antes.cuerpo) {
            let q = a.texto.borrow().clone();
            self.busca(&q);
        }
        self.bajada.set(antes.bajada.get());
        self.rehace();
    }

    pub fn busca(&self, q: &str) {
        let Cuerpo::Buscar(s) = &self.cuerpo else { return };
        *s.texto.borrow_mut() = q.into();
        let a = app();
        let mut v = vec![];
        s.vistas.borrow_mut().clear();
        if !q.trim().is_empty() {
            let b = a.nucleo.biblioteca();
            let e = a.encuentra(&b, q);
            let total = e.canciones.len();
            let vistas: Vec<u32> = e.canciones.iter().take(30).copied().collect();
            v.push(("Songs", lista_o_nada(vistas.iter().enumerate().map(|(i, n)| fila(*n, i as u32)).collect())));
            *s.vistas.borrow_mut() = vistas;
            v.push(("TotalSongs", t(miles(total as i64))));
            let art = datos::catalogo::artistas(&b);
            v.push(("Artists", lista_o_nada(e.artistas.iter().map(|i| { let g = &art.items[*i as usize]; ficha(Tarjeta::artista(&b, g, art.canciones(g))) }).collect())));
            let alb = datos::catalogo::albumes(&b);
            v.push(("Albums", lista_o_nada(e.albumes.iter().map(|i| { let g = &alb.items[*i as usize]; ficha(Tarjeta::album(&b, g, alb.canciones(g))) }).collect())));
            v.push(("Folders", lista_o_nada(e.carpetas.iter().map(|c| ficha(Tarjeta::carpeta(&b, *c))).collect())));
            v.push(("Playlists", lista_o_nada(a.con_usuario(|u| e.playlists.iter().map(|i| ficha(Tarjeta::playlist(&u.playlists()[*i as usize]))).collect()))));
            let nada = total == 0 && v.iter().all(|x| x.0 == "TotalSongs" || x.1.vacio());
            v.push(("NoResults", nada.into()));
        }
        *s.sale.borrow_mut() = v;
    }
}

impl App {
    pub fn encuentra(&self, b: &Biblioteca, q: &str) -> datos::busqueda::Encontrado {
        let mut s = self.busca.borrow_mut();
        if s.as_ref().is_none_or(|x| x.version != b.version()) {
            *s = Some(datos::busqueda::Buscador::nuevo(b));
        }
        let (alb, art) = (datos::catalogo::albumes(b), datos::catalogo::artistas(b));
        self.con_usuario(|u| {
            let p: Vec<&str> = u.playlists().iter().map(|p| p.nombre.as_str()).collect();
            s.as_ref().unwrap().buscar(b, &alb, &art, &p, &datos::busqueda::Consulta::nueva(q), &|| true).unwrap_or_default()
        })
    }
}

impl Modelo for Pag {
    fn tipo(&self) -> &str {
        match &self.cuerpo {
            Cuerpo::Canciones(_) => "SongListPage",
            Cuerpo::Galeria(_) => "GalleryPage",
            Cuerpo::Inicio(_) => "HomePage",
            Cuerpo::Buscar(_) => "SearchPage",
            Cuerpo::Resumen(_) => "StatsPage",
            Cuerpo::Salud(..) => "HealthPage",
        }
    }
    fn dame(&self, p: &str) -> V {
        let a = app();
        match p {
            "Title" => return t(&self.titulo),
            "Glyph" => return t(self.glifo),
            "Breadcrumb" => return t(&self.migas),
            "Filter" => return t(&*self.filtro.borrow()),
            "HasFilter" => return matches!(self.cuerpo, Cuerpo::Canciones(_) | Cuerpo::Galeria(_)).into(),
            _ => {}
        }
        let suelto = |v: &[(&'static str, V)]| v.iter().find(|x| x.0 == p).map_or(V::Nada, |x| x.1.clone());
        match &self.cuerpo {
            Cuerpo::Canciones(c) => {
                let g = &c.p;
                let suena = || a.est.borrow().sonando && a.est.borrow().contexto == g.id;
                let flecha = |k: Columna| t(match c.orden.get() { Some((q, b)) if q == k => if b { " ↓" } else { " ↑" }, _ => "" });
                let en_linea = || g.carpeta.filter(|c| *c != datos::biblioteca::TODA).and_then(|c| a.con_biblioteca(|b| (b.es_raiz(c) && b.carpeta(c).en_linea).then(|| b.carpeta(c).conectada)));
                let descarga = !matches!(g.clase, Clase::Historial | Clase::Busqueda | Clase::Salud);
                match p {
                    "Items" => c.items.borrow().clone(),
                    "Properties" => c.props.borrow().clone(),
                    "Description" => g.descripcion.as_ref().map_or(V::Nada, t),
                    "Cover" => g.portada.map_or_else(|| match (&self.destino, g.clase) {
                        (Destino::Contexto(k), Clase::Playlist) => k.strip_prefix("playlist:").map_or(V::Nada, |id| a.tapa('p', 640, id)),
                        (_, Clase::Artista | Clase::Album) => g.canciones.first().map_or(V::Nada, |n| a.con_biblioteca(|b| a.tapa('s', 640, &b.ruta(*n)))),
                        _ => V::Nada,
                    }, |f| a.con_biblioteca(|b| a.tapa('f', 640, &b.ruta_carpeta(f)))),
                    "CanSetCover" => g.portada.is_some().into(),
                    "IsOnlineRoot" => en_linea().is_some().into(),
                    "IsConnected" => en_linea().unwrap_or(true).into(),
                    "ConnectTip" => t(if en_linea().unwrap_or(true) { "Conectada: pulsa para desconectarla (sus canciones dejan de salir y no se pide nada a internet)" } else { "Desconectada: pulsa para volver a conectarla" }),
                    "IsEmpty" => g.canciones.is_empty().into(),
                    "ShowActions" => (!g.canciones.is_empty() || g.solo_favoritas).into(),
                    "ShowDownload" => (descarga && !g.canciones.is_empty()).into(),
                    "EmptyText" => t(g.vacia()),
                    "PlayGlyph" => t(if suena() { "\u{F8AE}" } else { "\u{F5B0}" }),
                    "PlayText" => t(if suena() { "Pausar" } else { "Reproducir" }),
                    "IsThisPlaying" => suena().into(),
                    "IsRealFolder" => g.carpeta.is_some_and(|c| c != datos::biblioteca::TODA).into(),
                    "FileNamesOn" => g.nombres.into(),
                    "FavoritesOnly" => g.solo_favoritas.into(),
                    "ColumnsOnTop" => c.arriba.get().into(),
                    "ShowExtra" => g.extra.is_some().into(),
                    "ExtraHeader" => g.extra.as_ref().map_or(V::Nada, |e| t(e.0)),
                    "TitleSort" => flecha(Columna::Titulo),
                    "ArtistSort" => flecha(Columna::Artista),
                    "AlbumSort" => flecha(Columna::Album),
                    "DurationSort" => flecha(Columna::Duracion),
                    "FormatSort" => flecha(Columna::Formato),
                    "BpmSort" => flecha(Columna::Bpm),
                    "ExtraSort" => flecha(Columna::Extra),
                    _ => V::Nada,
                }
            }
            Cuerpo::Galeria(g) => match p {
                "Rows" => g.filas.borrow().clone(),
                "Summary" => t(if g.cuantas == 1 { "1 elemento".into() } else { format!("{} elementos", miles(g.cuantas as i64)) }),
                _ => V::Nada,
            },
            Cuerpo::Inicio(v) | Cuerpo::Resumen(v) => suelto(v),
            Cuerpo::Buscar(s) => match p {
                "Query" => t(&*s.texto.borrow()),
                "HasQuery" => (!s.texto.borrow().trim().is_empty()).into(),
                "NoResults" => suelto(&s.sale.borrow()).si().into(),
                _ => suelto(&s.sale.borrow()),
            },
            Cuerpo::Salud(i, estado) => match p {
                "Status" => { let e = estado.borrow(); if e.is_empty() { V::Nada } else { t(&*e) } }
                _ => a.extra.borrow().get(match p { "Issues" => "Problemas", "EmptyFolders" => "Vacias", "Note" => "NotaSalud", _ => "" }).filter(|_| i.borrow().is_some()).cloned().unwrap_or(V::Nada),
            },
        }
    }
    fn pon(&self, p: &str, v: V) {
        match p {
            "Filter" => { *self.filtro.borrow_mut() = v.texto().to_string(); self.rehace(); }
            "Query" => self.busca(&v.texto()),
            _ => return,
        }
        app().despues(|v| v.a.cambia());
    }
}

/// Lo que ha dado la revisión, para enseñarlo.
pub fn pon_informe(a: &App, i: Informe) {
    let Some(p) = a.pag() else { return };
    let Cuerpo::Salud(donde, estado) = &p.cuerpo else { return };
    let glifo = |k: &str| match k { "duplicates" => "\u{E8C8}", "unreadable" => "\u{E783}", "noalbum" => "\u{E93C}", "notrack" => "\u{E8EF}", "noyear" => "\u{E787}", "nogenre" => "\u{E8D6}", "nocover" => "\u{EB9F}", _ => "\u{E8EC}" };
    let v = i.problemas.iter().map(|x| dato("HealthIssue", vec![("Glyph", t(glifo(x.clave))), ("Title", t(x.titulo)), ("Description", t(x.explicacion)), ("CountText", t(x.cuenta())), ("HasSongs", (!x.canciones.is_empty()).into()), ("Clave", t(x.clave))])).collect();
    let vacias = i.vacias.iter().map(|r| dato("EmptyFolderItem", vec![("Name", t(datos::rutas::nombre(r))), ("Where", t(datos::biblioteca::donde_esta(r, &a.ajustes.borrow().music_roots, &a.nucleo.linea))), ("Path", t(r))])).collect();
    let mut e = a.extra.borrow_mut();
    e.insert("Problemas", lista(v));
    e.insert("Vacias", lista_o_nada(vacias));
    e.insert("NotaSalud", if i.sin_leer > 0 { t(format!("{} canciones aún no tienen las etiquetas leídas y no se han revisado (Echoplex las está leyendo en segundo plano).", miles(i.sin_leer as i64))) } else { V::Nada });
    drop(e);
    estado.borrow_mut().clear();
    *donde.borrow_mut() = Some(i);
}
pub fn clave_de_problema(p: &Pag, k: &str) -> Option<&'static str> {
    let Cuerpo::Salud(i, _) = &p.cuerpo else { return None };
    i.borrow().as_ref()?.problemas.iter().find(|x| x.clave == k).map(|x| x.clave)
}
