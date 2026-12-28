//! Lo justo de un zip para sacar una actualización: archivos sin comprimir o con deflate, por trozos (nunca entero en
//! memoria) y sin dejar que un nombre raro escriba fuera de la carpeta.

use miniz_oxide::inflate::stream::{InflateState, inflate};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

fn bad(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("el zip está dañado ({why})"))
}

fn u16_at(b: &[u8], i: usize) -> usize {
    b.get(i..i + 2).map_or(0, |b| usize::from(u16::from_le_bytes([b[0], b[1]])))
}

fn u32_at(b: &[u8], i: usize) -> u64 {
    b.get(i..i + 4).map_or(0, |b| u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
}

/// La ruta de una entrada dentro de la carpeta, o `None` si se saldría de ella (o no vale en Windows).
pub(crate) fn safe_path(name: &str) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    for part in name.split(['/', '\\']) {
        if part.is_empty() || part.ends_with(['.', ' ']) || part.contains(|c: char| c < ' ' || r#":*?"<>|"#.contains(c)) {
            return None;
        }
        path.push(part);
    }
    Some(path)
}

pub(crate) fn extract(zip: &Path, dir: &Path) -> io::Result<()> {
    let mut f = File::open(zip)?;
    let size = f.metadata()?.len();
    // el índice está al final, delante de un comentario de hasta 64 KB
    let tail_at = size.saturating_sub(65_557);
    f.seek(SeekFrom::Start(tail_at))?;
    let mut tail = Vec::new();
    f.read_to_end(&mut tail)?;
    let end = tail.windows(4).rposition(|w| w == b"PK\x05\x06").ok_or_else(|| bad("sin índice"))?;
    let (count, len, at) = (u16_at(&tail, end + 10), u32_at(&tail, end + 12), u32_at(&tail, end + 16));
    if at + len > size {
        return Err(bad("índice"));
    }
    f.seek(SeekFrom::Start(at))?;
    let mut index = Vec::new();
    Read::by_ref(&mut f).take(len).read_to_end(&mut index)?;
    let mut p = 0;
    for _ in 0..count {
        let name_len = u16_at(&index, p + 28);
        let name = index.get(p + 46..p + 46 + name_len).filter(|_| index[p..].starts_with(b"PK\x01\x02")).ok_or_else(|| bad("índice"))?;
        let name = String::from_utf8_lossy(name);
        let entry = Entry { method: u16_at(&index, p + 10), packed: u32_at(&index, p + 20), size: u32_at(&index, p + 24), at: u32_at(&index, p + 42) };
        p += 46 + name_len + u16_at(&index, p + 30) + u16_at(&index, p + 32);
        let is_dir = name.ends_with(['/', '\\']);
        let target = dir.join(safe_path(name.trim_end_matches(['/', '\\'])).ok_or_else(|| bad(&format!("nombre «{name}»")))?);
        if is_dir {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(d) = target.parent() {
            std::fs::create_dir_all(d)?;
        }
        entry.write(&mut f, &target).map_err(|e| io::Error::new(e.kind(), format!("{name}: {e}")))?;
    }
    Ok(())
}

struct Entry {
    method: usize,
    packed: u64,
    size: u64,
    at: u64,
}

impl Entry {
    fn write(&self, f: &mut File, target: &Path) -> io::Result<()> {
        let mut head = [0; 30];
        f.seek(SeekFrom::Start(self.at))?;
        f.read_exact(&mut head)?;
        if !head.starts_with(b"PK\x03\x04") {
            return Err(bad("entrada"));
        }
        f.seek(SeekFrom::Current((u16_at(&head, 26) + u16_at(&head, 28)) as i64))?;
        let mut src = BufReader::with_capacity(64 * 1024, f.take(self.packed));
        let mut out = BufWriter::with_capacity(64 * 1024, File::create(target)?);
        let written = match self.method {
            0 => io::copy(&mut src, &mut out)?,
            8 => unpack(&mut src, &mut out, self.size)?,
            _ => return Err(bad("compresión desconocida")),
        };
        out.flush()?;
        if written == self.size { Ok(()) } else { Err(bad("entrada incompleta")) }
    }
}

fn unpack(src: &mut impl io::BufRead, out: &mut impl Write, size: u64) -> io::Result<u64> {
    let mut state = InflateState::new_boxed(DataFormat::Raw);
    let mut buf = vec![0; 32 * 1024];
    let mut total = 0;
    loop {
        let input = src.fill_buf()?;
        let r = inflate(&mut state, input, &mut buf, MZFlush::None);
        src.consume(r.bytes_consumed);
        out.write_all(&buf[..r.bytes_written])?;
        total += r.bytes_written as u64;
        if total > size {
            return Err(bad("tamaño")); // nada de bombas: no más de lo que anuncia
        }
        match r.status {
            Ok(MZStatus::StreamEnd) => return Ok(total),
            Ok(_) if r.bytes_consumed + r.bytes_written > 0 => {}
            Ok(_) | Err(MZError::Buf) => return Err(bad("cortado")),
            Err(_) => return Err(bad("contenido")),
        }
    }
}
