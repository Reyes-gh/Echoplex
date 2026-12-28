//! Echoplex visto por el servidor del móvil. Se llama desde los hilos de sus conexiones.

use crate::Aviso;
use crate::nucleo::{Nucleo, para_red, tomar};
use crate::remuestreo::{Remuestreador, formato_mp3, saltar_a};
use ::movil::{self as m, Portada, Verso};
use audio::decodificar::{self, Lector};
use audio::mp3::CodificadorMp3;
use audio::origen::{Freno, Origen};
use audio::reproductor::Reproductor;
use datos::Biblioteca;
use datos::biblioteca::TODA;
use datos::busqueda::Consulta;
use datos::cancion::marca;
use datos::usuario::DatosUsuario;
use datos::{fechas, letras, listas};
use red::{Cancel, Listen};
use std::borrow::Cow;
use std::io;
use std::net::IpAddr;
use std::sync::{Arc, Weak};

pub(crate) struct ParaMovil(pub Weak<Nucleo>);

impl ParaMovil {
    fn nucleo(&self) -> io::Result<Arc<Nucleo>> {
        self.0.upgrade().ok_or_else(|| io::ErrorKind::NotConnected.into())
    }
}

struct Vista<'a>(&'a Arc<Nucleo>, &'a Biblioteca);

impl m::Biblioteca for Vista<'_> {
    fn version(&self) -> u64 {
        self.0.id(0) >> 32
    }
    fn canciones(&self) -> u32 {
        self.1.len() as u32
    }
    fn cancion(&self, n: u32) -> m::Ficha<'_> {
        let (b, c) = (self.1, self.1.cancion(n));
        let g = self.0.ganancias_en_bruto(b, n);
        m::Ficha {
            titulo: b.titulo(n),
            titulo_meta: b.textos.ver(c.titulo),
            artista: b.artista(n),
            de_artista: b.textos.ver(c.de_artista),
            principal: b.textos.ver(c.principal),
            album: b.album(n),
            genero: b.genero(n),
            recopilatorio: c.es(marca::RECOPILATORIO),
            por_nombre: c.es(marca::NOMBRE_ARCHIVO),
            pista: c.pista,
            disco: c.disco,
            ano: c.ano,
            ms: (c.ms > 0).then_some(c.ms),
            tam: c.tam,
            creada: c.creada,
            ganancia: g.pista,
            pico: g.pico_pista,
            ganancia_album: g.album,
            pico_album: g.pico_album,
        }
    }
    fn ruta(&self, n: u32) -> Cow<'_, str> {
        self.1.ruta(n).into()
    }
    fn relativa(&self, n: u32) -> Cow<'_, str> {
        self.1.relativa(n).into()
    }
    fn carpeta_album(&self, n: u32) -> Cow<'_, str> {
        self.1.ruta_carpeta(self.1.carpeta(self.1.cancion(n).carpeta).de_album).into()
    }
    fn buscar(&self, ruta: &str) -> Option<u32> {
        self.1.buscar(ruta)
    }
    fn raices(&self) -> Vec<Cow<'_, str>> {
        self.1.presentes().iter().map(|&c| self.1.ruta_carpeta(c).into()).collect()
    }
    fn nombre_raiz(&self, ruta: &str) -> Cow<'_, str> {
        self.1.buscar_carpeta(ruta).map_or_else(|| datos::rutas::nombre(ruta).to_owned(), |c| self.1.nombre_visible(c)).into()
    }
    fn hijas(&self, carpeta: &str) -> Vec<Cow<'_, str>> {
        let Some(c) = self.1.buscar_carpeta(carpeta) else { return Vec::new() };
        self.1.hijas(c).iter().map(|&h| self.1.ruta_carpeta(h).into()).collect()
    }
    fn canciones_en(&self, carpeta: &str) -> Cow<'_, [u32]> {
        self.1.buscar_carpeta(carpeta).filter(|c| *c != TODA).map_or(&[][..], |c| self.1.canciones_de(c)).into()
    }
    fn plegar(&self, texto: &str) -> String {
        datos::texto::plegar(texto)
    }
    fn consulta(&self, texto: &str) -> m::Puntuar<'_> {
        let q = Consulta::nueva(texto);
        Box::new(move |campos| q.puntos(campos))
    }
    fn medida_album(&self, v: &[u32]) -> Option<(f64, f64)> {
        let a = audio::sonoridad::de_album(v.iter().map(|&i| self.0.medida(self.1, i)))?;
        let e = audio::sonoridad::en_bruto(&Default::default(), None, Some(a));
        Some((e.album?, e.pico_album?))
    }
}

