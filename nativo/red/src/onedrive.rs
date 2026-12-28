//! Carpetas compartidas de OneDrive personal («Cualquier persona con el enlace»), sin iniciar sesión: se usa el mismo
//! permiso de invitado que la web de OneDrive al abrir un enlace compartido. Ese permiso dura una semana y hay que
//! «canjear» con él cada enlace compartido una vez; luego cada canción se descarga de una dirección fija con ese permiso
//! en la cabecera (sin enlaces que caduquen a la hora).

use crate::cancel::{Cancel, Gate, lock};
use crate::http::Request;
use crate::net::{Config, Net, read_text, write_atomic};
use crate::text::{base64_url, eq_ic};
use crate::time::{self, SECOND};
use crate::url::Url;
use crate::NetError;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const APP_ID: &str = "5cbed6ac-a083-4e14-b191-b4ba07653de2"; // la web de OneDrive
const REDEEM_RETRY: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
struct Links {
    /// Los enlaces compartidos configurados.
    all: Vec<String>,
    /// Enlaces caídos (hasta cuándo no probarlos): si no, cada petición lo intentaría otra vez con las demás esperando.
    failed: HashMap<String, Instant>,
}

#[derive(Default)]
struct Permit {
    token: Option<String>,
    expires: i64,
    obtained: i64,
    loaded: bool,
    redeemed: Vec<String>,
}

pub(crate) struct OneDrive {
    gate: Gate,
    links: Mutex<Links>,
    permit: Mutex<Permit>,
    file: PathBuf,
}

/// `online\onedrive.json`: así la primera canción tras abrir Echoplex no espera a pedir el permiso y canjearlo.
#[derive(Serialize, Deserialize, Default)]
#[serde(default, rename_all = "PascalCase")]
struct Saved {
    token: Option<String>,
    expires: String,
    redeemed: Vec<String>,
    #[serde(flatten)]
    other: serde_json::Map<String, serde_json::Value>,
}

/// ¿Es un enlace de OneDrive?
pub(crate) fn is_link(url: &Url, content_host: &str) -> bool {
    eq_ic(&url.host, "1drv.ms") || eq_ic(&url.host, "onedrive.live.com") || url.is_host(content_host)
}

/// Identificador del enlace compartido para la API («u!» + el enlace en base64 de direcciones).
pub(crate) fn share_id(link: &str) -> String {
    format!("u!{}", base64_url(link.trim().as_bytes()))
}

impl OneDrive {
    pub fn new(cfg: &Config) -> Self {
        OneDrive {
            gate: Gate::new(1),
            links: Mutex::default(),
            permit: Mutex::default(),
            file: cfg.data_dir.join("online").join("onedrive.json"),
        }
    }

    /// Un enlace compartido configurado: se canjea con el permiso de invitado antes de descargar nada.
    pub fn register(&self, link: &str) {
        let link = link.trim();
        let mut l = lock(&self.links);
        if !l.all.iter().any(|x| x == link) {
            l.all.push(link.to_owned());
        }
        l.failed.remove(link); // recién añadido o conectado: se prueba ya
    }

    pub fn unregister(&self, link: &str) {
        lock(&self.links).all.retain(|x| x != link.trim());
    }

    /// El permiso de invitado, con todos los enlaces compartidos configurados ya canjeados. Con `renew` se pide uno nuevo
    /// (OneDrive rechazó el que había), salvo que otro se acabe de pedir.
    pub fn token(&self, net: &Net, renew: bool, ct: &Cancel, until: Option<Instant>) -> Result<String, NetError> {
        let _turn = self.gate.enter(ct, until)?;
        // dentro del turno, `permit` solo lo usa este hilo; el cerrojo no se queda cogido mientras se espera a la red
        let mut p = std::mem::take(&mut *lock(&self.permit));
        let result = self.renew(net, &mut p, renew, ct, until);
        *lock(&self.permit) = p;
        result
    }

