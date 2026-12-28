//! Lo que hace falta para conectar el móvil: contraseña, direcciones del PC y lo que lleva el código QR.

use crate::win;
use std::net::Ipv4Addr;
use windows::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, AF_UNSPEC, SOCKADDR_IN};

/// Una contraseña de 16 letras y cifras, sin las que se confunden (0/O, 1/l/I).
pub fn nueva_clave() -> String {
    const LETRAS: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut clave = String::with_capacity(16);
    while clave.len() < 16 {
        let mut b = [0; 1];
        win::aleatorio(&mut b);
        // sin favorecer a las primeras
        if usize::from(b[0]) < 256 / LETRAS.len() * LETRAS.len() {
            clave.push(LETRAS[usize::from(b[0]) % LETRAS.len()] as char);
        }
    }
    clave
}

/// El usuario que escribe el usuario, sin espacios (vacío: no vale).
pub fn limpiar_usuario(u: &str) -> String {
    u.chars().filter(|c| !c.is_whitespace()).collect()
}

/// El texto del QR para la app Echoplex del móvil: con escanearlo queda conectada.
pub fn enlace_qr(equipo: &str, casa: Option<Ipv4Addr>, puerto: u16, fuera: Option<&str>, usuario: &str, clave: &str) -> String {
    let e = red::text::escape;
    let casa = casa.map_or(String::new(), |ip| format!("http://{ip}:{puerto}"));
    format!("echoplex://conectar?v=1&n={}&l={}&r={}&u={}&p={}", e(equipo), e(&casa), e(fuera.unwrap_or("")), e(usuario), e(clave))
}

/// El nombre de este PC en Tailscale: echoplex-<nombre del equipo>.
pub fn nombre_tailscale(equipo: &str) -> String {
    let limpio: String = equipo.to_lowercase().chars().map(|c| if matches!(c, 'a'..='z' | '0'..='9' | '-') { c } else { '-' }).collect();
    format!("echoplex-{}", limpio.trim_matches('-'))
}

/// Las direcciones de este PC en la red de casa; la que tiene puerta de enlace, primero. Sin ninguna, se escribe `localhost`.
pub fn direcciones_locales() -> Vec<Ipv4Addr> {
    let mut size = 16 * 1024u32;
    let mut data: Vec<u64> = Vec::new(); // alineado
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    for _ in 0..4 {
        data = vec![0; (size as usize).div_ceil(8)];
        let r = unsafe { GetAdaptersAddresses(u32::from(AF_UNSPEC.0), flags, None, Some(data.as_mut_ptr().cast()), &mut size) };
        if r == 0 {
            break;
        }
        data.clear();
        if r != ERROR_BUFFER_OVERFLOW.0 {
            break; // sin red
        }
    }
    let mut todas: Vec<(bool, Ipv4Addr)> = Vec::new();
    if data.is_empty() {
        return Vec::new();
    }
    // la lista vive en `data`
    unsafe {
        let mut a: *const IP_ADAPTER_ADDRESSES_LH = data.as_ptr().cast();
        while let Some(ad) = a.as_ref() {
            a = ad.Next;
            if ad.OperStatus != IfOperStatusUp || matches!(ad.IfType, IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL) {
                continue;
            }
            let mut puerta = false;
            let mut g = ad.FirstGatewayAddress;
            while let Some(x) = g.as_ref() {
                puerta |= x.Address.lpSockaddr.as_ref().is_some_and(|s| s.sa_family == AF_INET);
                g = x.Next;
            }
            let mut u = ad.FirstUnicastAddress;
            while let Some(x) = u.as_ref() {
                u = x.Next;
                if let Some(s) = x.Address.lpSockaddr.as_ref().filter(|s| s.sa_family == AF_INET) {
                    let v4 = &*(s as *const _ as *const SOCKADDR_IN);
                    let ip = Ipv4Addr::from(v4.sin_addr.S_un.S_addr.to_ne_bytes());
                    if !ip.is_link_local() && !red::tailscale::is_tailscale_address(ip.into()) {
                        todas.push((puerta, ip));
                    }
                }
            }
        }
    }
    todas.sort_by_key(|x| !x.0);
    let mut sale: Vec<Ipv4Addr> = Vec::new();
    for (_, ip) in todas {
        if !sale.contains(&ip) {
            sale.push(ip);
        }
    }
    sale
}
