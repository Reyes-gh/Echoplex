//! Un mapa por ruta sin distinguir mayúsculas (como los de la versión en C#) y la escritura segura de archivos.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;

/// Una ruta que se compara sin mirar mayúsculas, letra a letra (como OrdinalIgnoreCase de .NET).
#[repr(transparent)]
struct Igual(str);

impl Igual {
    fn de(s: &str) -> &Self {
        // SAFETY: es repr(transparent) sobre str
        unsafe { &*(s as *const str as *const Self) }
    }
    fn letras(&self) -> impl Iterator<Item = char> + '_ {
        self.0.chars().map(|c| {
            let mut m = c.to_uppercase();
            // las que se convierten en varias letras (ß) se quedan como están
            match (m.next(), m.next()) {
                (Some(u), None) => u,
                _ => c,
            }
        })
    }
}

impl PartialEq for Igual {
    fn eq(&self, o: &Self) -> bool {
        self.0 == o.0 || self.letras().eq(o.letras())
    }
}
impl Eq for Igual {}
impl Hash for Igual {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.letras().for_each(|c| h.write_u32(c as u32));
    }
}

struct Clave(Box<str>);
impl Borrow<Igual> for Clave {
    fn borrow(&self) -> &Igual {
        Igual::de(&self.0)
    }
}
impl PartialEq for Clave {
    fn eq(&self, o: &Self) -> bool {
        Igual::de(&self.0) == Igual::de(&o.0)
    }
}
impl Eq for Clave {}
impl Hash for Clave {
    fn hash<H: Hasher>(&self, h: &mut H) {
        Igual::de(&self.0).hash(h)
    }
}

pub(crate) struct MapaRutas<T>(HashMap<Clave, T>);

impl<T> Default for MapaRutas<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<T> MapaRutas<T> {
    pub fn buscar(&self, ruta: &str) -> Option<&T> {
        self.0.get(Igual::de(ruta))
    }
    pub fn quitar(&mut self, ruta: &str) -> Option<T> {
        self.0.remove(Igual::de(ruta))
    }
    pub fn poner(&mut self, ruta: &str, v: T) {
        self.0.insert(Clave(ruta.into()), v);
    }
    pub fn todas(&self) -> impl Iterator<Item = (&str, &T)> {
        self.0.iter().map(|(k, v)| (&*k.0, v))
    }
}

/// Escribe a un temporal y le cambia el nombre: si se va la luz a medias, queda el de antes.
pub(crate) fn escribir(archivo: &Path, datos: &[u8]) -> std::io::Result<()> {
    if let Some(carpeta) = archivo.parent() {
        std::fs::create_dir_all(carpeta)?;
    }
    let mut tmp = archivo.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, datos)?;
    std::fs::rename(&tmp, archivo)
}
