//! Un servidor HTTP/1.1 mínimo sobre TCP, para que el móvil hable con Echoplex. Sin permisos de administrador (el de
//! Windows, http.sys, los pide para escuchar en la red). Lo justo: GET, HEAD y POST de formularios, conexiones que se
//! reutilizan y respuestas que se escriben por trozos (canciones, con saltos por rangos).
//!
//! En reposo hay un solo hilo, dormido esperando conexiones; cada conexión abierta tiene el suyo mientras dura.

use crate::cancel::{Cancel, lock};
use crate::text::{eq_ic, starts_ic, unescape};
use std::borrow::Cow;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_HEADER: usize = 32 * 1024;
const MAX_BODY: u64 = 1024 * 1024;
const MAX_CONNECTIONS: usize = 48;
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub struct Request {
    /// En mayúsculas.
    pub method: String,
    pub path: String,
    /// Los parámetros de la dirección y del formulario, en orden y con los repetidos.
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub remote: IpAddr,
}

impl Request {
    /// El primero con ese nombre (da igual en mayúsculas o minúsculas).
    pub fn get(&self, key: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| eq_ic(k, key)).map(|(_, v)| v.as_str())
    }

    pub fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.query.iter().filter(move |(k, _)| eq_ic(k, key)).map(|(_, v)| v.as_str())
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().rfind(|(k, _)| eq_ic(k, name)).map(|(_, v)| v.as_str())
    }
}

/// Escribe el cuerpo. Lo que lleve dentro (un archivo abierto…) se suelta al terminar o cortarse la respuesta, también si no
/// llega a hacer falta (HEAD).
pub type Writer = Box<dyn FnOnce(&mut dyn Write, &Cancel) -> io::Result<()> + Send>;

pub enum Body {
    Bytes(Vec<u8>),
    /// El mismo contenido para varios (una carátula ya en memoria), sin copiarlo.
    Shared(Arc<Vec<u8>>),
    /// Para lo largo (una canción): cuánto ocupará (`None` = no se sabe) y quién lo escribe.
    Writer(Option<u64>, Writer),
}

pub struct Response {
    pub status: u16,
    pub content_type: Cow<'static, str>,
    pub headers: Vec<(&'static str, String)>,
    pub body: Body,
}

impl Response {
    pub fn new(content_type: impl Into<Cow<'static, str>>, body: Body) -> Self {
        Response { status: 200, content_type: content_type.into(), headers: Vec::new(), body }
    }

    pub fn text(status: u16, text: impl Into<String>) -> Self {
        Response { status, ..Self::new("text/plain; charset=utf-8", Body::Bytes(text.into().into_bytes())) }
    }

    pub fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
}

/// Contesta a una petición (desde el hilo de su conexión).
pub type Handler = Arc<dyn Fn(Request) -> Response + Send + Sync>;

struct Shared {
    handler: Handler,
    ct: Cancel,
    /// Las conexiones abiertas, para cortarlas al parar.
    open: Mutex<Vec<(u64, TcpStream)>>,
    idle: Duration,
}

/// El servidor en marcha; al soltarlo se para y corta lo que hubiera abierto.
pub struct HttpLite {
    address: SocketAddr,
    shared: Arc<Shared>,
}

impl HttpLite {
    /// Empieza a escuchar (falla si el puerto está ocupado). Con el puerto 0, uno libre.
    pub fn start(address: IpAddr, port: u16, handler: Handler) -> io::Result<HttpLite> {
        Self::with(address, port, handler, IDLE_TIMEOUT)
    }

