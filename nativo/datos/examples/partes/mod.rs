use datos::ajustes::Ajustes;
use datos::cancion::marca;
use datos::catalogo::{self, Album};
use datos::en_linea::SinLinea;
use datos::fechas::Fecha;
use datos::filtro::Filtro;
use datos::meta::CacheEtiquetas;
use datos::paginas::{self, Clase, Columna, Inicio, Pagina, Puesto, Tarjeta};
use datos::portadas::{self, Portadas};
use datos::usuario::DatosUsuario;
use datos::{Biblioteca, azar::Azar, biblioteca, busqueda, escaneo, formato, letras, listas, paleta, rutas, salud, temas, texto};
use serde_json::{Map, Value, json};

/// Lo mismo que carga el programa al abrirse, de la carpeta de ECHOPLEX_DATA.
pub struct Todo {
    pub b: Biblioteca,
    pub a: Ajustes,
    pub u: DatosUsuario,
}

pub fn cargar_biblioteca(a: &Ajustes, dir: &str) -> Biblioteca {
    let cache = CacheEtiquetas::nueva(&rutas::unir(dir, "metadata.json"));
    let Some(r) = escaneo::recorrer(&a.music_roots, &SinLinea, &mut |_| true) else { return Biblioteca::default() };
    match biblioteca::montar(r, None, &cache, &SinLinea, &mut |p| datos::etiquetas::de_camino(p)) {
        biblioteca::Carga::Nueva { biblioteca, .. } => *biblioteca,
        _ => Biblioteca::default(),
    }
}

/// Las pruebas solo van con una copia de los datos: sin ella se leería la música de verdad de quien las lanza.
fn con_datos_de_prueba() -> bool {
    std::env::var("ECHOPLEX_DATA").is_ok_and(|d| std::path::Path::new(&d).join("settings.json").is_file())
}

fn todo() -> Todo {
    assert!(con_datos_de_prueba(), "falta ECHOPLEX_DATA con un settings.json");
    let dir = datos::ajustes::carpeta_de_datos();
    let (a, _) = Ajustes::cargar(&dir);
    let u = DatosUsuario::cargar(&dir);
    let mut b = cargar_biblioteca(&a, &dir);
    b.aplicar_favoritas(u.favoritas());
    b.aplicar_nombres(a.prefer_file_name, &a.excepciones());
    Todo { b, a, u }
}

