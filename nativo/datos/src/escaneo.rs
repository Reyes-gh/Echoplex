//! Recorre las carpetas de música: solo nombres, tamaños y fechas, que es lo que da el propio listado de Windows sin abrir nada.

use crate::en_linea::EnLinea;
use crate::fechas::DESDE_1601;
use crate::rutas::{AUDIO, del_disco, es_de, limpiar};
use crate::texto::{IdTexto, Textos, clave};
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use windows::Win32::Foundation::{FILETIME, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

const OCULTO_O_SISTEMA: u32 = 0x2 | 0x4;
pub(crate) const CARPETA: u32 = 0x10;
/// Archivos que al abrirlos se bajan de la nube: RECALL_ON_DATA_ACCESS, RECALL_ON_OPEN y OFFLINE.
const EN_LA_NUBE: u32 = 0x40_0000 | 0x4_0000 | 0x1000;
/// Un enlace que apunta a una carpeta de más arriba daría vueltas sin fin.
const HONDO: u16 = 96;

pub fn solo_en_la_nube(atributos: u32) -> bool {
    atributos & EN_LA_NUBE != 0
}

pub(crate) struct Visto {
    pub nombre: OsString,
    pub atributos: u32,
    pub tam: u64,
    pub creado: i64,
    pub modificado: i64,
}

/// Lo que hay en una carpeta del disco. Se cierra sola.
pub(crate) struct Listado {
    asa: HANDLE,
    dato: WIN32_FIND_DATAW,
    queda: bool,
}

impl Listado {
    /// `None` si no existe o no se puede abrir.
    pub fn abrir(dir: &Path) -> Option<Self> {
        let w: Vec<u16> = dir.join("*").as_os_str().encode_wide().chain([0]).collect();
        let mut dato = WIN32_FIND_DATAW::default();
        // SAFETY: `w` acaba en cero y `dato` es del tipo que pide FindExInfoBasic.
        let asa = unsafe {
            FindFirstFileExW(PCWSTR(w.as_ptr()), FindExInfoBasic, (&raw mut dato).cast(), FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH)
        };
        asa.ok().map(|asa| Self { asa, dato, queda: true })
    }
}

fn ticks(f: FILETIME) -> i64 {
    ((f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64) + DESDE_1601
}

impl Iterator for Listado {
    type Item = Visto;

    fn next(&mut self) -> Option<Visto> {
        while self.queda {
            let d = &self.dato;
            let n = d.cFileName.iter().position(|c| *c == 0).unwrap_or(d.cFileName.len());
            let w = &d.cFileName[..n];
            let punto = matches!(w, [46] | [46, 46]);
            let v = (!punto).then(|| Visto {
                nombre: OsString::from_wide(w),
                atributos: d.dwFileAttributes,
                tam: (d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64,
                creado: ticks(d.ftCreationTime),
                modificado: ticks(d.ftLastWriteTime),
            });
            // SAFETY: `asa` sigue abierta hasta que se suelta el listado.
            self.queda = unsafe { FindNextFileW(self.asa, &mut self.dato) }.is_ok();
            if v.is_some() {
                return v;
            }
        }
        None
    }
}

impl Drop for Listado {
    fn drop(&mut self) {
        // SAFETY: es nuestra y solo se cierra aquí.
        let _ = unsafe { FindClose(self.asa) };
    }
}

pub(crate) const NADA: u32 = u32::MAX;

pub(crate) struct CarpetaVista {
    /// `NADA` en las raíces.
    pub padre: u32,
    /// En las raíces, la ruta entera.
    pub nombre: IdTexto,
    pub en_linea: bool,
}

pub(crate) struct ArchivoVisto {
    pub carpeta: u32,
    pub nombre: IdTexto,
    pub tam: u64,
    pub modificada: i64,
    pub creada: i64,
    pub nube: bool,
}

/// Lo que hay en las carpetas de música, aún sin ordenar ni mirar etiquetas.
pub struct Recorrido {
    /// Las configuradas, ya sin repetidas ni metidas unas en otras (existan o no).
    pub raices: Vec<String>,
    pub(crate) textos: Textos,
    pub(crate) carpetas: Vec<CarpetaVista>,
    pub(crate) archivos: Vec<ArchivoVisto>,
    /// Nombres que no son Unicode válido (Windows los admite): en los textos van con «�», y aquí el de verdad.
    pub(crate) raros: HashMap<(u32, IdTexto), OsString>,
}

impl Recorrido {
    pub fn canciones(&self) -> usize {
        self.archivos.len()
    }
}

/// Recorre las carpetas de música; las que no existen se saltan. `sigue` recibe cuántas canciones van y dice si continuar
/// (`false` lo cancela, y el resultado es `None`).
pub fn recorrer(raices: &[String], en_linea: &dyn EnLinea, sigue: &mut dyn FnMut(usize) -> bool) -> Option<Recorrido> {
    let mut r = Recorrido {
        raices: limpiar(raices),
        textos: Textos::nuevos(1024),
        carpetas: Vec::new(),
        archivos: Vec::new(),
        raros: HashMap::new(),
    };
    for raiz in r.raices.clone() {
        let linea = en_linea.es_raiz(&raiz);
        let camino = del_disco(&raiz);
        if !linea && !camino.is_dir() {
            continue;
        }
        let id = r.carpetas.len() as u32;
        let nombre = r.textos.poner(&raiz);
        r.carpetas.push(CarpetaVista { padre: NADA, nombre, en_linea: linea });
        if linea {
            r.de_la_nube(id, &raiz, en_linea);
            if !sigue(r.archivos.len()) {
                return None;
            }
        } else {
            r.del_disco(id, &camino, sigue)?;
        }
    }
    Some(r)
}

impl Recorrido {
    fn texto(&mut self, carpeta: u32, nombre: &std::ffi::OsStr) -> IdTexto {
        match nombre.to_str() {
            Some(s) => self.textos.poner(s),
            None => {
                let id = self.textos.poner(&nombre.to_string_lossy());
                self.raros.insert((carpeta, id), nombre.to_os_string());
                id
            }
        }
    }

    fn del_disco(&mut self, raiz: u32, camino: &Path, sigue: &mut dyn FnMut(usize) -> bool) -> Option<()> {
        // por delante, las que faltan por mirar: en un disco mecánico, seguir por la última encontrada evita ir y venir
        let mut faltan = vec![(raiz, camino.to_path_buf(), 0u16)];
        while let Some((id, dir, hondo)) = faltan.pop() {
            if !sigue(self.archivos.len()) {
                return None;
            }
            // sin permiso para entrar: se sigue con las demás
            let Some(l) = Listado::abrir(&dir) else { continue };
            for v in l.filter(|v| v.atributos & OCULTO_O_SISTEMA == 0) {
                if v.atributos & CARPETA != 0 {
                    if hondo < HONDO {
                        let nombre = self.texto(id, &v.nombre);
                        let hija = self.carpetas.len() as u32;
                        self.carpetas.push(CarpetaVista { padre: id, nombre, en_linea: false });
                        faltan.push((hija, dir.join(&v.nombre), hondo + 1));
                    }
                } else if es_de(&v.nombre.to_string_lossy(), &AUDIO) {
                    let nombre = self.texto(id, &v.nombre);
                    self.archivos.push(ArchivoVisto {
                        carpeta: id,
                        nombre,
                        tam: v.tam,
                        modificada: v.modificado,
                        creada: v.creado,
                        nube: solo_en_la_nube(v.atributos),
                    });
                }
            }
        }
        Some(())
    }

    fn de_la_nube(&mut self, raiz: u32, ruta: &str, en_linea: &dyn EnLinea) {
        let mut hijas: HashMap<(u32, String), u32> = HashMap::new();
        for a in en_linea.audios(ruta) {
            let Some(dentro) = crate::texto::tras_inicio(&a, ruta) else { continue };
            let mut partes = dentro.split(['\\', '/']).filter(|p| !p.is_empty()).peekable();
            let mut dir = raiz;
            while let Some(p) = partes.next() {
                let nombre = self.textos.poner(p);
                if partes.peek().is_none() {
                    self.archivos.push(ArchivoVisto { carpeta: dir, nombre, tam: 0, modificada: 0, creada: 0, nube: false });
                    break;
                }
                let madre = dir;
                dir = *hijas.entry((madre, clave(p))).or_insert_with(|| {
                    self.carpetas.push(CarpetaVista { padre: madre, nombre, en_linea: true });
                    self.carpetas.len() as u32 - 1
                });
            }
        }
    }
}
