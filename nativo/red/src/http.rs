//! Peticiones HTTP con WinHTTP: usa el proxy, los certificados y el TLS de Windows.
//!
//! WinHTTP va en modo asíncrono por dentro y aquí se espera a cada paso: es la única forma documentada de cortar una
//! lectura parada desde otro hilo (en el modo síncrono, cerrar la petición mientras alguien la usa es una carrera). Quien
//! espera duerme en una condición y despierta al llegar datos, al cancelarse o al pasar el plazo; entonces se cierra la
//! petición, y con ella la conexión.

use crate::cancel::{Cancel, CancelReg, lock, wait_until};
use crate::text::wide;
use crate::url::Url;
use crate::{NetError, text};
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Instant;
use windows::Win32::Foundation::GetLastError;
use windows::Win32::Networking::WinHttp::*;
use windows::core::PCWSTR;

/// Lo más que se pide a Windows de una vez.
const CHUNK: usize = 64 * 1024;
const MAX_REDIRECTS: usize = 50;
/// Windows pide mandar la petición otra vez (el servidor cerró una conexión que se iba a reutilizar).
const RESEND: u32 = 12032;
/// Los avisos que se piden a WinHTTP.
const NOTIFY: u32 = WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE
    | WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE
    | WINHTTP_CALLBACK_STATUS_READ_COMPLETE
    | WINHTTP_CALLBACK_STATUS_REQUEST_ERROR
    | WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING;

pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Option<Vec<u8>>,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Self {
        Request { method: "GET", url: url.into(), headers: Vec::new(), body: None }
    }

    pub fn post(url: impl Into<String>, content_type: &str, body: Vec<u8>) -> Self {
        Request { method: "POST", url: url.into(), headers: vec![("Content-Type", content_type.into())], body: Some(body) }
    }

    pub fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
    }
}

#[derive(Clone, Copy)]
enum Event {
    Sent,
    Headers,
    Read(usize),
    Failed(u32),
}

struct Wait {
    event: Option<Event>,
    cancelled: bool,
}

/// Lo que comparten quien espera y los avisos de WinHTTP. Vive hasta que WinHTTP avisa de que ya cerró la petición.
struct Shared {
    st: Mutex<Wait>,
    cv: Condvar,
    /// Donde escribe Windows. Solo se toca cuando no hay ninguna lectura en marcha.
    buf: UnsafeCell<Vec<u8>>,
    body: Vec<u8>,
}

// `buf` solo lo usa quien tiene la petición, y nunca con una lectura en marcha
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

unsafe extern "system" fn on_status(_h: *mut c_void, ctx: usize, status: u32, info: *mut c_void, len: u32) {
    if ctx == 0 {
        return;
    }
    let p = ctx as *const Shared;
    let event = match status {
        WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING => {
            // el último aviso: aquí se suelta la referencia que tenía WinHTTP
            drop(unsafe { Arc::from_raw(p) });
            return;
        }
        WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE => Event::Sent,
        WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE => Event::Headers,
        WINHTTP_CALLBACK_STATUS_READ_COMPLETE => Event::Read(len as usize),
        WINHTTP_CALLBACK_STATUS_REQUEST_ERROR => {
            Event::Failed(if info.is_null() { 0 } else { unsafe { (*(info as *const WINHTTP_ASYNC_RESULT)).dwError } })
        }
        _ => return,
    };
    let sh = unsafe { &*p };
    lock(&sh.st).event = Some(event);
    sh.cv.notify_all();
}

struct Handle(*mut c_void);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn set_u32(h: *mut c_void, option: u32, value: u32) {
    // las opciones que un Windows viejo no conozca se quedan sin poner
    let _ = unsafe { WinHttpSetOption(Some(h), option, Some(&value.to_ne_bytes())) };
}

