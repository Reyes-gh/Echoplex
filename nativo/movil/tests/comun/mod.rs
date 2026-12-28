//! Un Echoplex de mentira: la biblioteca inventada que volcó el banco de C# (`oro/estado.json`).

#![allow(dead_code)]

use movil::*;
use serde_json::Value;
use std::borrow::Cow;
use std::io::{self, Cursor};
use std::sync::Mutex;

fn texto(v: &Value) -> String {
    v.as_str().unwrap_or("").into()
}

fn lista(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

pub struct Cancion {
    pub v: Value,
}

impl Cancion {
    pub fn s(&self, k: &str) -> &str {
        self.v[k].as_str().unwrap_or("")
    }
}

pub struct Lib {
    pub canciones: Vec<Cancion>,
    raices: Vec<(String, String)>,
    carpetas: Vec<(String, Vec<String>, Vec<u32>)>,
}

impl Lib {
    fn carpeta(&self, ruta: &str) -> Option<&(String, Vec<String>, Vec<u32>)> {
        self.carpetas.iter().find(|c| c.0.to_lowercase() == ruta.to_lowercase())
    }
}

/// `SearchQuery.Fold`, con los acentos que salen en la biblioteca de prueba.
fn plegar(s: &str) -> String {
    let mut sale = String::new();
    let mut espacio = true;
    for c in s.chars() {
        let c = match c {
            'á' | 'Á' => 'a',
            'é' | 'É' => 'e',
            'í' | 'Í' => 'i',
            'ó' | 'Ó' => 'o',
            'ú' | 'Ú' => 'u',
            'ñ' | 'Ñ' => 'n',
            c => c,
        };
        if c.is_alphanumeric() {
            sale.extend(c.to_lowercase());
            espacio = false;
        } else if !espacio {
            sale.push(' ');
            espacio = true;
        }
    }
    sale.trim_end().into()
}

fn distancia(a: &[char], b: &[char]) -> usize {
    let mut t = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            t[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let mut v = (t[i - 1][j] + 1).min(t[i][j - 1] + 1).min(t[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    v = v.min(t[i - 2][j - 2] + 1);
                }
                v
            };
        }
    }
    t[a.len()][b.len()]
}

fn calidad(p: &str, texto: &str) -> f64 {
    let mut mejor: f64 = 0.0;
    for (i, _) in texto.char_indices().filter(|(i, _)| texto[*i..].starts_with(p)) {
        let inicio = i == 0 || texto[..i].ends_with(' ');
        let fin = texto[i + p.len()..].is_empty() || texto[i + p.len()..].starts_with(' ');
        if inicio && fin {
            return 10.0;
        }
        mejor = mejor.max(if inicio { 7.0 } else { 4.0 });
    }
    let letras: Vec<char> = p.chars().collect();
    let n = letras.len();
    if mejor > 0.0 || n < 3 {
        return mejor;
    }
    if texto.replace(' ', "").contains(p) {
        return 3.0;
    }
    if n < 4 {
        return 0.0;
    }
    let max = if n >= 8 { 2 } else { 1 };
    for palabra in texto.split(' ') {
        let w: Vec<char> = palabra.chars().collect();
        if w.len() >= 3 && distancia(&letras, &w) <= max {
            return 2.0;
        }
        if w.len() > n && distancia(&letras, &w[..n]) <= max {
            return 1.5;
        }
    }
    0.0
}

