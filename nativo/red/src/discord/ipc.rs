//! Conexión con la app de Discord del PC por su tubería local (\\.\pipe\discord-ipc-0 … 9): el protocolo de Rich Presence
//! sin librerías. Cada mensaje es opcode + longitud (int32 little endian) + JSON en UTF-8.
//!
//! No tiene hilo propio: lo lleva el de Discord, que duerme esperando a la vez a la tubería y a los cambios del reproductor.

use crate::text::wide;
use serde_json::{Value, json};
use std::cell::UnsafeCell;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_BUSY, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::WaitNamedPipeW;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::PCWSTR;

const HANDSHAKE: u32 = 0;
const FRAME: u32 = 1;
const CLOSE: u32 = 2;
const PING: u32 = 3;
const PONG: u32 = 4;
const MAX_FRAME: usize = 1 << 20;

/// Un evento de Windows que se cierra solo.
pub(super) struct Event(pub HANDLE);
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    pub fn new(manual: bool) -> Option<Event> {
        unsafe { CreateEventW(None, manual, false, PCWSTR::null()) }.ok().map(Event)
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Lo que usa Windows mientras hay una lectura en marcha: no se mueve ni se toca hasta que acaba.
struct Reading {
    ov: UnsafeCell<OVERLAPPED>,
    buf: UnsafeCell<[u8; 2048]>,
}

struct Pipe {
    file: Event,
    read_event: Event,
    write_event: Event,
    reading: Box<Reading>,
    active: bool,
    /// Lo recibido que aún no forma un mensaje entero.
    data: Vec<u8>,
}

impl Pipe {
    fn start(&mut self) -> Result<(), String> {
        unsafe {
            let ov = self.reading.ov.get();
            *ov = OVERLAPPED { hEvent: self.read_event.0, ..Default::default() };
            match ReadFile(self.file.0, Some(&mut *self.reading.buf.get()), None, Some(ov)) {
                Err(e) if e.code() != ERROR_IO_PENDING.to_hresult() => Err(e.message()),
                _ => {
                    self.active = true;
                    Ok(())
                }
            }
        }
    }

    /// Recoge la lectura que ha terminado y empieza otra.
    fn collect(&mut self) -> Result<(), String> {
        let mut n = 0;
        unsafe {
            GetOverlappedResult(self.file.0, self.reading.ov.get(), &mut n, true).map_err(|e| {
                self.active = false;
                e.message()
            })?;
            self.active = false;
            self.data.extend_from_slice(&(&*self.reading.buf.get())[..n as usize]);
        }
        if n == 0 {
            return Err("Discord cerró la conexión".into());
        }
        self.start()
    }

    fn next_message(&mut self) -> Result<Option<(u32, Vec<u8>)>, String> {
        let word = |d: &[u8], i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
        if self.data.len() < 8 {
            return Ok(None);
        }
        let (op, len) = (word(&self.data, 0), word(&self.data, 4) as usize);
        if len > MAX_FRAME {
            return Err(format!("Mensaje de Discord de {len} bytes"));
        }
        if self.data.len() < 8 + len {
            return Ok(None);
        }
        let rest = self.data.split_off(8 + len);
        let mut message = std::mem::replace(&mut self.data, rest);
        Ok(Some((op, message.split_off(8))))
    }

    fn write(&self, op: u32, body: &[u8]) -> Result<(), String> {
        let mut frame = Vec::with_capacity(8 + body.len());
        frame.extend_from_slice(&op.to_le_bytes());
        frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
        frame.extend_from_slice(body);
        let mut ov = OVERLAPPED { hEvent: self.write_event.0, ..Default::default() };
        unsafe {
            if let Err(e) = WriteFile(self.file.0, Some(&frame), None, Some(&mut ov))
                && e.code() != ERROR_IO_PENDING.to_hresult()
            {
                return Err(e.message());
            }
            // un Discord colgado no puede dejar este hilo esperando para siempre
            if WaitForSingleObject(self.write_event.0, 5000) != WAIT_OBJECT_0 {
                let _ = CancelIoEx(self.file.0, Some(&ov));
            }
            let mut n = 0;
            GetOverlappedResult(self.file.0, &ov, &mut n, true).map_err(|e| e.message())?;
        }
        Ok(())
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        if self.active {
            // hasta que Windows no suelte el búfer, no se puede liberar
            unsafe {
                let _ = CancelIoEx(self.file.0, Some(self.reading.ov.get()));
                let _ = GetOverlappedResult(self.file.0, self.reading.ov.get(), &mut 0, true);
            }
        }
    }
}

/// Texto en esa ruta del JSON, o `None` si no está o no es texto.
fn text(v: &Value, path: &str) -> Option<String> {
    v.pointer(path)?.as_str().map(str::to_owned)
}

pub(super) struct DiscordIpc {
    prefix: String,
    pipe: Option<Pipe>,
    /// Nombre del usuario de Discord (del saludo inicial).
    pub user: Option<String>,
}

impl DiscordIpc {
    pub fn new(prefix: &str) -> Self {
        DiscordIpc { prefix: prefix.into(), pipe: None, user: None }
    }

    pub fn is_connected(&self) -> bool {
        self.pipe.is_some()
    }

    /// Salta cuando Discord dice algo (o se cierra): toca llamar a [`Self::poll`].
    pub fn event(&self) -> Option<HANDLE> {
        self.pipe.as_ref().map(|p| p.read_event.0)
    }

    pub fn close(&mut self) {
        self.pipe = None;
        self.user = None;
    }

    /// Las tuberías de Discord que existen, por orden (sin conectarse para mirarlo); si no se pueden listar, las diez posibles.
    fn names(&self) -> Vec<String> {
        let all = (0..10).map(|i| format!("{}{i}", self.prefix));
        let Ok(dir) = std::fs::read_dir(r"\\.\pipe\") else { return all.collect() };
        let existing: Vec<String> = dir.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.starts_with(&self.prefix)).collect();
        all.filter(|n| existing.contains(n)).collect()
    }

    /// Conecta y se presenta con el ID de la aplicación. El error es el motivo.
    pub fn connect(&mut self, client_id: &str) -> Result<(), String> {
        self.close();
        let mut failure = None;
        for name in self.names() {
            let Some(file) = open_pipe(&name) else { continue }; // esa no aceptó la conexión: la siguiente
            match self.greet(file, client_id) {
                Ok(()) => return Ok(()),
                // p. ej. «Invalid Client ID»: con otra tubería sería lo mismo
                Err((true, why)) => {
                    self.close();
                    return Err(why);
                }
                Err((false, why)) => {
                    self.close();
                    failure = Some(why);
                }
            }
        }
        Err(failure.unwrap_or_else(|| "Discord no está abierto".into()))
    }

    /// El saludo inicial. En el error, `true` = lo rechazó Discord.
    fn greet(&mut self, file: Event, client_id: &str) -> Result<(), (bool, String)> {
        let events = Event::new(true).zip(Event::new(true)).ok_or((false, "sin memoria".to_owned()))?;
        let reading = Box::new(Reading { ov: UnsafeCell::new(OVERLAPPED::default()), buf: UnsafeCell::new([0; 2048]) });
        let mut pipe = Pipe { file, read_event: events.0, write_event: events.1, reading, active: false, data: Vec::new() };
        let broken = |e: String| (false, e);
        pipe.start().map_err(broken)?;
        pipe.write(HANDSHAKE, json!({ "v": 1, "client_id": client_id }).to_string().as_bytes()).map_err(broken)?;
        let until = Instant::now() + Duration::from_secs(5);
        let (op, body) = loop {
            if let Some(m) = pipe.next_message().map_err(broken)? {
                break m;
            }
            let left = until.saturating_duration_since(Instant::now()).as_millis() as u32;
            if unsafe { WaitForSingleObject(pipe.read_event.0, left) } != WAIT_OBJECT_0 {
                return Err((false, "Discord no respondió".into()));
            }
            pipe.collect().map_err(broken)?;
        };
        let body: Value = serde_json::from_slice(&body).unwrap_or_default();
        if op != FRAME || text(&body, "/evt").as_deref() != Some("READY") {
            let why = text(&body, "/message").or_else(|| text(&body, "/data/message"));
            return Err((true, why.unwrap_or_else(|| format!("respuesta inesperada de Discord ({op})"))));
        }
        self.user = text(&body, "/data/user/global_name").or_else(|| text(&body, "/data/user/username"));
        self.pipe = Some(pipe);
        Ok(())
    }

    /// Manda un comando (SET_ACTIVITY…). La respuesta llega por [`Self::poll`].
    pub fn send(&mut self, command: &Value) -> Result<(), String> {
        self.pipe.as_ref().ok_or("Sin conexión con Discord")?.write(FRAME, command.to_string().as_bytes())
    }

    /// Atiende lo que haya llegado: los comandos que Discord rechazó (su mensaje de error). `Err` = se cortó la conexión.
    pub fn poll(&mut self) -> Result<Vec<String>, String> {
        let Some(pipe) = &mut self.pipe else { return Ok(Vec::new()) };
        let mut errors = Vec::new();
        let result = (|| {
            while unsafe { WaitForSingleObject(pipe.read_event.0, 0) } == WAIT_OBJECT_0 {
                pipe.collect()?;
                while let Some((op, raw)) = pipe.next_message()? {
                    match op {
                        PING => pipe.write(PONG, &raw)?,
                        CLOSE => return Err("Discord cerró la conexión".to_owned()),
                        FRAME => {
                            let body: Value = serde_json::from_slice(&raw).unwrap_or_default();
                            if text(&body, "/evt").as_deref() == Some("ERROR") {
                                errors.push(text(&body, "/data/message").unwrap_or_else(|| "error sin detalle".into()));
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.close();
            return Err(e);
        }
        Ok(errors)
    }
}

/// Abre la tubería; si está ocupada, espera como mucho medio segundo.
fn open_pipe(name: &str) -> Option<Event> {
    let path = wide(&format!(r"\\.\pipe\{name}"));
    let path = PCWSTR(path.as_ptr());
    let until = Instant::now() + Duration::from_millis(500);
    loop {
        // SECURITY_SQOS_PRESENT sin más: el otro lado no puede hacerse pasar por este usuario
        let flags = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT;
        match unsafe { CreateFileW(path, FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0, FILE_SHARE_NONE, None, OPEN_EXISTING, flags, None) } {
            Ok(h) => return Some(Event(h)),
            Err(e) if e.code() == ERROR_PIPE_BUSY.to_hresult() => {
                let left = until.saturating_duration_since(Instant::now()).as_millis() as u32;
                if left == 0 || !unsafe { WaitNamedPipeW(path, left) }.as_bool() {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
}
