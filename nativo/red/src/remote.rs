//! Un archivo en internet leído por trozos, como un servicio de streaming: lo leído se guarda en memoria y nunca en el
//! disco. Para reproducir se usa una sola descarga continua (Drive tarda 1–2 s en empezar a servir cada petición, así que
//! pedir trozo a trozo se come ese tiempo una y otra vez): suena en cuanto llega el primer trozo y la misma conexión sigue
//! trayendo el resto. Al saltar lejos, la descarga sigue desde allí. Para leer etiquetas se piden solo los trozos que hagan
//! falta.

use crate::cancel::{Cancel, lock, spawn, wait_until};
use crate::http::{Request, Response};
use crate::net::{Net, pause};
use crate::text::{eq_ic, extension};
use crate::NetError;
use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Leer el final (etiquetas al final del archivo) no mueve la descarga continua.
const TAIL_BLOCKS: u64 = 2;
const TAIL_FORMATS: [&str; 8] = [".mp3", ".m4a", ".mp4", ".aac", ".alac", ".wma", ".ogg", ".opus"];

// Límites para no quedarse esperando a una conexión muerta: lo que puede tardar en llegar algo (cada lectura, no el archivo
// entero), en responder a una petición y en total mientras la canción suena
const IDLE_LIMIT: Duration = Duration::from_secs(12);
const STREAM_ANSWER_LIMIT: Duration = Duration::from_secs(15);
const ANSWER_LIMIT: Duration = Duration::from_secs(30);
const PATIENCE: Duration = Duration::from_secs(45);

type Block = Arc<Vec<u8>>;

struct State {
    /// A dónde se piden los trozos: la dirección final tras las redirecciones (algunos servidores mandan a otro en cada
    /// petición; así solo se sigue la redirección una vez).
    fetch_url: String,
    blocks: HashMap<u64, Block>,
    /// Trozos sueltos que se están pidiendo ahora (quien los necesite espera a esa petición en vez de repetirla).
    inflight: HashMap<u64, u64>,
    next_fetch: u64,
    /// La descarga continua en marcha.
    stream: Option<Stream>,
    /// Ventana de descarga de la que aún no suena (la siguiente, preparada): solo se baja hasta tantos trozos por delante de
    /// lo leído, no la canción entera. 0 = sin límite (la que suena).
    ahead: u64,
    max_read: Option<u64>,
}

/// La descarga continua: desde qué trozo empezó, cuál es el siguiente que traerá y cómo pararla.
struct Stream {
    ct: Cancel,
    id: u64,
    start: u64,
    next: u64,
}

pub struct RemoteFile {
    net: Arc<Net>,
    url: String,
    name: String,
    len: u64,
    block: u64,
    playback: bool,
    ct: Cancel,
    readers: AtomicUsize,
    st: Mutex<State>,
    cv: Condvar,
}

/// Cómo abrir un archivo.
#[derive(Clone, Copy)]
pub struct OpenOptions {
    /// Tamaño de cada trozo: grande para reproducir, pequeño para leer etiquetas.
    pub block: usize,
    /// Sigue trayendo el resto en segundo plano por la misma conexión.
    pub stream: bool,
    pub playback: bool,
    pub ahead: u64,
}

impl Default for OpenOptions {
    fn default() -> Self {
        OpenOptions { block: 64 * 1024, stream: false, playback: false, ahead: 0 }
    }
}