pub fn calcular(parte: &str, oro: &Value, resto: &[String]) -> Value {
    let uno = resto.first().map_or("", |s| s);
    match parte {
        "etiquetas" => etiquetas(oro, uno),
        "temas" => colores(),
        "paleta" => oro.as_array().into_iter().flatten().map(|x| json!({ "X": x["X"], "C": paleta::extraer(&hex(&x["X"])).map(color) })).collect(),
        "letras" => json!({
            "L": oro["L"].as_array().into_iter().flatten().map(|x| {
                json!({ "T": x["T"], "L": letras::leer(s(&x["T"])).iter().map(|l| json!([l.ms, l.texto])).collect::<Vec<_>>() })
            }).collect::<Vec<_>>(),
            "C": oro["C"].as_array().into_iter().flatten().map(|x| json!({ "B": x["B"], "T": letras::descifrar(&hex(&x["B"])) })).collect::<Vec<_>>(),
        }),
        "filtro" => oro.as_array().into_iter().flatten().map(|x| {
            let f = Filtro::nuevo(s(&x[1]));
            json!([x[0], x[1], (!f.vacio()).then(|| f.encaja(&[s(&x[0]), "", ""]))])
        }).collect(),
        "puntos" => oro.as_array().into_iter().flatten().map(|x| {
            let p = [texto::plegar(s(&x[0])), texto::plegar(s(&x[1]))];
            json!([x[0], x[1], x[2], busqueda::Consulta::nueva(s(&x[2])).puntos(&[(&p[0], 3.0), (&p[1], 0.8)])])
        }).collect(),
        "formato" => {
            let ahora = Fecha::de_iso(s(&oro["Ahora"])).unwrap_or_default();
            json!({
                "Ahora": oro["Ahora"],
                "D": oro["D"].as_array().into_iter().flatten().map(|x| json!([x[0], formato::duracion(x[0].as_f64().unwrap_or(0.0))])).collect::<Vec<_>>(),
                "F": oro["F"].as_array().into_iter().flatten().map(|x| json!([x[0], formato::hace(Fecha::de_iso(s(&x[0])).unwrap_or_default(), ahora)])).collect::<Vec<_>>(),
            })
        }
        "canciones" => canciones(&todo()),
        "catalogo" => catalogo(&todo(), oro),
        "busqueda" => buscar(&todo(), oro),
        "paginas" => hacer_paginas(todo(), oro),
        "inicio" => {
            let mut t = todo();
            let al = catalogo::albumes(&t.b);
            let i = poner_inicio(&t.b, paginas::inicio(&t.b, &t.u, &t.a, &al, Fecha::ahora()));
            t.a.only_local_folders = true;
            let l = poner_inicio(&t.b, paginas::inicio(&t.b, &t.u, &t.a, &al, Fecha::ahora()));
            let r = paginas::resumen(&t.b, &t.u, Fecha::ahora());
            let p = |v: &[Puesto]| v.iter().map(|x| json!({ "T": x.titulo, "U": x.subtitulo, "V": x.veces, "S": x.cancion.map_or(-1, |c| c as i64), "K": x.clave })).collect::<Vec<_>>();
            json!({ "I": i, "L": l, "R": {
                "TotalTime": r.tiempo, "MonthTime": r.ultimo_mes, "PlayCount": r.reproducciones, "DistinctSongs": r.distintas,
                "A": p(&r.canciones), "B": p(&r.artistas), "C": p(&r.carpetas), "D": r.dias,
            } })
        }
        "listas" => hacer_listas(todo(), oro),
        "salud" => {
            let t = todo();
            let r = salud::revisar(&t.b, &Portadas::default(), &SinLinea, &mut |_| true).unwrap_or_default();
            json!({
                "P": r.problemas.iter().map(|p| json!({
                    "Key": p.clave, "Title": p.titulo, "Description": p.explicacion, "CountText": p.cuenta(), "GroupByFolder": p.por_carpeta, "S": p.canciones,
                    "X": (p.clave == "duplicates").then(|| p.copias.iter().map(|n| format!("{n} copias")).collect::<Vec<_>>()),
                    "O": (p.cuantos > 0).then(|| pagina(&t.b, &Pagina::salud(&t.b, p), None, &Value::Null)),
                })).collect::<Vec<_>>(),
                "V": r.vacias, "W": r.vacias.iter().map(|v| biblioteca::donde_esta(v, &t.a.music_roots, &SinLinea)).collect::<Vec<_>>(), "Unread": r.sin_leer,
            })
        }
        "portadas" => {
            let t = todo();
            let dir = rutas::unir(&datos::ajustes::carpeta_de_datos(), "covers");
            let p = Portadas::nuevas(t.a.custom_covers.iter().flatten(), &dir);
            oro.as_object().into_iter().flatten().map(|(k, _)| {
                let i = portadas::imagenes(k, &SinLinea);
                assert_eq!(p.archivo(k, &SinLinea), i.first().cloned());
                // todas las que se probarían si ninguna valiera
                let c = t.b.buscar_carpeta(k).unwrap_or(u32::MAX);
                let (mut u, mut h, mut dentro) = (Vec::new(), Vec::new(), false);
                p.de_carpeta(&t.b, c, true, &SinLinea, &mut |x| {
                    match x {
                        portadas::Candidata::Archivo(f) if u.len() < 12 && !dentro && !(oculta(&f) && !oculta_vale(&f)) => u.push(f),
                        portadas::Candidata::Archivo(f) => h.push(rutas::nombre(&f).to_owned()),
                        portadas::Candidata::Incrustada(_) => dentro = true,
                    }
                    false
                });
                h.sort_unstable();
                (k.clone(), json!({ "I": i, "U": u, "H": h, "N": t.a.usa_nombres(k) }))
            }).collect::<Map<_, _>>().into()
        }
        // lee lo que hay, lo vuelve a guardar todo y cifra el secreto; luego lo lee el C#
        "guardar" => {
            assert!(con_datos_de_prueba(), "falta ECHOPLEX_DATA con un settings.json");
            let dir = datos::ajustes::carpeta_de_datos();
            let (mut a, almacen) = Ajustes::cargar(&dir);
            a.last_fm_secret = datos::secreto::cifrar("clave ñ 東京");
            let mut u = DatosUsuario::cargar(&dir);
            let cache = CacheEtiquetas::nueva(&rutas::unir(&dir, "metadata.json"));
            cache.poner("C:\\nueva.mp3", 7, 9, datos::meta::Meta { titulo: Some("Nueva ñ".into()), ms: 5, ..Default::default() });
            json!([
                datos::secreto::descifrar(s(&oro["P"])), almacen.guardar(&a).is_ok(),
                u.foto(true).is_some_and(|f| f.escribir().is_ok()), cache.guardar().is_ok(),
            ])
        }
        _ => json!(null),
    }
}