/// Los datos del usuario, con el cerrojo ya cogido.
struct Datos<'a> {
    n: &'a Arc<Nucleo>,
    b: &'a Biblioteca,
    u: &'a mut DatosUsuario,
    favoritas: bool,
    tocado: bool,
    r: Option<Arc<Reproductor>>,
}

impl m::Usuario for Datos<'_> {
    fn favoritas(&self) -> Box<dyn Iterator<Item = &str> + '_> {
        Box::new(self.u.favoritas())
    }
    fn es_favorita(&self, ruta: &str) -> bool {
        self.u.es_favorita(ruta)
    }
    fn poner_favorita(&mut self, ruta: &str, si: bool) {
        self.tocado = true;
        self.favoritas |= self.u.poner_favorita(ruta, si);
    }
    fn listas(&self) -> Box<dyn Iterator<Item = m::Lista<'_>> + '_> {
        Box::new(self.u.playlists().iter().map(|p| m::Lista {
            id: &p.id,
            nombre: &p.nombre,
            creada: p.creada.utc(),
            inteligente: p.reglas.is_some(),
        }))
    }
    fn canciones_de(&self, lista: &str) -> Box<dyn Iterator<Item = &str> + '_> {
        match self.u.playlist(lista) {
            Some(p) => Box::new(self.u.canciones_de(p)),
            None => Box::new(std::iter::empty()),
        }
    }
    fn crear_lista(&mut self, nombre: &str, rutas: &[String]) -> String {
        self.tocado = true;
        self.u.crear_playlist(nombre, rutas.iter().map(String::as_str), None)
    }
    fn poner_canciones(&mut self, lista: &str, rutas: &[String]) {
        self.tocado = true;
        self.u.poner_canciones(lista, rutas.iter().map(String::as_str));
    }
    fn anadir(&mut self, lista: &str, rutas: &[String]) {
        self.tocado = true;
        self.u.anadir_a_playlist(lista, rutas.iter().map(String::as_str));
    }
    fn renombrar(&mut self, lista: &str, nombre: &str) {
        self.tocado = true;
        self.u.renombrar_playlist(lista, nombre);
    }
    fn borrar(&mut self, lista: &str) {
        self.tocado = true;
        self.u.borrar_playlist(lista);
    }
    fn escucha(&self, ruta: &str) -> Option<m::Escucha> {
        self.u.escucha(ruta).map(|e| m::Escucha { veces: e.veces, ultima: e.ultima.utc() })
    }
    fn escuchada(&mut self, _: &dyn m::Biblioteca, ruta: &str, ms: i64) {
        self.tocado = true;
        self.u.apuntar_reproduccion(ruta);
        let Some(i) = self.b.buscar(ruta) else { return };
        if let Some(s) = self.b.cancion(i).segundos() {
            self.u.apuntar_segundos(ruta, s);
        }
        if let (Some(c), Some(l)) = (self.n.cuentas(), Listen::of(&para_red(self.b, i), ms / 1000)) {
            c.scrobble(l);
        }
    }
    fn sonando(&mut self, _: &dyn m::Biblioteca, ruta: &str, ms: i64) {
        let Some(i) = self.b.buscar(ruta) else { return };
        if let (Some(c), Some(l)) = (self.n.cuentas(), Listen::of(&para_red(self.b, i), ms / 1000)) {
            c.now_playing(&l);
        }
    }
    fn cola_pc(&self) -> Option<m::ColaPc> {
        let r = self.r.as_ref()?;
        let e = r.estado();
        let actual = self.n.ruta_de(e.actual?)?;
        let ultima = tomar(&self.n.oyendo).ultima;
        if ultima == 0 {
            return None;
        }
        Some(m::ColaPc {
            actual,
            posicion: r.posicion(),
            siguientes: r.cola().into_iter().chain(r.proximas()).filter_map(|id| self.n.ruta_de(id)).take(100).collect(),
            cambiada: if e.sonando { fechas::ahora_utc() } else { ultima },
        })
    }
    fn radio(&mut self, _: &dyn m::Biblioteca, semilla: &str, cuantas: usize) -> Vec<String> {
        let Some(i) = self.b.buscar(semilla) else { return Vec::new() };
        let v = listas::radio(self.b, self.u, i, &[i], cuantas, &mut tomar(&self.n.azar));
        v.into_iter().map(|i| self.b.ruta(i)).collect()
    }
}

impl m::Portadas for ParaMovil {
    fn portada(&self, de: &Portada, px: u32) -> Option<Vec<u8>> {
        self.0.upgrade()?.portada(de, px)
    }
}

