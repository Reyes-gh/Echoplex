//! De dónde sale una canción: un archivo del PC o un flujo cualquiera (en línea, según baja de la red).

use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

/// Los bytes de una canción. `read` puede esperar (a la red); quien pueda esperar debe dar un [`Corte`].
pub trait Flujo: Read + Seek + Send {
    fn largo(&self) -> u64;
    /// Para cortar desde otro hilo una lectura que está esperando.
    fn corte(&self) -> Option<Arc<dyn Corte>> {
        None
    }
}

/// Corta las lecturas de un [`Flujo`] desde cualquier hilo.
pub trait Corte: Send + Sync {
    /// Si hay una lectura esperando, la corta (falla); las siguientes pueden fallar también: se abrirá otro flujo.
    fn interrumpir(&self);
    /// Se va a cerrar: ni la lectura en curso ni las siguientes esperan ya.
    fn cancelar(&self);
    /// ¿Falló o se cortó alguna lectura? El decodificador que lo lee ya no es de fiar.
    fn roto(&self) -> bool;
}

/// Abre el flujo de una canción, las veces que haga falta (al saltar hacia atrás se vuelve a abrir). Se llama desde hilos de
/// fondo: puede tardar.
pub trait Abridor: Send + Sync {
    fn abrir(&self) -> io::Result<Box<dyn Flujo>>;
    /// Nombre de archivo, por si el decodificador necesita la extensión.
    fn nombre(&self) -> &str {
        ""
    }
    /// Ha pasado a ser la que suena (las demás en línea pueden dejar de bajar).
    fn enfocar(&self) {}
}

#[derive(Clone)]
pub enum Origen {
    Archivo(Arc<Path>),
    Flujo(Arc<dyn Abridor>),
}

impl Origen {
    pub fn archivo(ruta: impl AsRef<Path>) -> Self {
        Origen::Archivo(ruta.as_ref().into())
    }

    pub(crate) fn enfocar(&self) {
        if let Origen::Flujo(a) = self {
            a.enfocar();
        }
    }
}

/// Un archivo suelto como [`Flujo`]. El largo se mira una vez, al abrirlo.
pub struct FlujoArchivo {
    archivo: std::fs::File,
    largo: u64,
}

impl FlujoArchivo {
    pub fn abrir(ruta: &Path) -> io::Result<Self> {
        // sin bloquearlo: que se pueda borrar o renombrar mientras suena
        let archivo = std::fs::File::open(ruta)?;
        let largo = archivo.metadata()?.len();
        Ok(Self { archivo, largo })
    }
}

impl Read for FlujoArchivo {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.archivo.read(buf)
    }
}

impl Seek for FlujoArchivo {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.archivo.seek(pos)
    }
}

impl Flujo for FlujoArchivo {
    fn largo(&self) -> u64 {
        self.largo
    }
}

/// Bytes en memoria como [`Flujo`] (pruebas y trozos pequeños).
pub struct FlujoMemoria(pub io::Cursor<Arc<[u8]>>);

impl Read for FlujoMemoria {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl Seek for FlujoMemoria {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0.seek(pos)
    }
}

impl Flujo for FlujoMemoria {
    fn largo(&self) -> u64 {
        self.0.get_ref().len() as u64
    }
}

/// Los flujos abiertos de una canción (el que suena, el que se está reabriendo…), para poder cortarlos todos a la vez. Lo
/// que se abra después de cancelar nace cortado.
#[derive(Default)]
pub struct Freno {
    cancelado: AtomicBool,
    abiertos: Mutex<Vec<Weak<dyn Corte>>>,
}

impl Freno {
    pub fn cancelado(&self) -> bool {
        self.cancelado.load(Ordering::SeqCst)
    }

    fn vigilar(&self, corte: &Arc<dyn Corte>) {
        if let Ok(mut lista) = self.abiertos.lock() {
            lista.retain(|c| c.strong_count() > 0);
            lista.push(Arc::downgrade(corte));
        }
        if self.cancelado() {
            corte.cancelar();
        }
    }

    /// Se queda con lo que vigilaba el otro, que ya no puede cortarlo (la siguiente, al pasar a la sesión que suena).
    pub(crate) fn adoptar(&self, otro: &Freno) {
        let suyos = otro.abiertos.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default();
        suyos.iter().filter_map(Weak::upgrade).for_each(|c| self.vigilar(&c));
    }

    fn cada_uno(&self, f: impl Fn(&dyn Corte)) {
        // fuera del cerrojo: cortar es de la app y puede tardar algo
        let lista: Vec<_> = match self.abiertos.lock() {
            Ok(l) => l.iter().filter_map(Weak::upgrade).collect(),
            Err(_) => return,
        };
        lista.iter().for_each(|c| f(c.as_ref()));
    }

    pub fn cancelar(&self) {
        self.cancelado.store(true, Ordering::SeqCst);
        self.cada_uno(|c| c.cancelar());
    }

    pub fn interrumpir(&self) {
        self.cada_uno(|c| c.interrumpir());
    }
}

/// Abre el origen y deja su corte apuntado en el freno.
pub(crate) fn abrir_flujo(origen: &Origen, freno: &Freno) -> io::Result<(Box<dyn Flujo>, Option<Arc<dyn Corte>>)> {
    let flujo: Box<dyn Flujo> = match origen {
        Origen::Archivo(ruta) => Box::new(FlujoArchivo::abrir(ruta)?),
        Origen::Flujo(a) => a.abrir()?,
    };
    let corte = flujo.corte();
    if let Some(c) = &corte {
        freno.vigilar(c);
    }
    Ok((flujo, corte))
}

/// Lee hasta llenar `buf` o llegar al final.
pub(crate) fn leer_todo(f: &mut dyn Flujo, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}
