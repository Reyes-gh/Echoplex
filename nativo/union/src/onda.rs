//! La forma de onda de la que suena, para la barra de progreso: la guardada o, si no la hay, calculada sin prisa y guardada.

use crate::nucleo::{Nucleo, hilo};
use audio::analisis::{Que, analizar, ceder};
use audio::onda;
use audio::origen::{Freno, Origen};
use datos::cancion::marca;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

/// Cuál se quiere: al pedir otra (o ninguna) se deja la que se estaba calculando.
static TURNO: AtomicU64 = AtomicU64::new(0);

impl Nucleo {
    /// Deja la que se esté calculando.
    pub fn sin_onda(&self) {
        TURNO.fetch_add(1, SeqCst);
    }

    /// La de esa canción, por `sale` y en otro hilo. Las de la nube y las de carpetas en línea no la llevan.
    pub fn onda(self: &Arc<Self>, i: u32, sale: impl FnOnce(Vec<u8>) + Send + 'static) {
        let turno = TURNO.fetch_add(1, SeqCst) + 1;
        let (ruta, camino, c) = {
            let b = self.biblioteca();
            let c = *b.cancion(i);
            if c.es(marca::EN_LINEA) || c.es(marca::NUBE) {
                return;
            }
            (b.ruta(i), b.camino(i), c)
        };
        let n = self.clone();
        hilo("forma de onda", move || {
            let dir = Path::new(&n.dir);
            let (tam, fecha) = (c.tam as i64, c.modificada);
            if let Some(o) = onda::leer(dir, &ruta, tam, fecha) {
                return sale(o);
            }
            let que = Que { onda: true, ..Default::default() };
            let r = analizar(&Origen::archivo(&camino), que, &Freno::default(), || {
                ceder(n.en_fondo.load(SeqCst));
                !n.cerrado.load(SeqCst) && TURNO.load(SeqCst) == turno
            });
            if let Some(o) = r.ok().and_then(|a| a.onda) {
                // sin guardar: se volverá a calcular
                let _ = onda::guardar(dir, &ruta, tam, fecha, &o);
                sale(o);
            }
        });
    }
}