impl RemoteFile {
    /// Pide desde el principio y vuelve en cuanto llega el primer trozo.
    pub fn open(net: &Arc<Net>, url: &str, name: &str, opt: OpenOptions, ct: &Cancel, until: Option<Instant>) -> Result<Arc<RemoteFile>, NetError> {
        let clock = Instant::now();
        let limit = clock + ANSWER_LIMIT;
        let limit = until.map_or(limit, |u| u.min(limit));
        let first = opt.block;
        let range = if opt.stream { "bytes=0-".to_owned() } else { format!("bytes=0-{}", first - 1) };
        let opened = Self::request(net, url, range, ct, limit).and_then(|mut resp| {
            let start = read_all(&mut resp, first, until)?;
            Ok((resp, start))
        });
        let (mut resp, start) = match opened {
            Err(NetError::Timeout) => return Err(NetError::msg("la carpeta en línea no responde")),
            other => other?,
        };
        let len = match resp.status {
            206 => resp.range_total(),
            200 => resp.content_length(),
            _ => None,
        }
        .unwrap_or(start.len() as u64);
        let got = start.len() as u64;
        let file = Arc::new(RemoteFile {
            net: net.clone(),
            url: url.to_owned(),
            name: name.to_owned(),
            len,
            block: opt.block as u64,
            playback: opt.playback,
            ct: Cancel::new(),
            readers: AtomicUsize::new(0),
            st: Mutex::new(State {
                fetch_url: resp.url.to_string(),
                blocks: HashMap::new(),
                inflight: HashMap::new(),
                next_fetch: 0,
                stream: None,
                ahead: opt.ahead,
                max_read: None,
            }),
            cv: Condvar::new(),
        });
        file.store(0, start);
        net.trace(|| {
            format!(
                "{name}: abrir · primeros {} KB de {} KB en {} ms{}{}",
                got / 1024,
                len / 1024,
                clock.elapsed().as_millis(),
                if resp.status == 206 { "" } else { " (el servidor no da trozos)" },
                if opt.stream { " · sigue bajando" } else { "" }
            )
        });
        if opt.stream && got < len {
            let mut st = lock(&file.st);
            let (sct, id) = file.begin_stream(&mut st, got / file.block);
            drop(st);
            resp.cancel_with(&sct);
            let f = file.clone();
            if !spawn("descarga", move || f.run_stream(resp, got, sct, id, clock)) {
                file.end_stream(id);
            }
        }
        Ok(file)
    }

    /// Pide un trozo y traduce lo que conteste mal el servidor.
    fn request(net: &Net, url: &str, range: String, ct: &Cancel, until: Instant) -> Result<Response, NetError> {
        let resp = net.send_online(Request::get(url).header("Range", range), ct, Some(until))?;
        let bad = |t: &str| Err(NetError::Message(t.into(), Some(resp.status)));
        match resp.status {
            404 => bad("el archivo ya no está en la carpeta en línea"),
            401 | 403 => bad("no hay permiso para leer el archivo (¿la carpeta sigue compartida?)"),
            429 => bad("el servidor pide esperar un poco (demasiadas descargas seguidas)"),
            _ if !resp.ok() => Err(NetError::Status(resp.status)),
            _ if resp.media_type().as_deref() == Some("text/html") => {
                Err(NetError::msg("el servidor devolvió una página en vez del archivo (¿cuota de descargas de Drive agotada?)"))
            }
            _ => Ok(resp),
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }
    /// Nombre para el registro (el del archivo en la carpeta en línea).
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn len(&self) -> u64 {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn block_size(&self) -> u64 {
        self.block
    }
    /// ¿Lo está leyendo alguien? (entonces no se cierra para dejar sitio a otros)
    pub fn in_use(&self) -> bool {
        self.readers.load(Ordering::Acquire) > 0
    }
    /// Lo que ocupa ahora mismo en memoria.
    pub fn memory(&self) -> usize {
        lock(&self.st).blocks.values().map(|b| b.len()).sum()
    }

    fn block_count(&self) -> u64 {
        self.len.div_ceil(self.block)
    }

    fn store(&self, offset: u64, data: Vec<u8>) {
        let whole = |pos: u64, len: u64| len == self.block || pos + len >= self.len;
        let mut st = lock(&self.st);
        if offset.is_multiple_of(self.block) && data.len() as u64 <= self.block {
            // lo normal: un trozo justo, que se guarda sin copiarlo
            if whole(offset, data.len() as u64) {
                st.blocks.entry(offset / self.block).or_insert_with(|| Arc::new(data));
            }
        } else {
            for (i, part) in data.chunks(self.block as usize).enumerate() {
                let pos = offset + i as u64 * self.block;
                // solo trozos alineados y enteros (o el último): los demás se volverán a pedir
                if pos.is_multiple_of(self.block) && whole(pos, part.len() as u64) {
                    st.blocks.entry(pos / self.block).or_insert_with(|| Arc::new(part.to_vec()));
                }
            }
        }
        drop(st);
        self.cv.notify_all(); // quien esperaba un trozo mira si ya llegó
    }

    fn wait<'a>(&self, st: MutexGuard<'a, State>, time: Option<Duration>) -> MutexGuard<'a, State> {
        wait_until(&self.cv, st, time.map(|t| Instant::now() + t)).0
    }

    // ---------- descarga continua ----------

    fn begin_stream(&self, st: &mut State, from: u64) -> (Cancel, u64) {
        if let Some(old) = &st.stream {
            old.ct.cancel();
        }
        let ct = Cancel::linked(&[&self.ct]);
        st.next_fetch += 1;
        let id = st.next_fetch;
        st.stream = Some(Stream { ct: ct.clone(), id, start: from, next: from });
        (ct, id)
    }

