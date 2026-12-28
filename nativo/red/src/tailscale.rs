//! Tailscale instalado en este PC (una VPN entre tus dispositivos): si está, el móvil llega a Echoplex desde fuera de casa por
//! su dirección de Tailscale. Solo se mira (su adaptador de red y «tailscale status»); no se cambia nada.

use crate::cancel::Cancel;
use crate::process;
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;
use windows::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    /// El nombre del PC en Tailscale (MagicDNS), p. ej. «mi-pc.tail1234.ts.net»; `None` si no lo usa.
    pub name: Option<String>,
    /// Su dirección de Tailscale (100.x.y.z).
    pub ip: Option<Ipv4Addr>,
    /// Conectado ahora mismo.
    pub running: bool,
}

/// Las direcciones de Tailscale están en 100.64.0.0/10 (rango reservado para esto, CG-NAT).
pub fn is_tailscale_address(a: IpAddr) -> bool {
    matches!(a, IpAddr::V4(v) if is_tailscale_v4(v))
}

fn is_tailscale_v4(a: Ipv4Addr) -> bool {
    let [x, y, ..] = a.octets();
    x == 100 && y & 0xC0 == 64
}

/// Lo que se sabe de Tailscale en este PC, o `None` si no está. Puede tardar (pregunta a su programa): fuera del hilo de la
/// interfaz.
pub fn detect(ct: &Cancel) -> Option<Info> {
    let (ip, up) = from_adapters();
    match query_cli(ct) {
        Some(i) => Some(Info { ip: i.ip.or(ip), running: i.running || up, ..i }),
        None => ip.map(|_| Info { name: None, ip, running: up }),
    }
}

/// La dirección de su adaptador de red y si está conectado.
fn from_adapters() -> (Option<Ipv4Addr>, bool) {
    let mut size = 16 * 1024u32;
    let mut data: Vec<u64> = Vec::new(); // alineado
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    for _ in 0..4 {
        data = vec![0; (size as usize).div_ceil(8)];
        let r = unsafe { GetAdaptersAddresses(u32::from(AF_INET.0), flags, None, Some(data.as_mut_ptr().cast()), &mut size) };
        if r == 0 {
            break;
        }
        data.clear();
        if r != ERROR_BUFFER_OVERFLOW.0 {
            break; // sin red
        }
    }
    let (mut ip, mut up) = (None, false);
    if data.is_empty() {
        return (ip, up);
    }
    // la lista vive en `data`
    unsafe {
        let mut a: *const IP_ADAPTER_ADDRESSES_LH = data.as_ptr().cast();
        while let Some(adapter) = a.as_ref() {
            let mut found = None;
            let mut u = adapter.FirstUnicastAddress;
            while let Some(unicast) = u.as_ref() {
                if let Some(s) = unicast.Address.lpSockaddr.as_ref().filter(|s| s.sa_family == AF_INET) {
                    let v4 = &*(s as *const _ as *const SOCKADDR_IN);
                    let addr = Ipv4Addr::from(v4.sin_addr.S_un.S_addr.to_ne_bytes());
                    if is_tailscale_v4(addr) {
                        found = found.or(Some(addr));
                    }
                }
                u = unicast.Next;
            }
            ip = ip.or(found);
            up |= found.is_some() && adapter.OperStatus == IfOperStatusUp;
            a = adapter.Next;
        }
    }
    (ip, up)
}

fn query_cli(ct: &Cancel) -> Option<Info> {
    let exe = [FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86].iter().find_map(|id| unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let dir = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast_const().cast()));
        Some(format!(r"{}\Tailscale\tailscale.exe", dir?)).filter(|e| std::path::Path::new(e).is_file())
    })?;
    parse(&process::run(&exe, "status --json", b"", Duration::from_secs(4), ct).ok()?.stdout)
}

/// Lee la salida de «tailscale status --json» (lo justo: el nombre, la dirección y si está conectado).
pub fn parse(json: &str) -> Option<Info> {
    let root: Value = serde_json::from_str(json).ok()?;
    let me = &root.as_object()?.get("Self").cloned().unwrap_or_default();
    let name = me["DNSName"].as_str().map(|n| n.trim_end_matches('.')).filter(|n| !n.trim().is_empty());
    let ips = me["TailscaleIPs"].as_array().map(Vec::as_slice).unwrap_or_default();
    Some(Info {
        name: name.map(str::to_owned),
        ip: ips.iter().find_map(|i| i.as_str()?.parse().ok()),
        running: root["BackendState"] == "Running",
    })
}