impl m::Conversor for ParaMovil {
    fn abrir_conversion(&self, ruta: &str) -> io::Result<Box<dyn m::Conversion>> {
        audio::com::asegurar();
        let n = self.nucleo()?;
        let origen = if n.linea.0.is_online(ruta) {
            Origen::Flujo(Arc::new(crate::linea::AbridorRed { linea: n.linea.0.clone(), ruta: ruta.into() }))
        } else {
            Origen::archivo(datos::rutas::del_disco(ruta))
        };
        let lector = decodificar::abrir(&origen, &Freno::default()).map_err(io::Error::other)?;
        Ok(Box::new(AMp3(lector)))
    }
}

struct AMp3(Box<dyn Lector>);

impl m::Conversion for AMp3 {
    fn segundos(&self) -> f64 {
        self.0.duracion() as f64 / 1e7
    }
    fn convertir(mut self: Box<Self>, desde: f64, kbps: u32, salida: &mut dyn FnMut(&[u8]) -> io::Result<bool>) -> io::Result<()> {
        audio::com::asegurar();
        let malo = io::Error::other::<decodificar::Error>;
        let l = &mut *self.0;
        saltar_a(l, desde).map_err(malo)?;
        let mut f = formato_mp3(&l.formato());
        // el codificador de Windows no hace estéreo por debajo de 96 kbps ni mono por encima de 128 (en C# estas no se oían);
        // lo que falte hasta el tamaño anunciado lo rellena el servidor
        if kbps < 96 {
            f.canales = 1;
        }
        let kbps = if f.canales == 1 { kbps.min(128) } else { kbps };
        let mut r = Remuestreador::nuevo(l.formato(), f).map_err(malo)?;
        let mut cod = CodificadorMp3::nuevo(f.hz, f.canales, kbps).map_err(malo)?;
        let (mut pcm, mut mp3) = (Vec::new(), Vec::new());
        loop {
            pcm.clear();
            mp3.clear();
            let queda = r.seguir(l, &mut pcm).map_err(malo)?;
            cod.codificar(&pcm, &mut mp3).map_err(malo)?;
            if !queda {
                cod.acabar(&mut mp3).map_err(malo)?;
            }
            if !mp3.is_empty() && !salida(&mp3)? || !queda {
                return Ok(());
            }
        }
    }
}

impl m::Anfitrion for ParaMovil {
    fn con(&self, f: &mut dyn FnMut(&dyn m::Biblioteca, &mut dyn m::Usuario)) {
        let Some(n) = self.0.upgrade() else { return };
        let b = n.biblioteca();
        let r = tomar(&n.reproductor).clone();
        let mut u = tomar(&n.usuario);
        let mut d = Datos { n: &n, b: &b, u: &mut u, favoritas: false, tocado: false, r };
        f(&Vista(&n, &b), &mut d);
        let (favoritas, tocado) = (d.favoritas, d.tocado);
        drop(d);
        if !tocado {
            return;
        }
        drop((b, favoritas.then(|| n.cambiar_biblioteca(|b| b.aplicar_favoritas(u.favoritas())))));
        drop(u);
        n.apuntar();
        n.aviso(Aviso::Usuario);
    }

    fn letra(&self, ruta: &str) -> Option<Vec<Verso>> {
        let n = self.0.upgrade()?;
        let v = n.letra(ruta)?;
        // positivo = la letra va antes
        let desfase = datos::ajustes::de_ruta(&tomar(&n.ajustes).lyric_offsets, ruta).copied().unwrap_or(0.0);
        let mover = |ms: u32| ms as i64 - (desfase * 1000.0).round() as i64;
        Some(v.into_iter().map(|l| Verso { ms: l.ms.map(mover), texto: l.texto }).collect())
    }

    fn abrir(&self, ruta: &str) -> io::Result<Box<dyn m::Flujo>> {
        let n = self.nucleo()?;
        if n.linea.0.is_online(ruta) {
            return Ok(Box::new(n.linea.0.open_stream(ruta, &Cancel::new())?));
        }
        Ok(Box::new(std::fs::File::open(datos::rutas::del_disco(ruta))?))
    }

    fn acceso(&self, app: &str, desde: IpAddr) {
        let Some(n) = self.0.upgrade() else { return };
        let p = fechas::Fecha::ahora().partes();
        let app = if app.is_empty() { "una app" } else { app };
        n.aviso(Aviso::AccesoMovil(format!("Última conexión: {app} desde {desde}, a las {:02}:{:02}.", p.hora, p.minuto)));
    }
}

impl Nucleo {
    /// La letra: la del archivo o el `.lrc` y, si está activado, la de internet. Puede tardar.
    pub fn letra(&self, ruta: &str) -> Option<Vec<letras::Linea>> {
        let (cancion, nube) = {
            let b = self.biblioteca();
            let i = b.buscar(ruta)?;
            (para_red(&b, i), b.cancion(i).es(marca::NUBE))
        };
        let suya = letras::cargar(ruta, nube, &self.linea).filter(|v| !v.is_empty());
        if suya.is_some() || !tomar(&self.ajustes).online_lyrics {
            return suya;
        }
        let texto = self.letras.find(&cancion, &Cancel::new()).ok()?.text?;
        Some(letras::leer(&texto)).filter(|v| !v.is_empty())
    }