    fn end_stream(&self, id: u64) {
        let mut st = lock(&self.st);
        if st.stream.as_ref().is_some_and(|s| s.id == id) {
            st.stream = None; // quien espera un trozo ve que ya no viene y lo pide
        }
        drop(st);
        self.cv.notify_all();
    }

    /// Empieza (o mueve) la descarga continua para que cubra el trozo `index` y lo que sigue.
    pub fn ensure_stream_from(self: &Arc<Self>, index: u64) {
        let (from, ct, id) = {
            let mut st = lock(&self.st);
            if st.stream.as_ref().is_some_and(|s| !s.ct.is_cancelled() && index >= s.start && index <= s.next + 16) {
                return; // ya viene
            }
            let mut from = index;
            while from < self.block_count() && st.blocks.contains_key(&from) {
                from += 1;
            }
            if from >= self.block_count() || self.ct.is_cancelled() {
                return; // ya está todo
            }
            let (ct, id) = self.begin_stream(&mut st, from);
            (from, ct, id)
        };
        self.cv.notify_all(); // la que se ha parado puede estar en pausa
        let me = self.clone();
        let position = from * self.block;
        if !spawn("descarga", move || me.resume_stream(position, ct, id)) {
            self.end_stream(id);
        }
    }

    fn resume_stream(self: Arc<Self>, position: u64, ct: Cancel, id: u64) {
        let clock = Instant::now();
        let url = lock(&self.st).fetch_url.clone();
        match Self::request(&self.net, &url, format!("bytes={position}-"), &ct, clock + STREAM_ANSWER_LIMIT) {
            Ok(resp) if resp.status == 206 => {
                self.net.trace(|| format!("{}: sigue bajando desde {} KB (respondió en {} ms)", self.name, position / 1024, clock.elapsed().as_millis()));
                self.run_stream(resp, position, ct, id, clock);
            }
            Ok(resp) => {
                // sin trozos: viene entero desde el principio
                if let Some(s) = lock(&self.st).stream.as_mut().filter(|s| s.id == id) {
                    (s.start, s.next) = (0, 0);
                }
                self.run_stream(resp, 0, ct, id, clock);
            }
            Err(e) => {
                if !ct.is_cancelled() {
                    lock(&self.st).fetch_url = self.url.clone(); // la dirección final pudo caducar: se vuelve a la original
                    self.net.trace(|| format!("{}: no se pudo seguir bajando ({e})", self.name));
                }
                self.end_stream(id);
            }
        }
    }

    fn run_stream(self: Arc<Self>, mut resp: Response, mut position: u64, ct: Cancel, id: u64, clock: Instant) {
        let started = position;
        let result = loop {
            if position >= self.len || ct.is_cancelled() {
                break Ok(());
            }
            // la que aún no suena: espera (sin cortar la conexión) a que la lectura avance
            {
                let mut st = lock(&self.st);
                let mut paused = false;
                while st.ahead > 0 && position / self.block > st.max_read.unwrap_or(0) + st.ahead && !ct.is_cancelled() {
                    if !paused {
                        self.net.trace(|| format!("{}: preparada · pausa la descarga en {} KB hasta que suene", self.name, position / 1024));
                        paused = true;
                    }
                    st = self.wait(st, None);
                }
            }
            if ct.is_cancelled() {
                break Ok(());
            }
            let want = (self.block - position % self.block).min(self.len - position) as usize;
            match read_all(&mut resp, want, None) {
                Ok(chunk) if chunk.is_empty() => break Ok(()),
                Ok(chunk) => {
                    let n = chunk.len() as u64;
                    self.store(position, chunk);
                    position += n;
                    if let Some(s) = lock(&self.st).stream.as_mut().filter(|s| s.id == id) {
                        s.next = position / self.block;
                    }
                }
                Err(e) => break Err(e),
            }
        };
        drop(resp);
        self.end_stream(id);
        if !ct.is_cancelled() {
            self.net.trace(|| match result {
                Ok(()) => format!("{}: descarga continua terminada · {} KB en {} ms", self.name, (position - started) / 1024, clock.elapsed().as_millis()),
                Err(e) => format!("{}: se cortó la descarga continua en {} KB ({e})", self.name, position / 1024),
            });
        }
    }

