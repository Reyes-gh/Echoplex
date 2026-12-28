//! Las portadas que se mandan al móvil: de una canción, de una carpeta o de una playlist, con sus mosaicos.

use crate::imagenes::{Imagen, misma, mosaico};
use crate::nucleo::{Nucleo, tomar};
use datos::biblioteca::Biblioteca;
use datos::cancion::marca;
use datos::portadas::{Candidata, sueltas, una_por_album};
use movil::Portada;

/// Un mosaico no pasa de cuatro, y se miran doce como mucho.
const EN_MOSAICO: usize = 4;
const SE_MIRAN: usize = 12;
/// La del JpegBitmapEncoder que usa el servidor en C#.
const CALIDAD: f32 = 0.88;

impl Nucleo {
    /// En JPEG, de `px` de ancho como mucho. Puede tardar (disco, internet): solo desde hilos de fondo.
    pub fn portada(&self, de: &Portada, px: u32) -> Option<Vec<u8>> {
        self.imagen(de, px)?.a_jpeg(CALIDAD)
    }

    pub fn imagen(&self, de: &Portada, px: u32) -> Option<Imagen> {
        let b = self.biblioteca();
        match de {
            Portada::Cancion(ruta) => self.de_cancion(&b, b.buscar(ruta)?, px),
            Portada::Carpeta(ruta) => self.de_carpeta(&b, b.buscar_carpeta(ruta)?, px),
            Portada::Lista(id) => {
                let v = {
                    let u = tomar(&self.usuario);
                    b.resolver(u.canciones_de(u.playlist(id)?))
                };
                let mut m = distintas(una_por_album(&b, &v).into_iter().map(|i| self.de_cancion(&b, i, px)));
                if m.len() < 2 { m.pop() } else { mosaico(&m, px) }
            }
        }
    }

    fn abrir(&self, b: &Biblioteca, c: &Candidata, px: u32) -> Option<Imagen> {
        Imagen::abrir(&self.bytes(b, c)?, px)
    }

    fn de_cancion(&self, b: &Biblioteca, i: u32, px: u32) -> Option<Imagen> {
        let elegidas = tomar(&self.portadas).clone();
        let mut sale = None;
        let hermanas = b.canciones_de(b.cancion(i).carpeta);
        elegidas.de_cancion(b, i, hermanas, false, true, &self.linea, &mut |c| {
            sale = self.abrir(b, &c, px);
            sale.is_some()
        });
        sale
    }

    /// La suya o, si no tiene, la de dentro de sus canciones.
    fn propia(&self, b: &Biblioteca, carpeta: u32, px: u32) -> Option<Imagen> {
        let elegidas = tomar(&self.portadas).clone();
        let mut sale = None;
        elegidas.de_carpeta(b, carpeta, true, &self.linea, &mut |c| {
            sale = self.abrir(b, &c, px);
            sale.is_some()
        });
        sale
    }

    /// Si tiene imagen propia, esa. Si no, y tiene varias subcarpetas, un mosaico con sus portadas distintas.
    fn de_carpeta(&self, b: &Biblioteca, carpeta: u32, px: u32) -> Option<Imagen> {
        let ruta = b.ruta_carpeta(carpeta);
        let elegidas = tomar(&self.portadas).clone();
        let hijas = b.hijas(carpeta);
        // la raíz de una carpeta en línea es una colección: una imagen suelta en ella no es su portada, salvo la que elijas tú
        let coleccion = red_raiz(self, &ruta) && elegidas.elegida(&ruta).is_none();
        let con_imagen = elegidas.archivo(&ruta, &self.linea).is_some();
        if hijas.len() < 2 || !coleccion && con_imagen {
            let suelta = if con_imagen { None } else { self.de_sueltas(b, carpeta, px) };
            return suelta.or_else(|| self.propia(b, carpeta, px));
        }
        let mut m = distintas(hijas.iter().take(SE_MIRAN).map(|h| self.propia(b, *h, px)));
        match m.len() {
            0 => self.propia(b, carpeta, px),
            1 => m.pop(),
            _ => mosaico(&m, px),
        }
    }

    /// Carpeta de canciones sueltas de varios álbumes: el mosaico de sus carátulas de dentro.
    fn de_sueltas(&self, b: &Biblioteca, carpeta: u32, px: u32) -> Option<Imagen> {
        let v = sueltas(b, carpeta, &mut |i| {
            if b.cancion(i).es(marca::EN_LINEA) {
                return Some(b.album(i).into());
            }
            datos::etiquetas::de_camino(&b.camino(i))?.album
        })?;
        let m = distintas(v.into_iter().map(|i| self.abrir(b, &Candidata::Incrustada(i), px)));
        if m.len() < 2 { None } else { mosaico(&m, px) }
    }
}

fn red_raiz(n: &Nucleo, ruta: &str) -> bool {
    n.linea.0.is_online_root(ruta)
}

/// Las que no se repiten, hasta cuatro.
fn distintas(v: impl Iterator<Item = Option<Imagen>>) -> Vec<Imagen> {
    let mut huellas: Vec<Vec<u8>> = Vec::new();
    let mut m = Vec::new();
    for i in v.flatten() {
        let Some(h) = i.huella() else { continue };
        if huellas.iter().any(|x| misma(x, &h)) {
            continue;
        }
        huellas.push(h);
        m.push(i);
        if m.len() == EN_MOSAICO {
            break;
        }
    }
    m
}