fn session() -> Result<*mut c_void, NetError> {
    static SESSION: OnceLock<Option<Handle>> = OnceLock::new();
    SESSION
        .get_or_init(|| unsafe {
            let h = WinHttpOpen(PCWSTR::null(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), WINHTTP_FLAG_ASYNC);
            if h.is_null() {
                return None;
            }
            // los límites de espera los pone cada petición, no WinHTTP
            let _ = WinHttpSetTimeouts(h, 0, 0, 0, 0);
            set_u32(h, WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, u32::MAX);
            // el primer listado, las carátulas y lo que suena, a la vez sin esperarse
            set_u32(h, WINHTTP_OPTION_MAX_CONNS_PER_SERVER, 12);
            set_u32(h, WINHTTP_OPTION_IPV6_FAST_FALLBACK, 1);
            Some(Handle(h))
        })
        .as_ref()
        .map(|h| h.0)
        .ok_or_else(|| NetError::Connection("Windows no puede usar la red (WinHTTP)".into()))
}

fn describe(code: u32) -> NetError {
    let text = match code {
        12002 => return NetError::Timeout,
        12007 => "no se encuentra el servidor (¿hay conexión a internet?)",
        12029 => "no se puede conectar con el servidor",
        12030 | 12152 => "se cortó la conexión con el servidor",
        12005 | 12006 => "la dirección no es válida",
        12037 | 12038 | 12044 | 12045 | 12057 | 12157 | 12169 | 12170 | 12175 | 12179 => "no se pudo hacer una conexión segura con el servidor",
        12180 | 12178 | 12166 | 12167 => "no se pudo usar la configuración del proxy de Windows",
        _ => return NetError::Connection(format!("falló la conexión (error {code} de Windows)")),
    };
    NetError::Connection(text.into())
}

fn last_error() -> NetError {
    describe(unsafe { GetLastError() }.0)
}

/// Una respuesta: la cabecera ya llegó y el cuerpo se va leyendo. Al soltarla a medias se corta la conexión.
pub struct Response {
    pub status: u16,
    /// De dónde vino, tras las redirecciones.
    pub url: Url,
    headers: Vec<(String, String)>,
    sh: Arc<Shared>,
    /// Lo que queda en `sh.buf` sin entregar.
    pending: std::ops::Range<usize>,
    /// Lo que falta según la cabecera (`None` = no lo dice).
    left: Option<u64>,
    done: bool,
    /// Falló una lectura: puede quedar en marcha, así que no se lee más.
    failed: Option<NetError>,
    reg: Option<CancelReg>,
    // en este orden: primero la petición y luego su conexión
    req: Handle,
    _conn: Handle,
}

impl Shared {
    fn wait(&self, until: Option<Instant>) -> Result<Event, NetError> {
        let mut st = lock(&self.st);
        loop {
            // lo cancelado, cancelado está, aunque también haya llegado algo
            if st.cancelled {
                return Err(NetError::Cancelled);
            }
            if let Some(e) = st.event.take() {
                return match e {
                    Event::Failed(code) if code != RESEND => Err(describe(code)),
                    e => Ok(e),
                };
            }
            let (g, waiting) = wait_until(&self.cv, st, until);
            st = g;
            if !waiting {
                return Err(NetError::Timeout);
            }
        }
    }
}

fn wake_on(ct: &Cancel, sh: &Arc<Shared>) -> CancelReg {
    let sh = sh.clone();
    ct.on_cancel(move || {
        lock(&sh.st).cancelled = true;
        sh.cv.notify_all();
    })
}