    /// Otra canción pasó a sonar: se para la descarga continua y de esta solo se guarda el principio (unos trozos), para
    /// volver a ella al instante sin acumular canciones enteras en memoria.
    pub fn release(&self, keep: u64) {
        let mut st = lock(&self.st);
        st.ahead = st.ahead.max(PREPARED_AHEAD);
        st.max_read = None;
        let streaming = st.stream.take().inspect(|s| s.ct.cancel()).is_some();
        let before = st.blocks.len();
        let tail = self.block_count().saturating_sub(TAIL_BLOCKS);
        st.blocks.retain(|&i, _| i < keep || i >= tail);
        st.blocks.shrink_to_fit();
        let left = st.blocks.len();
        drop(st);
        self.cv.notify_all();
        if streaming || before != left {
            self.net.trace(|| format!("{}: ya no suena · descarga parada, se quedan {} KB en memoria", self.name, left as u64 * self.block / 1024));
        }
    }

    /// Pasa a sonar: se baja ya entera, sin ventana.
    pub fn unlimit(&self) {
        let mut st = lock(&self.st);
        if st.ahead != 0 {
            st.ahead = 0;
            drop(st);
            self.cv.notify_all();
        }
    }

    /// Se cierra: se corta todo lo que tenga en marcha y quien esté leyendo recibe un error.
    pub fn close(&self) {
        self.ct.cancel();
        lock(&self.st).blocks = HashMap::new();
        self.cv.notify_all();
    }

    // ---------- lectura ----------

    /// Lee de cualquier posición: espera a la descarga continua o, si no viene por ahí, pide el trozo. Lo ya bajado se
    /// devuelve aunque `ct` esté cancelada.
    pub fn read_at(self: &Arc<Self>, position: u64, out: &mut [u8], ct: &Cancel) -> Result<usize, NetError> {
        let mut done = 0;
        while done < out.len() && position + (done as u64) < self.len {
            let pos = position + done as u64;
            let index = pos / self.block;
            let ready = lock(&self.st).blocks.get(&index).cloned();
            let block = match ready {
                Some(b) => b,
                None => self.wait_for(index, ct)?,
            };
            let at = (pos - index * self.block) as usize;
            let Some(part) = block.get(at..).filter(|p| !p.is_empty()) else { break };
            let n = part.len().min(out.len() - done);
            out[done..done + n].copy_from_slice(&part[..n]);
            done += n;
        }
        Ok(done)
    }

    /// Despierta a quien espere en este archivo cuando se cancele su lectura.
    fn wake_on(self: &Arc<Self>, ct: &Cancel) -> crate::CancelReg {
        let me = self.clone();
        ct.on_cancel(move || {
            drop(lock(&me.st));
            me.cv.notify_all();
        })
    }

    fn check(&self, ct: &Cancel) -> Result<(), NetError> {
        if self.ct.is_cancelled() || ct.is_cancelled() { Err(NetError::Cancelled) } else { Ok(()) }
    }

    fn wait_for(self: &Arc<Self>, index: u64, ct: &Cancel) -> Result<Block, NetError> {
        let _wake = self.wake_on(ct);
        // para reproducir: lo trae la descarga continua (se empieza o se mueve aquí si hace falta); el final del archivo, que
        // a veces se mira para las etiquetas, se pide suelto para no mover la descarga
        if !self.playback {
            return self.fetch_block(index, "lectura", ct);
        }
        if index + TAIL_BLOCKS >= self.block_count() {
            return self.fetch_block(index, "final del archivo", ct);
        }
        {
            let mut st = lock(&self.st);
            if st.max_read.is_none_or(|m| index > m) {
                st.max_read = Some(index); // la ventana avanza con la lectura
                self.cv.notify_all();
            }
        }
        let clock = Instant::now();
        loop {
            self.ensure_stream_from(index);
            {
                let mut st = lock(&self.st);
                while !st.blocks.contains_key(&index) && st.stream.is_some() {
                    self.check(ct)?;
                    let waited = clock.elapsed();
                    if waited >= PATIENCE {
                        // sigue abierta pero no trae el trozo: fuera (la próxima lectura abre otra)
                        if let Some(s) = st.stream.take() {
                            s.ct.cancel();
                        }
                        break;
                    }
                    st = self.wait(st, Some(PATIENCE - waited));
                }
                if let Some(b) = st.blocks.get(&index).cloned() {
                    drop(st);
                    let ms = clock.elapsed().as_millis();
                    if ms > 40 {
                        self.net.trace(|| format!("{}: la lectura del byte {} esperó {ms} ms a la descarga", self.name, index * self.block));
                    }
                    return Ok(b);
                }
            }
            // la descarga se cortó: se pide el trozo suelto y, si tampoco (un corte de la red), se insiste un rato
            match self.fetch_block(index, "lectura", ct) {
                Err(e) if !refused(&e) && clock.elapsed() < PATIENCE && self.check(ct).is_ok() => {
                    pause(Duration::from_secs(1), &Cancel::linked(&[&self.ct, ct]), None)?;
                }
                other => return other,
            }
        }
    }