impl Biblioteca for Lib {
    fn version(&self) -> u64 {
        1
    }
    fn canciones(&self) -> u32 {
        self.canciones.len() as u32
    }
    fn cancion(&self, n: u32) -> Ficha<'_> {
        let c = &self.canciones[n as usize];
        let num = |k: &str| c.v[k].as_u64().unwrap_or(0) as u32;
        Ficha {
            titulo: c.s("titulo"),
            titulo_meta: c.s("tituloMeta"),
            artista: c.s("artista"),
            de_artista: c.s("deArtista"),
            principal: c.s("principal"),
            album: c.s("album"),
            genero: c.s("genero"),
            recopilatorio: c.v["recopilatorio"] == true,
            por_nombre: c.v["porNombre"] == true,
            pista: num("pista"),
            disco: num("disco"),
            ano: num("ano"),
            ms: c.v["ms"].as_u64().map(|x| x as u32),
            tam: c.v["tam"].as_u64().unwrap_or(0),
            creada: c.v["creada"].as_i64().unwrap_or(0),
            ganancia: c.v["ganancia"].as_f64(),
            pico: c.v["pico"].as_f64(),
            ganancia_album: c.v["gananciaAlbum"].as_f64(),
            pico_album: c.v["picoAlbum"].as_f64(),
        }
    }
    fn ruta(&self, n: u32) -> Cow<'_, str> {
        self.canciones[n as usize].s("ruta").into()
    }
    fn relativa(&self, n: u32) -> Cow<'_, str> {
        self.canciones[n as usize].s("relativa").into()
    }
    fn carpeta_album(&self, n: u32) -> Cow<'_, str> {
        self.canciones[n as usize].s("carpetaAlbum").into()
    }
    fn buscar(&self, ruta: &str) -> Option<u32> {
        let r = ruta.to_lowercase();
        self.canciones.iter().position(|c| c.s("ruta").to_lowercase() == r).map(|i| i as u32)
    }
    fn raices(&self) -> Vec<Cow<'_, str>> {
        self.raices.iter().map(|r| r.0.as_str().into()).collect()
    }
    fn nombre_raiz(&self, ruta: &str) -> Cow<'_, str> {
        self.raices.iter().find(|r| r.0.eq_ignore_ascii_case(ruta)).map_or("", |r| &r.1).into()
    }
    fn hijas(&self, carpeta: &str) -> Vec<Cow<'_, str>> {
        self.carpeta(carpeta).map_or_else(Vec::new, |c| c.1.iter().map(|h| h.as_str().into()).collect())
    }
    fn canciones_en(&self, carpeta: &str) -> Cow<'_, [u32]> {
        self.carpeta(carpeta).map_or(&[][..], |c| &c.2).into()
    }
    fn plegar(&self, t: &str) -> String {
        plegar(t)
    }
    fn consulta(&self, t: &str) -> Box<dyn Fn(&[(&str, f64)]) -> f64 + '_> {
        let entera = plegar(t);
        Box::new(move |campos| {
            let mut total = 0.0;
            for p in entera.split(' ') {
                let mejor = campos.iter().map(|(t, peso)| calidad(p, t) * peso).fold(0.0, f64::max);
                if mejor == 0.0 {
                    return 0.0;
                }
                total += mejor;
            }
            total + campos.iter().filter(|c| c.0 == entera).map(|c| 50.0 * c.1).sum::<f64>()
        })
    }
}

pub struct Playlist {
    id: String,
    nombre: String,
    creada: i64,
    inteligente: bool,
    canciones: Vec<String>,
}

pub struct Usu {
    favoritas: Vec<String>,
    listas: Vec<Playlist>,
    escuchas: Vec<(String, Escucha)>,
    pc: Value,
    nuevas: u32,
}

/// Ahora en ticks de .NET (UTC).
fn ahora() -> i64 {
    621_355_968_000_000_000 + std::time::UNIX_EPOCH.elapsed().map_or(0, |d| (d.as_nanos() / 100) as i64)
}

impl Usu {
    fn una(&mut self, id: &str) -> Option<&mut Playlist> {
        self.listas.iter_mut().find(|p| p.id == id)
    }
}