fn send_once(method: &str, url: &Url, headers: &[(&'static str, String)], body: Option<&[u8]>, ct: &Cancel, until: Option<Instant>) -> Result<Response, NetError> {
    if ct.is_cancelled() {
        return Err(NetError::Cancelled);
    }
    let host = url.ascii_host();
    let host = wide(host.trim_start_matches('[').trim_end_matches(']'));
    let (verb, target) = (wide(method), wide(&url.target()));
    let sh = Arc::new(Shared {
        st: Mutex::new(Wait { event: None, cancelled: false }),
        cv: Condvar::new(),
        buf: UnsafeCell::new(Vec::new()),
        body: body.unwrap_or_default().to_vec(),
    });
    unsafe {
        let conn = WinHttpConnect(session()?, PCWSTR(host.as_ptr()), url.port, 0);
        if conn.is_null() {
            return Err(last_error());
        }
        let conn = Handle(conn);
        let mut flags = WINHTTP_FLAG_ESCAPE_DISABLE | WINHTTP_FLAG_ESCAPE_DISABLE_QUERY; // ya va escapada
        if url.https {
            flags |= WINHTTP_FLAG_SECURE;
        }
        let h = WinHttpOpenRequest(conn.0, PCWSTR(verb.as_ptr()), PCWSTR(target.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags);
        if h.is_null() {
            return Err(last_error());
        }
        let req = Handle(h);
        // las redirecciones se siguen aquí, con las reglas de .NET (sin mandar el permiso de una web a otra); el usuario de
        // Windows no se manda a nadie; y si un servidor pide un certificado de cliente, se sigue sin él
        set_u32(h, WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_DISABLE_REDIRECTS);
        set_u32(h, WINHTTP_OPTION_AUTOLOGON_POLICY, WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH);
        if url.https {
            let _ = WinHttpSetOption(Some(h), WINHTTP_OPTION_CLIENT_CERT_CONTEXT, None);
        }
        let ctx = Arc::into_raw(sh.clone());
        if let Err(e) = WinHttpSetOption(Some(h), WINHTTP_OPTION_CONTEXT_VALUE, Some(&(ctx as usize).to_ne_bytes())) {
            drop(Arc::from_raw(ctx));
            return Err(NetError::Connection(e.message()));
        }
        // desde aquí, la referencia la suelta el aviso de cierre
        WinHttpSetStatusCallback(h, Some(on_status), NOTIFY, 0);
        let lines: String = headers.iter().map(|(k, v)| format!("{k}: {}\r\n", v.replace(['\r', '\n'], " "))).collect();
        if !lines.is_empty() {
            let w: Vec<u16> = lines.encode_utf16().collect();
            WinHttpAddRequestHeaders(h, &w, WINHTTP_ADDREQ_FLAG_ADD).map_err(|_| last_error())?;
        }
        let reg = wake_on(ct, &sh);
        let mut resends = 0;
        loop {
            let len = sh.body.len() as u32;
            let data = (len > 0).then_some(sh.body.as_ptr() as *const c_void);
            WinHttpSendRequest(h, None, data, len, len, ctx as usize).map_err(|_| last_error())?;
            sh.wait(until)?;
            if WinHttpReceiveResponse(h, std::ptr::null_mut()).is_err() {
                return Err(last_error());
            }
            match sh.wait(until)? {
                Event::Failed(code) if resends >= 3 => return Err(describe(code)),
                Event::Failed(_) => resends += 1,
                _ => break,
            }
        }
        let headers = raw_headers(h);
        let mut status = 0u32;
        let mut size = 4u32;
        WinHttpQueryHeaders(h, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut _ as *mut c_void), &mut size, std::ptr::null_mut())
            .map_err(|_| last_error())?;
        let empty = method == "HEAD" || matches!(status, 204 | 304);
        let left = if empty { Some(0) } else { find(&headers, "Content-Length").and_then(|v| v.trim().parse().ok()) };
        Ok(Response { status: status as u16, url: url.clone(), headers, sh, pending: 0..0, left, done: empty, failed: None, reg: Some(reg), req, _conn: conn })
    }
}

fn raw_headers(h: *mut c_void) -> Vec<(String, String)> {
    let mut size = 0u32;
    unsafe {
        let _ = WinHttpQueryHeaders(h, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), None, &mut size, std::ptr::null_mut());
        let mut buf = vec![0u16; size as usize / 2 + 1];
        size = (buf.len() * 2) as u32;
        if WinHttpQueryHeaders(h, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), Some(buf.as_mut_ptr() as *mut c_void), &mut size, std::ptr::null_mut()).is_err() {
            return Vec::new();
        }
        String::from_utf16_lossy(&buf[..(size as usize / 2).min(buf.len())])
            .split("\r\n")
            .skip(1)
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
            .collect()
    }
}

fn find<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