    fn fetch_block(self: &Arc<Self>, index: u64, why: &str, ct: &Cancel) -> Result<Block, NetError> {
        self.fetch(index, 4, why, ct)?;
        lock(&self.st).blocks.get(&index).cloned().ok_or_else(|| NetError::msg("no se pudo leer el archivo de la carpeta en línea"))
    }

    /// Pide el trozo y los siguientes que falten (hasta `ahead`) en una sola petición. Si alguno ya se está pidiendo, espera
    /// a esa en vez de repetirla. Cancelada, se corta la petición y no se guarda nada.
    fn fetch(self: &Arc<Self>, index: u64, ahead: u64, why: &str, ct: &Cancel) -> Result<(), NetError> {
        let (id, last) = {
            let mut st = lock(&self.st);
            loop {
                if st.blocks.contains_key(&index) {
                    return Ok(());
                }
                // espera a esa petición, o a que el trozo llegue antes por otro lado (la descarga continua)
                let Some(running) = st.inflight.get(&index).copied() else { break };
                while !st.blocks.contains_key(&index) && st.inflight.get(&index) == Some(&running) {
                    self.check(ct)?;
                    st = self.wait(st, None);
                }
                // si la otra petición falló, se intenta aquí
            }
            let mut last = index;
            while last + 1 < self.block_count() && last - index < ahead && !st.blocks.contains_key(&(last + 1)) && !st.inflight.contains_key(&(last + 1)) {
                last += 1;
            }
            st.next_fetch += 1;
            let id = st.next_fetch;
            for b in index..=last {
                st.inflight.insert(b, id);
            }
            (id, last)
        };
        let result = self.fetch_range(index, last, why, ct);
        let mut st = lock(&self.st);
        st.inflight.retain(|_, v| *v != id);
        drop(st);
        self.cv.notify_all();
        result
    }

    fn fetch_range(&self, index: u64, last: u64, why: &str, ct: &Cancel) -> Result<(), NetError> {
        let (from, to) = (index * self.block, self.len.min((last + 1) * self.block) - 1);
        let ct = Cancel::linked(&[&self.ct, ct]);
        let mut attempt = 0;
        loop {
            let clock = Instant::now();
            let url = lock(&self.st).fetch_url.clone();
            let got = Self::request(&self.net, &url, format!("bytes={from}-{to}"), &ct, clock + ANSWER_LIMIT).and_then(|mut resp| {
                if resp.status == 206 {
                    let data = read_all(&mut resp, (to - from + 1) as usize, None)?;
                    self.store(from, data);
                } else {
                    // sin trozos: viene entero desde el principio, y se va guardando según llega
                    let mut pos = 0;
                    while pos < self.len {
                        let part = read_all(&mut resp, self.block.min(self.len - pos) as usize, None)?;
                        if part.is_empty() {
                            break;
                        }
                        let n = part.len() as u64;
                        self.store(pos, part);
                        pos += n;
                    }
                }
                Ok(())
            });
            if ct.is_cancelled() {
                return Err(NetError::Cancelled);
            }
            let Err(e) = got else {
                self.net.trace(|| format!("{}: {why} {from}-{to} ({} KB) en {} ms", self.name, (to - from + 1) / 1024, clock.elapsed().as_millis()));
                return Ok(());
            };
            lock(&self.st).fetch_url = self.url.clone(); // la dirección final pudo caducar: se vuelve a la original
            attempt += 1;
            if attempt == 3 {
                return Err(NetError::Message("se cortó la conexión con la carpeta en línea".into(), e.status()));
            }
            pause(Duration::from_millis(400 * attempt), &ct, None)?;
        }
    }