impl Usuario for Usu {
    fn favoritas(&self) -> Box<dyn Iterator<Item = &str> + '_> {
        Box::new(self.favoritas.iter().map(String::as_str))
    }
    fn es_favorita(&self, ruta: &str) -> bool {
        self.favoritas.iter().any(|f| f.eq_ignore_ascii_case(ruta))
    }
    fn poner_favorita(&mut self, ruta: &str, si: bool) {
        if si != self.es_favorita(ruta) {
            if si {
                self.favoritas.insert(0, ruta.into());
            } else {
                self.favoritas.retain(|f| !f.eq_ignore_ascii_case(ruta));
            }
        }
    }
    fn listas(&self) -> Box<dyn Iterator<Item = Lista<'_>> + '_> {
        Box::new(self.listas.iter().map(|p| Lista { id: &p.id, nombre: &p.nombre, creada: p.creada, inteligente: p.inteligente }))
    }
    fn canciones_de(&self, lista: &str) -> Box<dyn Iterator<Item = &str> + '_> {
        Box::new(self.listas.iter().filter(move |p| p.id == lista).flat_map(|p| p.canciones.iter().map(String::as_str)).collect::<Vec<_>>().into_iter())
    }
    fn crear_lista(&mut self, nombre: &str, rutas: &[String]) -> String {
        self.nuevas += 1;
        let id = format!("{:032x}", self.nuevas);
        self.listas.push(Playlist { id: id.clone(), nombre: nombre.into(), creada: ahora(), inteligente: false, canciones: rutas.to_vec() });
        id
    }
    fn poner_canciones(&mut self, lista: &str, rutas: &[String]) {
        if let Some(p) = self.una(lista) {
            p.canciones = rutas.to_vec();
        }
    }
    fn anadir(&mut self, lista: &str, rutas: &[String]) {
        if let Some(p) = self.una(lista) {
            for r in rutas {
                if !p.canciones.iter().any(|c| c.eq_ignore_ascii_case(r)) {
                    p.canciones.push(r.clone());
                }
            }
        }
    }
    fn renombrar(&mut self, lista: &str, nombre: &str) {
        if let Some(p) = self.una(lista) {
            p.nombre = nombre.into();
        }
    }
    fn borrar(&mut self, lista: &str) {
        self.listas.retain(|p| p.id != lista);
    }
    fn escucha(&self, ruta: &str) -> Option<Escucha> {
        self.escuchas.iter().find(|e| e.0.eq_ignore_ascii_case(ruta)).map(|e| e.1)
    }
    fn escuchada(&mut self, _: &dyn Biblioteca, ruta: &str, _: i64) {
        let i = self.escuchas.iter().position(|e| e.0 == ruta).unwrap_or_else(|| {
            self.escuchas.push((ruta.into(), Escucha { veces: 0, ultima: 0 }));
            self.escuchas.len() - 1
        });
        self.escuchas[i].1 = Escucha { veces: self.escuchas[i].1.veces + 1, ultima: ahora() };
    }
    fn sonando(&mut self, _: &dyn Biblioteca, _: &str, _: i64) {}
    fn cola_pc(&self) -> Option<ColaPc> {
        Some(ColaPc {
            actual: texto(&self.pc["actual"]),
            posicion: self.pc["posicion"].as_f64()?,
            siguientes: lista(&self.pc["siguientes"]).iter().map(texto).collect(),
            cambiada: self.pc["cambiada"].as_i64()?,
        })
    }
    fn radio(&mut self, b: &dyn Biblioteca, semilla: &str, cuantas: usize) -> Vec<String> {
        (0..b.canciones()).map(|i| b.ruta(i).into_owned()).filter(|r| r != semilla).take(cuantas.min(3)).collect()
    }
}

pub struct Falso {
    pub datos: Mutex<(Lib, Usu)>,
    pub estado: Value,
}

fn de_base64(s: &str) -> Vec<u8> {
    let (mut sale, mut acumulado, mut bits) = (Vec::new(), 0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acumulado = acumulado << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            sale.push((acumulado >> bits) as u8);
        }
    }
    sale
}

pub fn base64(v: &Value) -> Vec<u8> {
    de_base64(v.as_str().unwrap_or(""))
}

impl Falso {
    pub fn new() -> Falso {
        let e: Value = serde_json::from_str(include_str!("../oro/estado.json")).unwrap();
        let lib = Lib {
            canciones: lista(&e["canciones"]).iter().map(|v| Cancion { v: v.clone() }).collect(),
            raices: lista(&e["raices"]).iter().map(|r| (texto(&r["ruta"]), texto(&r["nombre"]))).collect(),
            carpetas: lista(&e["carpetas"])
                .iter()
                .map(|c| {
                    (texto(&c["ruta"]), lista(&c["hijas"]).iter().map(texto).collect(), lista(&c["canciones"]).iter().filter_map(|x| x.as_u64()).map(|x| x as u32).collect())
                })
                .collect(),
        };
        let usu = Usu {
            favoritas: lista(&e["favoritas"]).iter().map(texto).collect(),
            listas: lista(&e["listas"])
                .iter()
                .map(|p| Playlist {
                    id: texto(&p["id"]),
                    nombre: texto(&p["nombre"]),
                    creada: p["creada"].as_i64().unwrap_or(0),
                    inteligente: p["inteligente"] == true,
                    canciones: lista(&p["canciones"]).iter().map(texto).collect(),
                })
                .collect(),
            escuchas: lista(&e["escuchas"])
                .iter()
                .map(|x| (texto(&x["ruta"]), Escucha { veces: x["veces"].as_i64().unwrap_or(0) as i32, ultima: x["ultima"].as_i64().unwrap_or(0) }))
                .collect(),
            pc: e["pc"].clone(),
            nuevas: 0,
        };
        Falso { datos: Mutex::new((lib, usu)), estado: e }
    }

