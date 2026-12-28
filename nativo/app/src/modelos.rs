//! Lo que lee el diseño: canciones, filas, tarjetas y listas. Todo se pregunta cuando se pinta; aquí no se copia nada.
use crate::app::{App, app};
use datos::cancion::marca;
use datos::paginas::{Tarjeta, Tipo};
use motor::arbol::{Lista, Modelo, V};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

pub fn t(s: impl AsRef<str>) -> V {
    V::Txt(s.as_ref().into())
}
pub fn num(n: impl Into<f64>) -> V {
    V::Num(n.into())
}

/// Un dato de valores fijos.
pub struct Dato(pub &'static str, pub Vec<(&'static str, V)>);
impl Modelo for Dato {
    fn tipo(&self) -> &str {
        self.0
    }
    fn dame(&self, p: &str) -> V {
        self.1.iter().find(|x| x.0 == p).map_or(V::Nada, |x| x.1.clone())
    }
}
pub fn dato(tipo: &'static str, v: Vec<(&'static str, V)>) -> V {
    V::Modelo(Rc::new(Dato(tipo, v)))
}

pub struct Lst(pub Vec<V>);
impl Lista for Lst {
    fn cuantos(&self) -> usize {
        self.0.len()
    }
    fn elemento(&self, i: usize) -> V {
        self.0[i].clone()
    }
}
pub fn lista(v: Vec<V>) -> V {
    V::Lista(Rc::new(Lst(v)))
}
/// Como en C#: una lista vacía, para «no hay».
pub fn lista_o_nada(v: Vec<V>) -> V {
    if v.is_empty() { V::Nada } else { lista(v) }
}

pub fn propiedad(glifo: &str, etiqueta: &str, valor: impl AsRef<str>) -> V {
    dato("PropertyItem", vec![("Glyph", t(glifo)), ("Label", t(etiqueta)), ("Value", t(valor))])
}

/// Una canción de la biblioteca.
pub struct Cancion(pub u32);
impl Modelo for Cancion {
    fn tipo(&self) -> &str {
        "Song"
    }
    fn dame(&self, p: &str) -> V {
        let a = app();
        if p == "N" {
            return num(self.0);
        }
        a.con_biblioteca(|b| {
            if self.0 as usize >= b.len() {
                return V::Nada;
            }
            let c = b.cancion(self.0);
            match p {
                "Title" => t(b.titulo(self.0)),
                "Artist" => t(b.artista(self.0)),
                "Album" => t(b.album(self.0)),
                "DurationText" => t(if c.ms > 0 { datos::cancion::tiempo(c.ms as u64) } else { String::new() }),
                "Format" => t(b.formato(self.0)),
                "IsCloud" => c.es(marca::NUBE).into(),
                "IsCurrent" => (a.actual.get() == Some(self.0)).into(),
                "IsFavorite" => c.es(marca::FAVORITA).into(),
                "BpmText" => t(match c.bpm() {
                    0 => String::new(),
                    n => n.to_string(),
                }),
                "BpmTip" => t(c.bpm_ayuda()),
                "BpmLoading" => c.bpm_cargando().into(),
                "BpmDoubtful" => c.bpm_dudoso().into(),
                _ => V::Nada,
            }
        })
    }
}

/// Una fila de la tabla. `numero`: el que se enseña.
pub struct Fila {
    pub cancion: Rc<Cancion>,
    pub indice: u32,
    pub numero: u32,
    pub extra: Option<Rc<str>>,
}
impl Modelo for Fila {
    fn tipo(&self) -> &str {
        "SongRow"
    }
    fn dame(&self, p: &str) -> V {
        match p {
            "Song" => V::Modelo(self.cancion.clone()),
            "Index" => num(self.indice),
            "Number" => num(self.numero),
            "Extra" => self.extra.clone().map_or(V::Nada, V::Txt),
            "N" => num(self.cancion.0),
            _ => V::Nada,
        }
    }
}
pub fn fila(n: u32, indice: u32) -> V {
    V::Modelo(Rc::new(Fila { cancion: Rc::new(Cancion(n)), indice, numero: indice + 1, extra: None }))
}

/// Las filas de una lista larga se crean al verse y duran mientras se vean.
#[derive(Default)]
pub struct Hechas<T>(RefCell<HashMap<usize, Weak<T>>>);
impl<T> Hechas<T> {
    pub fn nuevas() -> Self {
        Self(RefCell::new(HashMap::new()))
    }
    pub fn dame(&self, i: usize, hace: impl FnOnce() -> T) -> Rc<T> {
        let mut m = self.0.borrow_mut();
        if let Some(x) = m.get(&i).and_then(Weak::upgrade) {
            return x;
        }
        if m.len() > 512 {
            m.retain(|_, w| w.strong_count() > 0);
        }
        let x = Rc::new(hace());
        m.insert(i, Rc::downgrade(&x));
        x
    }
}

pub fn glifo_de(q: Tipo) -> &'static str {
    match q {
        Tipo::Carpeta => "\u{E8B7}",
        Tipo::Album => "\u{E93C}",
        Tipo::Artista => "\u{E77B}",
        Tipo::Playlist => "\u{E90B}",
        Tipo::Cancion | Tipo::Toda | Tipo::Genero => "\u{E8D6}",
        Tipo::Favoritas => "\u{EB52}",
        Tipo::Historial => "\u{E81C}",
        Tipo::Recientes => "\u{E710}",
    }
}

/// Una tarjeta de una galería, de Inicio o de la búsqueda.
pub struct Ficha(pub Tarjeta);
impl Ficha {
    pub fn contexto(&self) -> Option<String> {
        let c = &self.0.clave;
        Some(match self.0.tipo {
            Tipo::Carpeta => format!("folder:{c}"),
            Tipo::Album => format!("album:{c}"),
            Tipo::Artista => format!("artist:{c}"),
            Tipo::Genero => format!("genre:{c}"),
            Tipo::Playlist => format!("playlist:{c}"),
            Tipo::Favoritas => "favorites".into(),
            Tipo::Toda => format!("folder:{}", datos::biblioteca::RUTA_TODA),
            Tipo::Historial => "history".into(),
            Tipo::Recientes => "recent".into(),
            Tipo::Cancion => return None,
        })
    }
    fn tapa(&self, a: &App) -> V {
        let c = &self.0;
        match c.tipo {
            Tipo::Carpeta => a.tapa('f', 320, &c.clave),
            Tipo::Playlist => a.tapa('p', 320, &c.clave),
            _ => match c.cancion {
                Some(n) => a.con_biblioteca(|b| if (n as usize) < b.len() { a.tapa('s', 320, &b.ruta(n)) } else { V::Nada }),
                None => V::Nada,
            },
        }
    }
}
impl Modelo for Ficha {
    fn tipo(&self) -> &str {
        "CardVm"
    }
    fn dame(&self, p: &str) -> V {
        match p {
            "Title" => t(&self.0.titulo),
            "Subtitle" => t(&self.0.subtitulo),
            "Glyph" => t(glifo_de(self.0.tipo)),
            "Cover" => self.tapa(app()),
            // para los avisos: a dónde lleva
            "Contexto" => self.contexto().map_or(V::Nada, t),
            "N" => match (self.0.tipo, self.0.cancion) {
                (Tipo::Cancion, Some(n)) => num(n),
                _ => V::Nada,
            },
            _ => V::Nada,
        }
    }
}
pub fn ficha(x: Tarjeta) -> V {
    V::Modelo(Rc::new(Ficha(x)))
}

/// Algo de un menú. `accion`: su número en [`App::acciones`].
pub fn raya() -> V {
    dato("Separator", vec![])
}