    /// Pide ya el final del archivo, en paralelo: algunos formatos (MP3, M4A) lo miran antes de empezar a sonar, y así esa
    /// espera se solapa con la del principio en vez de sumarse.
    pub fn prefetch_tail(self: &Arc<Self>) {
        // FLAC y WAV no lo miran: ahí sería una petición de más
        let ext = extension(&self.name);
        if self.block_count() <= TAIL_BLOCKS + 1 || !TAIL_FORMATS.iter().any(|f| eq_ic(f, ext)) {
            return;
        }
        let me = self.clone();
        spawn("final", move || {
            // si no sale, ya se pedirá si hace falta
            let _ = me.fetch(me.block_count() - TAIL_BLOCKS, TAIL_BLOCKS, "final del archivo, por adelantado", &Cancel::new());
        });
    }

    /// Lee de lo que ya se ha bajado para reproducir, sin mover la descarga de la que suena (para analizarla según llega): si
    /// el trozo aún no está, espera a que lo traiga la descarga continua o, si se cortó, a que la reproducción la reanude al
    /// llegar ahí (como hace siempre). Solo si se saltó por delante y quedó atrás un hueco que ya no se va a bajar, pide ese
    /// hueco (sin conexión, lo reintenta mientras siga sonando). Falla si la canción deja de sonar o se cancela.
    pub fn read_downloaded(self: &Arc<Self>, position: u64, out: &mut [u8], ct: &Cancel) -> Result<usize, NetError> {
        if position >= self.len || out.is_empty() {
            return Ok(0);
        }
        let index = position / self.block;
        let mut wake = None;
        let mut fetched = 0;
        let block = loop {
            {
                let mut st = lock(&self.st);
                loop {
                    if st.blocks.contains_key(&index) {
                        break;
                    }
                    if ct.is_cancelled() {
                        return Err(NetError::Cancelled);
                    }
                    // ya no es la que suena (se soltó o se cerró): lo que falta no va a llegar
                    if self.ct.is_cancelled() || st.ahead > 0 {
                        return Err(NetError::msg("la canción ya no suena"));
                    }
                    if st.stream.is_none() && self.downloaded_after(&st, index) {
                        break; // un hueco
                    }
                    if wake.is_none() {
                        drop(st);
                        wake = Some(self.wake_on(ct));
                        st = lock(&self.st);
                        continue;
                    }
                    st = self.wait(st, None);
                }
                if let Some(b) = st.blocks.get(&index) {
                    break b.clone();
                }
            }
            fetched += 1;
            if fetched > 3 {
                return Err(NetError::msg("no se pudo bajar el hueco"));
            }
            // hasta 4 MB por petición
            match self.fetch(index, 63, "hueco sin bajar, para calcular el BPM", ct) {
                Ok(()) => {}
                Err(_) if !ct.is_cancelled() => {
                    fetched = 0; // sin conexión: se vuelve a intentar dentro de un poco
                    let st = lock(&self.st);
                    drop(self.wait(st, Some(Duration::from_secs(5))));
                }
                Err(e) => return Err(e),
            }
        };
        let at = (position - index * self.block) as usize;
        let part = block.get(at..).unwrap_or(&[]);
        let n = part.len().min(out.len());
        out[..n].copy_from_slice(&part[..n]);
        Ok(n)
    }

    /// ¿Hay algo ya bajado después de este trozo? (sin contar el final del archivo, que se pide aparte)
    fn downloaded_after(&self, st: &State, index: u64) -> bool {
        let tail = self.block_count().saturating_sub(TAIL_BLOCKS);
        st.blocks.keys().any(|&b| b > index && b < tail)
    }
}

/// ¿El servidor contestó que no (ya no está, sin permiso…)? Insistir no sirve.
fn refused(e: &NetError) -> bool {
    e.is_cancelled() || e.status().is_some_and(|s| (400..500).contains(&s) && !matches!(s, 408 | 429))
}

/// Lee hasta `max` bytes (menos si se acaba). Falla si pasa [`IDLE_LIMIT`] sin llegar nada; lo que tarde en total da igual,
/// salvo que quien llama ponga su propio plazo.
fn read_all(resp: &mut Response, max: usize, until: Option<Instant>) -> Result<Vec<u8>, NetError> {
    let mut buf = vec![0u8; max];
    let mut got = 0;
    while got < max {
        let idle = Instant::now() + IDLE_LIMIT;
        let n = resp.read(&mut buf[got..], Some(until.map_or(idle, |u| u.min(idle))))?;
        if n == 0 {
            break;
        }
        got += n;
    }
    buf.truncate(got);
    Ok(buf)
}

// ======================================================================
// Flujos
// ======================================================================