    fn cancion(&self, ruta: &str) -> Option<Value> {
        let d = self.datos.lock().unwrap();
        d.0.canciones.iter().find(|c| c.s("ruta") == ruta).map(|c| c.v.clone())
    }
}

impl Portadas for Falso {
    fn portada(&self, de: &Portada, _: u32) -> Option<Vec<u8>> {
        let p = &self.estado["portadas"];
        match de {
            Portada::Cancion(r) => (!r.contains(r"\Doble\")).then(|| base64(&p["cancion"])),
            Portada::Carpeta(d) => (!d.ends_with("Varios")).then(|| base64(&p["carpeta"])),
            Portada::Lista(_) => Some(base64(&p["lista"])),
        }
    }
}

struct Falsa(f64);

impl Conversion for Falsa {
    fn segundos(&self) -> f64 {
        self.0
    }
    fn convertir(self: Box<Self>, desde: f64, kbps: u32, salida: &mut dyn FnMut(&[u8]) -> io::Result<bool>) -> io::Result<()> {
        let mut quedan = ((self.0 - desde).max(0.0) * f64::from(kbps) * 125.0) as usize;
        while quedan > 0 {
            let n = quedan.min(4096);
            if !salida(&[0x55; 4096][..n])? {
                break;
            }
            quedan -= n;
        }
        Ok(())
    }
}

impl Conversor for Falso {
    fn abrir_conversion(&self, ruta: &str) -> io::Result<Box<dyn Conversion>> {
        // como en el banco: solo el WAV es audio de verdad
        let c = self.cancion(ruta).filter(|_| ruta.ends_with(".wav")).ok_or_else(|| io::Error::other("no es audio"))?;
        Ok(Box::new(Falsa(c["ms"].as_f64().unwrap_or(0.0) / 1000.0)))
    }
}

impl Anfitrion for Falso {
    fn con(&self, f: &mut dyn FnMut(&dyn Biblioteca, &mut dyn Usuario)) {
        let d = &mut *self.datos.lock().unwrap();
        f(&d.0, &mut d.1);
    }
    fn letra(&self, ruta: &str) -> Option<Vec<Verso>> {
        let l = lista(&self.estado["letras"]).iter().find(|l| l["ruta"] == ruta)?;
        Some(lista(&l["versos"]).iter().map(|v| Verso { ms: v["ms"].as_i64(), texto: texto(&v["texto"]) }).collect())
    }
    /// Los mismos bytes que escribió el banco.
    fn abrir(&self, ruta: &str) -> io::Result<Box<dyn Flujo>> {
        let tam = self.cancion(ruta).and_then(|c| c["tam"].as_u64()).ok_or(io::ErrorKind::NotFound)? as usize;
        Ok(Box::new(Cursor::new((0..tam).map(|i| (i * 31 + (i >> 8) + tam) as u8).collect::<Vec<u8>>())))
    }
}

pub fn ajustes(e: &Value, datos: std::path::PathBuf) -> Ajustes {
    std::fs::create_dir_all(&datos).unwrap();
    let _ = std::fs::remove_file(datos.join("movil-cola.json"));
    Ajustes { usuario: "echoplex".into(), clave: "clave-de-prueba".into(), kbps_fuera: 192, datos, version: texto(&e["version"]) }
}

impl Falso {
    /// Una biblioteca de `n` canciones (álbumes de 12), para medir.
    pub fn inflado(n: u32) -> Falso {
        let f = Falso::new();
        {
            let d = &mut *f.datos.lock().unwrap();
            let modelo = d.0.canciones[0].v.clone();
            d.0.canciones = (0..n)
                .map(|i| {
                    let mut v = modelo.clone();
                    let (al, ar) = (i / 12, i / 60);
                    v["ruta"] = format!(r"X:\m\Artista {ar}\Disco {al}\{i:05} Tema.flac").into();
                    v["carpetaAlbum"] = format!(r"X:\m\Artista {ar}\Disco {al}").into();
                    v["titulo"] = format!("Tema número {i}").into();
                    v["album"] = format!("Disco {al}").into();
                    v["artista"] = format!("Artista {ar}").into();
                    v["deArtista"] = v["artista"].clone();
                    Cancion { v }
                })
                .collect();
        }
        f
    }
}