    fn renew(&self, net: &Net, p: &mut Permit, renew: bool, ct: &Cancel, until: Option<Instant>) -> Result<String, NetError> {
        if !p.loaded {
            self.load(p);
        }
        let now = time::now();
        let fresh = now - p.obtained < 15 * SECOND;
        let token = match &p.token {
            Some(t) if now <= p.expires && (!renew || fresh) => t.clone(),
            _ => {
                let clock = Instant::now();
                let body = serde_json::json!({ "appId": APP_ID }).to_string().into_bytes();
                let req = Request::post(&net.cfg.sites.onedrive_token, "application/json; charset=utf-8", body);
                let json = net.send_online(req, ct, until)?.check()?.json(until)?;
                let token = json["token"].as_str().ok_or_else(|| NetError::msg("OneDrive no dio el permiso de invitado"))?.to_owned();
                p.expires = json["expiryTimeUtc"].as_str().and_then(time::from_iso).map_or(now + time::DAY, |t| t - 3600 * SECOND);
                p.obtained = time::now();
                p.redeemed.clear();
                p.token = Some(token.clone());
                net.trace(|| format!("OneDrive: permiso de invitado nuevo en {} ms", clock.elapsed().as_millis()));
                token
            }
        };
        let pending: Vec<String> = {
            let l = lock(&self.links);
            let now = Instant::now();
            l.all.iter().filter(|x| !p.redeemed.contains(x) && l.failed.get(*x).is_none_or(|t| now >= *t)).cloned().collect()
        };
        if !pending.is_empty() {
            // a la vez: uno que no conteste no retrasa a los demás
            let done: Vec<bool> = std::thread::scope(|s| {
                let token = &token;
                let others: Vec<_> = pending[1..].iter().map(|l| (l, s.spawn(move || self.redeem(net, l, token, ct, until)))).collect();
                let first = self.redeem(net, &pending[0], token, ct, until);
                std::iter::once(first).chain(others.into_iter().map(|(_, h)| h.join().unwrap_or(false))).collect()
            });
            p.redeemed.extend(pending.into_iter().zip(done).filter(|(_, ok)| *ok).map(|(l, _)| l));
            if ct.is_cancelled() {
                return Err(NetError::Cancelled);
            }
            self.save(p);
        }
        Ok(token)
    }

    fn redeem(&self, net: &Net, link: &str, token: &str, ct: &Cancel, until: Option<Instant>) -> bool {
        let clock = Instant::now();
        let limit = clock + Duration::from_secs(30);
        let req = Request::get(format!("{}/shares/{}/driveitem?$select=id", net.cfg.sites.onedrive_api, share_id(link)))
            .header("Authorization", format!("Badger {token}"))
            .header("Prefer", "autoredeem");
        match net.send_online(req, ct, Some(until.map_or(limit, |u| u.min(limit)))) {
            Ok(resp) => {
                net.trace(|| format!("OneDrive: enlace compartido canjeado ({}) en {} ms", resp.status, clock.elapsed().as_millis()));
                // no por el permiso ni por el servidor ocupado: es el enlace
                if (400..500).contains(&resp.status) && !matches!(resp.status, 401 | 408 | 429) {
                    self.mark_failed(link);
                }
                resp.ok()
            }
            Err(e) => {
                // 30 s sin contestar (sin conexión falla al momento). Si lo que se acabó es el tiempo de quien lo pedía, el
                // enlace no tiene la culpa
                if e == NetError::Timeout && Instant::now() >= limit {
                    self.mark_failed(link);
                }
                false
            }
        }
    }

    fn mark_failed(&self, link: &str) {
        lock(&self.links).failed.insert(link.to_owned(), Instant::now() + REDEEM_RETRY);
    }

    fn load(&self, p: &mut Permit) {
        p.loaded = true;
        let Some(s) = read_text(&self.file).ok().and_then(|t| serde_json::from_str::<Saved>(&t).ok()) else { return };
        let Some(expires) = time::from_iso(&s.expires) else { return };
        if s.token.is_none() || time::now() > expires {
            return; // se pedirá uno nuevo
        }
        p.token = s.token;
        p.expires = expires;
        p.redeemed = s.redeemed;
    }

    fn save(&self, p: &Permit) {
        let mut s = read_text(&self.file).ok().and_then(|t| serde_json::from_str::<Saved>(&t).ok()).unwrap_or_default();
        s.token = p.token.clone();
        s.expires = time::to_iso(p.expires);
        s.redeemed = p.redeemed.clone();
        if let Ok(b) = serde_json::to_vec(&s) {
            let _ = write_atomic(&self.file, &b); // sin guardar: se pedirá otra vez al abrir
        }
    }
}