fn seek_to(position: u64, len: u64, to: SeekFrom) -> u64 {
    let target = match to {
        SeekFrom::Start(p) => p as i128,
        SeekFrom::Current(d) => position as i128 + d as i128,
        SeekFrom::End(d) => len as i128 + d as i128,
    };
    target.clamp(0, len as i128) as u64
}

struct Control {
    closed: Cancel,
    /// La lectura que espera a la red ahora mismo.
    reading: Mutex<Option<Cancel>>,
    broken: AtomicBool,
}

/// Para manejar un [`RemoteStream`] desde otro hilo mientras el decodificador lo lee.
#[derive(Clone)]
pub struct StreamControl(Arc<Control>);

impl StreamControl {
    /// ¿Falló o se cortó alguna lectura? El decodificador que lo lee ya no es de fiar: hay que abrir otro.
    pub fn broken(&self) -> bool {
        self.0.broken.load(Ordering::Acquire)
    }
    /// Si hay una lectura esperando a la red, la corta (y el flujo queda roto).
    pub fn interrupt(&self) {
        let reading = lock(&self.0.reading).clone();
        if let Some(ct) = reading {
            ct.cancel();
        }
    }
    /// Se va a cerrar: ni la lectura en curso ni las siguientes esperan ya a la red.
    pub fn cancel(&self) {
        self.0.closed.cancel();
    }
}

/// Flujo de solo lectura sobre un [`RemoteFile`] (lo que necesitan el decodificador y el lector de etiquetas).
pub struct RemoteStream {
    file: Arc<RemoteFile>,
    position: u64,
    ctl: Arc<Control>,
}

impl RemoteStream {
    pub fn new(file: Arc<RemoteFile>) -> Self {
        file.readers.fetch_add(1, Ordering::AcqRel);
        RemoteStream {
            file,
            position: 0,
            ctl: Arc::new(Control { closed: Cancel::new(), reading: Mutex::new(None), broken: AtomicBool::new(false) }),
        }
    }

    pub fn control(&self) -> StreamControl {
        StreamControl(self.ctl.clone())
    }

    pub fn len(&self) -> u64 {
        self.file.len
    }

    pub fn is_empty(&self) -> bool {
        self.file.len == 0
    }

    pub fn file(&self) -> &Arc<RemoteFile> {
        &self.file
    }
}

impl Drop for RemoteStream {
    fn drop(&mut self) {
        self.file.readers.fetch_sub(1, Ordering::AcqRel);
    }
}

impl Read for RemoteStream {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        // tras un fallo, un decodificador vuelve a pedir lo mismo: que no espere otra vez entera
        if self.ctl.broken.load(Ordering::Acquire) {
            return Err(io::Error::other("la lectura se cortó"));
        }
        let index = self.position / self.file.block;
        // lo ya bajado sale directo, sin preparar nada que cortar
        let ready = lock(&self.file.st).blocks.get(&index).cloned();
        let n = if let Some(part) = ready.as_ref().and_then(|b| b.get((self.position - index * self.file.block) as usize..)).filter(|p| !p.is_empty()) {
            let n = part.len().min(out.len());
            out[..n].copy_from_slice(&part[..n]);
            n
        } else {
            let reading = Cancel::linked(&[&self.ctl.closed]);
            *lock(&self.ctl.reading) = Some(reading.clone());
            let result = self.file.read_at(self.position, out, &reading);
            *lock(&self.ctl.reading) = None;
            result.inspect_err(|_| self.ctl.broken.store(true, Ordering::Release))?
        };
        self.position += n as u64;
        Ok(n)
    }
}

impl Seek for RemoteStream {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.position = seek_to(self.position, self.file.len, to);
        Ok(self.position)
    }
}

/// Flujo de solo lectura sobre lo ya bajado de un [`RemoteFile`] que suena ([`RemoteFile::read_downloaded`]): para analizar
/// la canción según llega, sin pedir nada aparte.
pub struct DownloadedStream {
    file: Arc<RemoteFile>,
    position: u64,
    ct: Cancel,
    gave_up: bool,
}

impl DownloadedStream {
    pub fn new(file: Arc<RemoteFile>, ct: Cancel) -> Self {
        DownloadedStream { file, position: 0, ct, gave_up: false }
    }

    /// ¿Se dejó de leer antes del final? (dejó de sonar o se canceló): lo leído no es la canción entera.
    pub fn gave_up(&self) -> bool {
        self.gave_up
    }

    pub fn len(&self) -> u64 {
        self.file.len
    }