/// Manda la petición y vuelve al llegar la cabecera de la respuesta. Sigue las redirecciones (nunca de https a http).
pub fn send(req: &Request, ct: &Cancel, until: Option<Instant>) -> Result<Response, NetError> {
    let mut url = Url::parse(&req.url).ok_or_else(|| NetError::msg("la dirección no es válida"))?;
    let mut method = req.method;
    let mut headers = req.headers.clone();
    let mut body = req.body.as_deref();
    for hop in 0.. {
        let resp = send_once(method, &url, &headers, body, ct, until)?;
        if !matches!(resp.status, 300 | 301 | 302 | 303 | 307 | 308) || hop == MAX_REDIRECTS {
            return Ok(resp);
        }
        let Some(next) = resp.header("Location").and_then(|l| url.join(l)) else { return Ok(resp) };
        if url.https && !next.https {
            return Ok(resp);
        }
        if (resp.status <= 302 && method == "POST") || (resp.status == 303 && !matches!(method, "GET" | "HEAD")) {
            method = "GET";
            body = None;
            headers.retain(|(k, _)| !k.eq_ignore_ascii_case("Content-Type"));
        }
        // el permiso era para la primera dirección
        headers.retain(|(k, _)| !k.eq_ignore_ascii_case("Authorization"));
        url = next;
    }
    Err(NetError::msg("demasiadas redirecciones"))
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        find(&self.headers, name)
    }

    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Error si el servidor no contestó con un 2xx.
    pub fn check(self) -> Result<Self, NetError> {
        if self.ok() { Ok(self) } else { Err(NetError::Status(self.status)) }
    }

    /// El tipo, en minúsculas y sin parámetros («text/html»).
    pub fn media_type(&self) -> Option<String> {
        let t = self.header("Content-Type")?.split(';').next()?.trim().to_ascii_lowercase();
        (!t.is_empty()).then_some(t)
    }

    pub fn content_length(&self) -> Option<u64> {
        self.header("Content-Length")?.trim().parse().ok()
    }

    /// El tamaño del archivo entero que dice `Content-Range`.
    pub fn range_total(&self) -> Option<u64> {
        self.header("Content-Range")?.rsplit_once('/')?.1.trim().parse().ok()
    }

    /// A partir de ahora la corta esta otra señal.
    pub(crate) fn cancel_with(&mut self, ct: &Cancel) {
        self.reg = None;
        lock(&self.sh.st).cancelled = false;
        self.reg = Some(wake_on(ct, &self.sh));
    }

    /// Lee lo que haya, esperando a que llegue algo. 0 = se acabó. Un cuerpo que se queda corto es un error, no un final.
    pub fn read(&mut self, out: &mut [u8], until: Option<Instant>) -> Result<usize, NetError> {
        if out.is_empty() {
            return Ok(0);
        }
        if self.pending.is_empty() {
            if let Some(e) = &self.failed {
                return Err(e.clone());
            }
            if self.done {
                return Ok(0);
            }
            // sin lectura en marcha: el búfer es nuestro
            let ptr = unsafe {
                let buf = &mut *self.sh.buf.get();
                let want = CHUNK.min(self.left.map_or(CHUNK, |l| l.clamp(1, CHUNK as u64) as usize));
                if buf.len() < want {
                    *buf = vec![0; want];
                }
                (buf.as_mut_ptr(), out.len().min(buf.len()))
            };
            if lock(&self.sh.st).cancelled {
                return Err(NetError::Cancelled);
            }
            let started = unsafe { WinHttpReadData(self.req.0, ptr.0 as *mut c_void, ptr.1 as u32, std::ptr::null_mut()) };
            let got = match started.map_err(|_| last_error()).and_then(|_| self.sh.wait(until)) {
                Ok(Event::Read(n)) => n,
                Ok(_) => 0,
                Err(e) => {
                    self.failed = Some(e.clone());
                    return Err(e);
                }
            };
            if got == 0 {
                self.done = true;
                if self.left.is_some_and(|l| l > 0) {
                    let e = NetError::Connection("se cortó la conexión a media descarga".into());
                    self.failed = Some(e.clone());
                    return Err(e);
                }
                return Ok(0);
            }
            if let Some(l) = &mut self.left {
                *l = l.saturating_sub(got as u64);
            }
            self.pending = 0..got;
        }
        let n = out.len().min(self.pending.len());
        let from = self.pending.start;
        out[..n].copy_from_slice(unsafe { &(&(*self.sh.buf.get()))[from..from + n] });
        self.pending.start += n;
        Ok(n)
    }

    /// El cuerpo entero (como mucho `max` bytes).
    pub fn bytes(&mut self, max: usize, until: Option<Instant>) -> Result<Vec<u8>, NetError> {
        let mut out = Vec::with_capacity(self.left.unwrap_or(0).min(max as u64) as usize);
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            let n = self.read(&mut buf, until)?;
            if n == 0 {
                return Ok(out);
            }
            if out.len() + n > max {
                return Err(NetError::msg("la respuesta es demasiado grande"));
            }
            out.extend_from_slice(&buf[..n]);
        }
    }

    /// El cuerpo como texto, según el juego de caracteres que diga la cabecera (UTF-8 si no dice nada).
    pub fn text(&mut self, until: Option<Instant>) -> Result<String, NetError> {
        let charset = self
            .header("Content-Type")
            .and_then(|t| t.split(';').skip(1).find_map(|p| p.split_once('=').filter(|(k, _)| k.trim().eq_ignore_ascii_case("charset"))))
            .map(|(_, v)| v.trim().trim_matches('"').to_ascii_lowercase())
            .unwrap_or_default();
        let b = self.bytes(64 << 20, until)?;
        Ok(match charset.as_str() {
            "iso-8859-1" | "latin1" | "us-ascii" | "ascii" => b.iter().map(|&c| c as char).collect(),
            "windows-1252" => code_page(1252, &b),
            _ => decode(b),
        })
    }

    pub fn json(&mut self, until: Option<Instant>) -> Result<serde_json::Value, NetError> {
        serde_json::from_str(&self.text(until)?).map_err(|e| NetError::msg(format!("la respuesta no se entiende ({e})")))
    }

    /// El nombre del archivo que da el servidor (`Content-Disposition`).
    pub fn file_name(&self) -> Option<String> {
        disposition_name(self.header("Content-Disposition")?)
    }
}