    pub(crate) fn with(address: IpAddr, port: u16, handler: Handler, idle: Duration) -> io::Result<HttpLite> {
        let listener = TcpListener::bind((address, port))?;
        let shared = Arc::new(Shared { handler, ct: Cancel::new(), open: Mutex::default(), idle });
        let me = HttpLite { address: listener.local_addr()?, shared: shared.clone() };
        std::thread::Builder::new().name("servidor".into()).stack_size(256 * 1024).spawn(move || accept(listener, shared))?;
        Ok(me)
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    pub fn stop(&self) {
        if self.shared.ct.is_cancelled() {
            return;
        }
        self.shared.ct.cancel();
        for (_, s) in lock(&self.shared.open).iter() {
            let _ = s.shutdown(Shutdown::Both);
        }
        // el hilo que acepta duerme hasta que llega alguien: una conexión propia lo despierta para que se vaya
        let ip = match self.address.ip() {
            IpAddr::V4(a) if a.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
            IpAddr::V6(a) if a.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
            a => a,
        };
        let _ = TcpStream::connect_timeout(&SocketAddr::new(ip, self.port()), Duration::from_millis(500));
    }
}

impl Drop for HttpLite {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept(listener: TcpListener, shared: Arc<Shared>) {
    let mut id = 0;
    while !shared.ct.is_cancelled() {
        let Ok((client, remote)) = listener.accept() else {
            shared.ct.sleep(Duration::from_millis(200)); // si el fallo se repite, que no se quede dando vueltas
            continue;
        };
        id += 1;
        {
            let mut open = lock(&shared.open);
            if shared.ct.is_cancelled() || open.len() >= MAX_CONNECTIONS {
                continue;
            }
            let Ok(copy) = client.try_clone() else { continue };
            open.push((id, copy));
        }
        let (me, mine) = (shared.clone(), id);
        // más pila que los demás: aquí se convierte la música para el móvil
        let started = std::thread::Builder::new().name("conexion".into()).stack_size(1024 * 1024).spawn(move || {
            let _ = serve(client, remote.ip(), &me); // un error es la conexión cortada
            lock(&me.open).retain(|c| c.0 != mine);
        });
        if started.is_err() {
            lock(&shared.open).retain(|c| c.0 != id);
        }
    }
}

fn serve(client: TcpStream, remote: IpAddr, shared: &Shared) -> io::Result<()> {
    client.set_nodelay(true)?;
    let remote = remote.to_canonical();
    let mut reader = ByteReader { stream: &client, buffer: vec![0; 8192], start: 0, end: 0, until: Instant::now() };
    while !shared.ct.is_cancelled() {
        reader.until = Instant::now() + shared.idle;
        let Some(head) = reader.head()? else { return Ok(()) }; // el otro lado cerró
        let mut lines = head.split("\r\n");
        let mut first = lines.next().unwrap_or("").split(' ');
        let (Some(method), Some(target), Some(version)) = (first.next(), first.next(), first.next()) else { return Ok(()) };
        let http10 = version.ends_with("1.0");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let mut request = Request { method: method.to_ascii_uppercase(), path: unescape(path), query: Vec::new(), headers: Vec::new(), remote };
        request.headers.extend(lines.filter_map(|l| l.split_once(':').filter(|(k, _)| !k.is_empty())).map(|(k, v)| (k.trim().into(), v.trim().into())));
        // lo que llega por el Tailscale de Echoplex (el paquete fuera de casa) viene de este mismo PC: quién llama de verdad lo
        // dice X-Forwarded-For. Solo se cree si la conexión es local.
        if remote.is_loopback()
            && let Some(ip) = request.header("X-Forwarded-For").and_then(|x| x.rsplit(',').next()?.trim().parse::<IpAddr>().ok())
        {
            request.remote = ip.to_canonical();
        }
        parse_form(query, &mut request.query);
        if request.header("Transfer-Encoding").is_some() {
            return Ok(()); // ninguna app compatible lo usa, y sin entenderlo no se sabe dónde acaba la petición
        }
        if let Some(len) = request.header("Content-Length").and_then(|l| l.parse::<u64>().ok()).filter(|l| *l > 0) {
            if len > MAX_BODY {
                return Ok(());
            }
            let Some(body) = reader.exact(len as usize)? else { return Ok(()) };
            if request.header("Content-Type").is_some_and(|t| starts_ic(t, "application/x-www-form-urlencoded")) {
                parse_form(&String::from_utf8_lossy(&body), &mut request.query);
            }
        }
        let head_only = request.method == "HEAD";
        let wants_close = request.header("Connection").is_some_and(|c| eq_ic(c, "close"));
        let handler = &shared.handler;
        let response = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handler(request)))
            .unwrap_or_else(|_| Response::text(500, "Error: fallo interno de Echoplex"));
        if !write_response(&client, response, head_only, !http10 && !wants_close, &shared.ct)? {
            return Ok(());
        }
    }
    Ok(())
}

/// Cuenta lo escrito.
struct Counted<'a>(&'a TcpStream, u64);

impl Write for Counted<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = self.0.write(b)?;
        self.1 += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Devuelve si la conexión sirve para otra petición.