    pub fn is_empty(&self) -> bool {
        self.file.len == 0
    }

    /// Espera aquí, en el hilo de quien analiza, a tener bajado lo próximo que va a leer el decodificador: si la espera fuera
    /// dentro de la lectura, un decodificador de Windows (que usa unos pocos hilos para todo) podría parar también a la que
    /// suena.
    pub fn wait_ahead(&mut self, bytes: u64) -> io::Result<()> {
        let end = self.file.len.min(self.position + bytes);
        let mut one = [0u8];
        let mut block = self.position / self.file.block;
        while block * self.file.block < end {
            if let Err(e) = self.file.read_downloaded(block * self.file.block, &mut one, &self.ct) {
                self.gave_up = true;
                return Err(e.into());
            }
            block += 1;
        }
        Ok(())
    }
}

impl Read for DownloadedStream {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read_downloaded(self.position, out, &self.ct).inspect_err(|_| self.gave_up = true)?;
        self.position += n as u64;
        Ok(n)
    }
}

impl Seek for DownloadedStream {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.position = seek_to(self.position, self.file.len, to);
        Ok(self.position)
    }
}

// ======================================================================
// Los abiertos para sonar
// ======================================================================

const KEEP: usize = 4;
const PLAYBACK_BLOCK: usize = 64 * 1024;

/// Lo que se baja por delante de la que aún no suena: 32 trozos de 64 KB = 2 MB (para empezar y fundirse).
pub const PREPARED_AHEAD: u64 = 32;

/// Los archivos en línea abiertos para reproducir: el que suena, el siguiente (preparado de antemano o sin pausas entre
/// canciones) y algunos más. Al saltar hacia atrás (que reabre el archivo) no se vuelve a bajar nada; solo el que suena sigue
/// descargándose. Los demás se sueltan de memoria.
#[derive(Default)]
pub struct RemoteFiles {
    /// El usado más recientemente, el primero.
    open: Mutex<Vec<Arc<RemoteFile>>>,
}

impl RemoteFiles {
    /// Para reproducir: el ya abierto (o preparado) o uno nuevo, con la descarga continua en marcha.
    pub fn get(&self, net: &Arc<Net>, url: &str, name: &str, ct: &Cancel) -> Result<Arc<RemoteFile>, NetError> {
        // con ventana hasta que se diga que es la que suena (focus): la siguiente preparada no se baja entera antes de tiempo
        let cached = {
            let mut open = lock(&self.open);
            open.iter().position(|f| f.url == url).map(|i| {
                let f = open.remove(i);
                open.insert(0, f.clone());
                f
            })
        };
        if let Some(f) = cached {
            f.ensure_stream_from(0);
            return Ok(f);
        }
        // trozos de 64 KB: suena en cuanto llegan los primeros 64 KB (la cabecera); el resto sigue por la misma conexión
        let opt = OpenOptions { block: PLAYBACK_BLOCK, stream: true, playback: true, ahead: PREPARED_AHEAD };
        let file = RemoteFile::open(net, url, name, opt, ct, None)?;
        file.prefetch_tail();
        let mut dropped = Vec::new();
        {
            let mut open = lock(&self.open);
            open.insert(0, file.clone());
            // sobran los que hace más que no se usan, nunca uno que se esté leyendo (la que suena, la preparada, el móvil)
            let mut i = open.len();
            while i > 1 && open.len() > KEEP {
                i -= 1;
                if !open[i].in_use() {
                    dropped.push(open.remove(i));
                }
            }
        }
        for f in dropped {
            f.close();
        }
        Ok(file)
    }

    /// El ya abierto para reproducir, sin tocar su descarga.
    pub fn opened(&self, url: &str) -> Option<Arc<RemoteFile>> {
        lock(&self.open).iter().find(|f| f.url == url).cloned()
    }

    /// Esta es la que suena: las demás dejan de descargarse y se quedan solo con su principio.
    pub fn focus(&self, url: &str) {
        let files = lock(&self.open).clone();
        for f in files {
            if f.url == url { f.unlimit() } else { f.release(4) }
        }
    }

    /// Suelta todo lo que no se esté leyendo (al parar la música).
    pub fn close_unused(&self) {
        let unused: Vec<_> = {
            let mut open = lock(&self.open);
            let (used, unused) = std::mem::take(&mut *open).into_iter().partition(|f| f.in_use());
            *open = used;
            unused
        };
        for f in unused {
            f.close();
        }
    }
}