/// Texto en UTF-8 (o UTF-16 si empieza por su marca), como lo lee .NET.
pub(crate) fn decode(b: Vec<u8>) -> String {
    let utf16 = |f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b[2..].as_chunks().0.iter().map(|c| f(*c)).collect::<Vec<_>>());
    if b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(&b[3..]).into_owned();
    }
    if b.starts_with(&[0xFF, 0xFE]) {
        return utf16(u16::from_le_bytes);
    }
    if b.starts_with(&[0xFE, 0xFF]) {
        return utf16(u16::from_be_bytes);
    }
    String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn code_page(page: u32, b: &[u8]) -> String {
    if b.is_empty() {
        return String::new();
    }
    let mut out = vec![0u16; b.len()];
    let n = unsafe { windows::Win32::Globalization::MultiByteToWideChar(page, Default::default(), b, Some(&mut out)) };
    String::from_utf16_lossy(&out[..n.max(0) as usize])
}

pub(crate) fn disposition_name(value: &str) -> Option<String> {
    let mut plain = None;
    let mut rest = value.split_once(';')?.1;
    loop {
        let (key, after) = rest.split_once('=')?;
        let key = key.trim_matches([' ', '\t', ';']).to_ascii_lowercase();
        let after = after.trim_start();
        let (val, next) = if let Some(q) = after.strip_prefix('"') {
            // hasta la comilla que cierra (no una con «\» delante)
            let mut esc = false;
            let end = q.char_indices().find(|&(_, c)| {
                let close = c == '"' && !esc;
                esc = c == '\\' && !esc;
                close
            });
            let end = end.map_or(q.len(), |(i, _)| i);
            (&q[..end], q.get(end + 1..).unwrap_or(""))
        } else {
            let end = after.find(';').unwrap_or(after.len());
            (after[..end].trim(), &after[end..])
        };
        if key == "filename*" {
            // UTF-8''nombre%20con%20tildes
            if let Some((_, name)) = val.split_once('\'').and_then(|(_, r)| r.split_once('\'')) {
                return Some(text::unescape(name));
            }
        } else if key == "filename" && plain.is_none() {
            plain = Some(val.to_owned());
        }
        if !next.contains('=') {
            return plain;
        }
        rest = next;
    }
}