fn oculta(f: &str) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::metadata(rutas::del_disco(f)).is_ok_and(|m| m.file_attributes() & 6 != 0)
}
fn oculta_vale(_: &str) -> bool {
    false
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn hex(v: &Value) -> Vec<u8> {
    s(v).as_bytes().chunks(2).filter_map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect()
}

fn color(c: u32) -> String {
    format!("#{c:06X}")
}

fn colores() -> Value {
    temas::todos().iter().map(|t| {
        let c: Map<_, _> = temas::CLAVES.iter().zip(t.colores()).map(|(k, c)| (k.to_string(), json!(color(c)))).collect();
        (t.clave.to_owned(), json!({
            "Name": t.nombre, "Group": t.familia.map_or("Echoplex", |f| temas::FAMILIAS[f as usize]), "IsDark": t.oscuro, "Cap": color(t.barra),
            "Bg": color(t.fondo), "Sidebar": color(t.lateral), "Text": color(t.texto), "Accent": color(t.acento), "Fav": color(t.favorita), "C": c,
        }))
    }).collect::<Map<_, _>>().into()
}

fn canciones(t: &Todo) -> Value {
    let b = &t.b;
    let g = |v: f32| (!v.is_nan()).then_some(v as f64);
    let l: Vec<Value> = (0..b.len() as u32).map(|i| {
        let c = b.cancion(i);
        let x = |t| b.textos.ver(t);
        let p = b.primer_nivel(i);
        let mut v = json!([b.ruta(i), b.titulo(i), x(c.titulo), x(c.artista), x(c.album), x(c.artista_album), x(c.genero), c.pista, c.disco, c.ano, c.ms,
            g(c.ganancia), g(c.ganancia_album), g(c.pico), g(c.pico_album), c.bpm(), x(c.principal), x(c.de_artista)]);
        let mas = json!([p.map_or("", |p| b.nombre_carpeta(p)), p.map_or(String::new(), |p| b.ruta_carpeta(p)), b.formato(i), b.relativa(i),
            c.es(marca::RECOPILATORIO), c.es(marca::NUBE), c.es(marca::NOMBRE_ARCHIVO), c.es(marca::FAVORITA), c.es(marca::LEIDA), c.tam, c.modificada, c.creada,
            if c.ms > 0 { datos::cancion::tiempo(c.ms as u64) } else { String::new() }]);
        if let (Value::Array(v), Value::Array(m)) = (&mut v, mas) {
            v.extend(m);
        }
        v
    }).collect();
    let nube = b.solo_en_la_nube();
    let mut c = Vec::new();
    for d in b.descendientes(0) {
        c.push(json!([b.ruta_carpeta(d), b.nombre_visible(d), b.carpeta(d).total, b.ruta_visible(d), nube[d as usize], b.canciones_de(d)]));
    }
    json!({ "L": l, "Raices": b.presentes().iter().map(|r| b.ruta_carpeta(*r)).collect::<Vec<_>>(), "C": c })
}

fn disco(b: &Biblioteca, a: &Album, v: &[u32]) -> Value {
    json!({ "Key": catalogo::clave_album(b, a), "Name": b.textos.ver(a.nombre), "Artist": b.textos.ver(a.artista), "Year": a.ano, "Dir": b.ruta_carpeta(a.carpeta), "S": v })
}

fn tarjeta(t: &Tarjeta) -> Value {
    use paginas::Tipo::*;
    let k = match t.tipo { Carpeta => "Folder", Album => "Album", Artista => "Artist", Playlist => "Playlist", Cancion => "Song", Favoritas => "Favorites", Toda => "AllMusic", Historial => "History", Recientes => "Recent", Genero => "Genre" };
    json!({ "K": k, "Key": t.clave, "Title": t.titulo, "Subtitle": t.subtitulo, "S": t.cancion.map_or(-1, |c| c as i64) })
}

fn catalogo(t: &Todo, oro: &Value) -> Value {
    let b = &t.b;
    let (al, ar, ge) = (catalogo::albumes(b), catalogo::artistas(b), catalogo::generos(b));
    let grupos = |l: &catalogo::Grupitos| l.items.iter().map(|g| json!({ "Name": b.textos.ver(g.nombre), "S": l.canciones(g) })).collect::<Vec<_>>();
    let uno = |k: &String| catalogo::album(b, k).map(|(a, v)| disco(b, &a, &v));
    json!({
        "A": al.items.iter().map(|a| disco(b, a, al.canciones(a))).collect::<Vec<_>>(), "R": grupos(&ar), "G": grupos(&ge),
        "Uno": oro["Uno"].as_object().into_iter().flatten().map(|(k, _)| (k.clone(), json!(uno(k)))).collect::<Map<_, _>>(),
        "De": oro["De"].as_object().into_iter().flatten().map(|(k, _)| (k.clone(), json!(catalogo::canciones_de_artista(b, k)))).collect::<Map<_, _>>(),
        "Tg": ge.items.iter().map(|g| tarjeta(&Tarjeta::genero(b, g, ge.canciones(g)))).collect::<Vec<_>>(),
        "Tf": paginas::carpetas_de_primer_nivel(b).into_iter().map(|c| tarjeta(&Tarjeta::carpeta(b, c))).collect::<Vec<_>>(),
    })
}

fn buscar(t: &Todo, oro: &Value) -> Value {
    let b = &t.b;
    let (al, ar) = (catalogo::albumes(b), catalogo::artistas(b));
    let bu = busqueda::Buscador::nuevo(b);
    let nombres: Vec<&str> = t.u.playlists().iter().map(|p| p.nombre.as_str()).collect();
    oro.as_object().into_iter().flatten().map(|(q, _)| {
        let r = bu.buscar(b, &al, &ar, &nombres, &busqueda::Consulta::nueva(q), &|| true).unwrap_or_default();
        (q.clone(), json!({
            "S": r.canciones, "A": r.artistas.iter().map(|i| b.textos.ver(ar.items[*i as usize].nombre)).collect::<Vec<_>>(),
            "B": r.albumes.iter().map(|i| catalogo::clave_album(b, &al.items[*i as usize])).collect::<Vec<_>>(),
            "F": r.carpetas.iter().map(|c| b.ruta_carpeta(*c)).collect::<Vec<_>>(), "P": r.playlists.iter().map(|i| &t.u.playlists()[*i as usize].id).collect::<Vec<_>>(),
        }))
    }).collect::<Map<_, _>>().into()
}

/// `con`: la página de C#, de la que salen los filtros que probar.
fn pagina(b: &Biblioteca, p: &Pagina, _: Option<()>, con: &Value) -> Value {
    let arreglada = |f: &str, o: Option<(Columna, bool)>| {
        let filas = paginas::arreglar(b, &p.canciones, f, o);
        let c = if o.is_none() { paginas::cabeceras(b, p, &filas) } else { Vec::new() };
        let mut n = Vec::new();
        for i in 0..filas.len().min(60) as u32 {
            n.push(i + 1 - c.iter().rev().find(|x| x.fila <= i).map_or(0, |x| x.fila));
        }
        json!({
            "S": filas.iter().map(|i| p.canciones[*i as usize]).collect::<Vec<_>>(),
            "G": c.iter().map(|x| json!([x.fila, b.ruta_carpeta(x.carpeta), x.encima, x.titulo, x.subtitulo])).collect::<Vec<_>>(), "N": n,
        })
    };
    use Columna::*;
    let k = match p.clase {
        Clase::Carpeta => "Folder", Clase::Playlist => "Playlist", Clase::Favoritas => "Favorites", Clase::Historial => "History", Clase::Recientes => "Recent",
        Clase::Artista => "Artist", Clase::Album => "Album", Clase::Busqueda => "Search", Clase::Genero => "Genre", Clase::Salud => "Health",
    };
    json!({
        "Id": p.id, "K": k, "Title": p.titulo, "Breadcrumb": p.migas, "Description": p.descripcion, "EmptyText": p.vacia(),
        "ExtraHeader": p.extra.as_ref().map(|x| x.0), "FileNamesOn": p.nombres, "FavoritesOnly": p.solo_favoritas, "Cover": p.portada.map(|c| b.ruta_carpeta(c)),
        "S": p.canciones, "X": p.extra.as_ref().map(|x| &x.1), "P": p.propiedades(b), "A": arreglada("", None),
        "O": con["O"].is_array().then(|| [Titulo, Artista, Album, Duracion, Formato, Bpm, Extra].into_iter().flat_map(|c| [(c, false), (c, true)]).map(|o| arreglada("", Some(o))).collect::<Vec<_>>()),
        "F": con["F"].as_array().map(|f| f.iter().map(|x| json!([x[0], arreglada(s(&x[0]), None), arreglada(s(&x[0]), Some((Titulo, false)))])).collect::<Vec<_>>()),
    })
}

fn hacer_paginas(mut t: Todo, oro: &Value) -> Value {
    let mut m = Map::new();
    for (k, con) in oro.as_object().into_iter().flatten() {
        t.a.folder_favorites_only = k.starts_with("solo:");
        let id = k.strip_prefix("solo:").unwrap_or(k);
        let (tipo, clave) = id.split_once(':').unwrap_or((id, ""));
        let (b, u) = (&t.b, &t.u);
        let p = match tipo {
            "folder" => b.buscar_carpeta(clave).map(|c| Pagina::carpeta(b, &t.a, c)),
            "artist" => Some(Pagina::artista(b, clave)),
            "genre" => Some(Pagina::genero(b, clave)),
            "album" => Pagina::album(b, clave),
            "playlist" => u.playlist(clave).map(|p| Pagina::playlist(b, u, p)),
            "favorites" => Some(Pagina::favoritas(b, u)),
            "history" => Some(Pagina::historial(b, u, Fecha::ahora())),
            _ => Some(Pagina::recientes(b)),
        };
        if let Some(p) = &p {
            // lo que suena desde fuera es lo mismo que se ve (menos los artistas, que en C# suenan en el orden de la biblioteca)
            if !matches!(p.clase, Clase::Artista) {
                assert_eq!(paginas::canciones_de_contexto(b, u, &t.a, &p.id).as_ref(), Some(&p.canciones), "{k}");
            }
        }
        m.insert(k.clone(), p.map(|p| pagina(b, &p, None, con)).unwrap_or_default());
    }
    Value::Object(m)
}

fn poner_inicio(_: &Biblioteca, i: Inicio) -> Value {
    json!({
        "Greeting": i.saludo, "IsNight": i.noche, "DateText": i.fecha, "Q": i.accesos.iter().map(tarjeta).collect::<Vec<_>>(),
        "S": i.secciones.iter().map(|(t, v)| json!({ "Title": t, "C": v.iter().map(tarjeta).collect::<Vec<_>>() })).collect::<Vec<_>>(),
    })
}

fn hacer_listas(mut t: Todo, oro: &Value) -> Value {
    let mut az = Azar::nuevo();
    let ids: Vec<String> = t.u.playlists().iter().filter(|p| p.reglas.is_some()).map(|p| p.id.clone()).collect();
    let mut l = Map::new();
    for id in ids {
        listas::refrescar(&t.b, &mut t.u, &id, false, &mut az);
        let Some(p) = t.u.playlist(&id) else { continue };
        let r = p.reglas.clone().unwrap_or_default();
        l.insert(id.clone(), json!({ "D": r.describir(), "N": p.len(), "S": (r.order != "random").then(|| t.b.resolver(t.u.canciones_de(p))) }));
    }
    let m = t.u.playlist(s(&oro["De"])).map(|p| listas::a_m3u(&t.b, &t.b.resolver(t.u.canciones_de(p)), &SinLinea)).unwrap_or_default();
    let e = oro["E"].is_object().then(|| {
        let (v, f) = listas::de_m3u(&t.b, s(&oro["E"]["Archivo"]), s(&oro["E"]["Texto"]).as_bytes(), &SinLinea);
        json!({ "Archivo": oro["E"]["Archivo"], "Texto": oro["E"]["Texto"], "S": v, "F": f })
    });
    let n = t.b.len();
    let radio: Vec<usize> = (0..12).map(|i| {
        let x = (i * n / 12) as u32;
        let v = listas::radio(&t.b, &t.u, x, &[x], 25, &mut az);
        assert!(!v.contains(&x) && v.iter().collect::<std::collections::HashSet<_>>().len() == v.len());
        v.len()
    }).collect();
    json!({ "L": l, "M": m, "De": oro["De"], "E": e, "Radio": radio })
}

fn etiquetas(oro: &Value, dir: &str) -> Value {
    let mut m = Map::new();
    for f in oro.as_object().into_iter().flat_map(|o| o.keys()) {
        let ruta = format!("{dir}\\{f}");
        let img = datos::etiquetas::imagen_de(&ruta, &SinLinea).ok().flatten();
        let img = img.map(|b| format!("{}:{}", b.len(), b.iter().fold(2166136261u32, |h, x| (h ^ *x as u32).wrapping_mul(16777619))));
        let letra = datos::etiquetas::abrir(&ruta, &SinLinea).ok().and_then(|mut o| datos::etiquetas::letra(&mut *o, &ruta));
        let mut v = datos::etiquetas::de_ruta(&ruta, &SinLinea).map(|m| serde_json::to_value(m).unwrap_or_default()).unwrap_or_default();
        if let Some(o) = v.as_object_mut() {
            o.retain(|_, v| !v.is_null());
        }
        m.insert(f.clone(), json!({ "M": v, "P": img, "L": letra }));
    }
    Value::Object(m)
}