    /// La que da internet de esa canción, y si no se encontró, el motivo y si se puede volver a preguntar ya.
    pub fn letra_de_internet(&self, ruta: &str) -> Result<Vec<letras::Linea>, (String, bool)> {
        let nada = || ("LRCLIB tampoco tiene la letra de esta canción".to_owned(), false);
        let cancion = { let b = self.biblioteca(); para_red(&b, b.buscar(ruta).ok_or_else(nada)?) };
        let x = self.letras.find(&cancion, &Cancel::new()).map_err(|_| nada())?;
        if let Some(v) = x.text.map(|x| letras::leer(&x)).filter(|v| !v.is_empty()) {
            return Ok(v);
        }
        Err(match x.error {
            Some(e) => (e.into(), true),
            None => (if x.instrumental { "Instrumental según LRCLIB".into() } else { nada().0 }, self.letras.next_lookup(&cancion).is_some()),
        })
    }

    /// Que la letra de internet de esa canción se vuelva a preguntar.
    pub fn olvidar_letra(&self, ruta: &str) {
        let b = self.biblioteca();
        if let Some(i) = b.buscar(ruta) {
            self.letras.forget(&para_red(&b, i));
        }
    }

    // ---------- encender y apagar ----------

    fn clave_movil(self: &Arc<Self>) -> String {
        let mut a = tomar(&self.ajustes);
        if let Some(c) = a.remote_password.as_deref().and_then(datos::secreto::descifrar).filter(|c| !c.is_empty()) {
            return c;
        }
        let c = m::emparejar::nueva_clave();
        a.remote_password = datos::secreto::cifrar(&c);
        drop(a);
        self.apuntar_ajustes();
        c
    }

    /// La contraseña que hay que poner en la app del móvil (se crea la primera vez).
    pub fn contrasena_movil(self: &Arc<Self>) -> String {
        self.clave_movil()
    }

    /// Otra contraseña: los móviles conectados tendrán que poner la nueva.
    pub fn otra_contrasena_movil(self: &Arc<Self>) {
        tomar(&self.ajustes).remote_password = None;
        let clave = self.clave_movil();
        if let Some(s) = self.movil.get() {
            s.ajustar(|a| a.clave = clave);
        }
    }

    /// Enciende, apaga o reinicia el servidor según los ajustes, y dice cómo ha quedado.
    pub(crate) fn aplicar_movil(self: &Arc<Self>) {
        let a = tomar(&self.ajustes).clone();
        if !a.remote_enabled {
            if let Some(s) = self.movil.get() {
                s.parar();
            }
            return self.aviso(Aviso::Movil(None));
        }
        let clave = self.clave_movil();
        let nuevos = m::Ajustes {
            usuario: a.remote_user,
            clave,
            kbps_fuera: a.remote_away_kbps.max(0) as u32,
            datos: std::path::PathBuf::from(&self.dir),
            version: self.red.version_text(),
        };
        let s = self.movil.get_or_init(|| m::Servidor::new(Arc::new(ParaMovil(Arc::downgrade(self))), nuevos.clone()));
        s.parar();
        s.ajustar(|x| *x = nuevos);
        let puerto = a.remote_port;
        self.aviso(Aviso::Movil(Some(match s.arrancar(self.escucha, puerto as u16) {
            Ok(_) => "Activo: el móvil ya se puede conectar.".into(),
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => format!("El puerto {puerto} ya lo usa otro programa: prueba con otro."),
            Err(e) => format!("No se pudo activar: {e}"),
        })));
    }

    /// Las direcciones de este PC en la red de casa.
    pub fn direcciones_movil(&self) -> Vec<String> {
        m::emparejar::direcciones_locales().iter().map(ToString::to_string).collect()
    }

    /// Lo que lleva el QR para la app del móvil. `fuera`: la dirección de Tailscale, si la hay.
    pub fn qr_movil(self: &Arc<Self>, fuera: Option<&str>) -> String {
        let clave = self.clave_movil();
        let (usuario, puerto) = {
            let a = tomar(&self.ajustes);
            (a.remote_user.clone(), a.remote_port as u16)
        };
        let equipo = std::env::var("COMPUTERNAME").unwrap_or_default();
        m::emparejar::enlace_qr(&equipo, m::emparejar::direcciones_locales().first().copied(), puerto, fuera, &usuario, &clave)
    }
}