fn write_response(mut stream: &TcpStream, r: Response, head_only: bool, reuse: bool, ct: &Cancel) -> io::Result<bool> {
    let length = match &r.body {
        Body::Bytes(b) => Some(b.len() as u64),
        Body::Shared(b) => Some(b.len() as u64),
        Body::Writer(len, _) => *len,
    };
    let reuse = reuse && length.is_some();
    let mut head = Vec::with_capacity(512);
    let mut line = |name: &str, value: &str| {
        // solo ASCII y nunca un salto de línea: el valor puede llevar el nombre de una canción
        let ascii = value.chars().filter(|c| !c.is_control()).map(|c| if c.is_ascii() { c as u8 } else { b'?' });
        head.extend_from_slice(name.as_bytes());
        head.extend(ascii);
        head.extend_from_slice(b"\r\n");
    };
    line("HTTP/1.1 ", &format!("{} {}", r.status, reason(r.status)));
    line("Content-Type: ", &r.content_type);
    if let Some(l) = length {
        line("Content-Length: ", &l.to_string());
    }
    for (k, v) in &r.headers {
        line(&format!("{k}: "), v);
    }
    line("Server: ", "Echoplex");
    line("Connection: ", if reuse { "keep-alive" } else { "close" });
    head.extend_from_slice(b"\r\n");
    let mut bytes = |b: &[u8]| {
        if head_only {
            return stream.write_all(&head);
        }
        // lo pequeño, en un solo paquete
        if b.len() <= 16 * 1024 {
            head.extend_from_slice(b);
            return stream.write_all(&head);
        }
        stream.write_all(&head)?;
        stream.write_all(b)
    };
    match r.body {
        Body::Bytes(b) => bytes(&b)?,
        Body::Shared(b) => bytes(&b)?,
        Body::Writer(len, write) => {
            stream.write_all(&head)?;
            if !head_only {
                let mut out = Counted(stream, 0);
                write(&mut out, ct)?;
                // si escribió otra cosa que lo anunciado, la siguiente respuesta no se entendería
                return Ok(reuse && Some(out.1) == len);
            }
        }
    }
    Ok(reuse)
}

/// `a=1&b=dos+palabras&b=otra` → los parámetros.
pub fn parse_form(text: &str, into: &mut Vec<(String, String)>) {
    let decode = |s: &str| unescape(&s.replace('+', " "));
    into.extend(text.split('&').filter(|p| !p.is_empty()).map(|p| {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        (decode(k), decode(v))
    }));
}

fn reason(status: u16) -> &'static str {
    match status {
        206 => "Partial Content",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        416 => "Range Not Satisfiable",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "OK",
    }
}

/// Lee la cabecera (hasta la línea en blanco) y luego el cuerpo, sin perder lo que ya llegó de más.
struct ByteReader<'a> {
    stream: &'a TcpStream,
    buffer: Vec<u8>,
    start: usize,
    end: usize,
    /// Para la petición entera: quien manda un byte de vez en cuando no se queda con el hilo.
    until: Instant,
}

impl ByteReader<'_> {
    fn head(&mut self) -> io::Result<Option<String>> {
        let mut head = Vec::with_capacity(512);
        loop {
            while self.start < self.end {
                head.push(self.buffer[self.start]);
                self.start += 1;
                if head.ends_with(b"\r\n\r\n") {
                    head.truncate(head.len() - 4);
                    return Ok(Some(head.into_iter().map(char::from).collect())); // Latin-1
                }
                if head.len() > MAX_HEADER {
                    return Ok(None);
                }
            }
            if !self.fill()? {
                return Ok(None);
            }
        }
    }

    fn exact(&mut self, count: usize) -> io::Result<Option<Vec<u8>>> {
        let mut out = Vec::new();
        while out.len() < count {
            if self.start == self.end && !self.fill()? {
                return Ok(None);
            }
            let n = (count - out.len()).min(self.end - self.start);
            out.extend_from_slice(&self.buffer[self.start..self.start + n]);
            self.start += n;
        }
        Ok(Some(out))
    }

    fn fill(&mut self) -> io::Result<bool> {
        (self.start, self.end) = (0, 0);
        let left = self.until.saturating_duration_since(Instant::now());
        if left < Duration::from_millis(1) {
            return Ok(false);
        }
        self.stream.set_read_timeout(Some(left))?;
        self.end = self.stream.read(&mut self.buffer)?;
        Ok(self.end > 0)
    }
}
