//! Un programa externo (el de subir carátulas, el de Tailscale): sin ventana, con límite de tiempo y sin dejar hijos sueltos.

use crate::cancel::{Cancel, spawn};
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, TerminateJobObject};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, WaitForSingleObject};
use windows::core::PCWSTR;

/// El programa y todos los que abra: se cierran juntos.
struct Job(HANDLE);
unsafe impl Send for Job {}
unsafe impl Sync for Job {}
impl Job {
    fn kill(&self) {
        let _ = unsafe { TerminateJobObject(self.0, 1) };
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub(crate) struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub(crate) enum Failure {
    /// No se pudo abrir.
    NotStarted(String),
    Timeout,
    Cancelled,
}

fn read_in_thread(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    spawn("salida", move || {
        let mut b = Vec::new();
        let _ = pipe.read_to_end(&mut b);
        let _ = tx.send(b);
    });
    rx
}

/// `args`: el resto de la línea de órdenes, tal cual.
pub(crate) fn run(exe: &str, args: &str, input: &[u8], limit: Duration, ct: &Cancel) -> Result<Output, Failure> {
    let until = Instant::now() + limit;
    let mut child = Command::new(exe)
        .raw_arg(args)
        .env("PYTHONIOENCODING", "utf-8")
        .creation_flags(CREATE_NO_WINDOW.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Failure::NotStarted(e.to_string()))?;
    let process = HANDLE(child.as_raw_handle());
    let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.ok().map(|h| Arc::new(Job(h)));
    if let Some(j) = &job {
        let _ = unsafe { AssignProcessToJobObject(j.0, process) };
    }
    let _cut = job.clone().map(|j| ct.on_cancel(move || j.kill()));
    let output = child.stdout.take().map(read_in_thread);
    let errors = child.stderr.take().map(read_in_thread);
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(input); // si el programa no lee la entrada, allá él
    }
    let left = until.saturating_duration_since(Instant::now()).as_millis() as u32;
    let done = unsafe { WaitForSingleObject(process, left) } == WAIT_OBJECT_0;
    if ct.is_cancelled() || !done {
        if let Some(j) = &job {
            j.kill();
        }
        let _ = child.kill();
        let _ = child.wait();
        return Err(if ct.is_cancelled() { Failure::Cancelled } else { Failure::Timeout });
    }
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
    // un hijo suyo puede quedarse con la salida abierta: tampoco se espera más de la cuenta
    let text = |rx: Option<mpsc::Receiver<Vec<u8>>>| {
        let b = rx.and_then(|r| r.recv_timeout(until.saturating_duration_since(Instant::now())).ok()).unwrap_or_default();
        String::from_utf8_lossy(&b).into_owned()
    };
    Ok(Output { code, stdout: text(output), stderr: text(errors) })
}
