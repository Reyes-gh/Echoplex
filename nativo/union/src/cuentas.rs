//! Last.fm y ListenBrainz: conectar, desconectar y lo que pasa si quitan el permiso.

use crate::nucleo::{Nucleo, hilo, tomar};
use crate::Aviso;
use datos::ajustes::Ajustes;
use datos::secreto;
use red::{Accounts, Cancel, LastFmSession, Scrobbler, ScrobblerEvents, Service};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Weak};
use std::time::Duration;

const PERDIDA: &str = "Se perdió la conexión (¿se quitó el permiso?). Vuelve a conectar: lo pendiente se enviará entonces.";

pub(crate) fn de_ajustes(a: &Ajustes) -> Accounts {
    let abrir = |s: &Option<String>| s.as_deref().and_then(secreto::descifrar).unwrap_or_default();
    Accounts {
        lastfm_key: a.last_fm_key.clone().unwrap_or_default(),
        lastfm_secret: abrir(&a.last_fm_secret),
        lastfm_session: abrir(&a.last_fm_session),
        listenbrainz_token: abrir(&a.listen_brainz_token),
    }
}

pub(crate) struct Avisos(pub Weak<Nucleo>);

impl ScrobblerEvents for Avisos {
    fn changed(&self) {
        if let Some(n) = self.0.upgrade() {
            n.aviso(Aviso::Cuentas);
        }
    }
    fn auth_lost(&self, s: Service) {
        if let Some(n) = self.0.upgrade() {
            n.desconectar_cuenta(s, false);
            n.aviso(Aviso::Cuenta(s, Some(PERDIDA.into())));
        }
    }
}

impl Nucleo {
    /// El que envía las escuchas, si hay alguna cuenta conectada.
    pub(crate) fn cuentas(&self) -> Option<&Arc<Scrobbler>> {
        self.scrobbler.get().filter(|s| s.is_on(Service::LastFm) || s.is_on(Service::ListenBrainz))
    }

    fn cambiar_cuentas(self: &Arc<Self>, f: impl FnOnce(&mut Ajustes)) {
        let cuentas = {
            let mut a = tomar(&self.ajustes);
            f(&mut a);
            de_ajustes(&a)
        };
        self.apuntar_ajustes();
        if let Some(s) = self.scrobbler.get() {
            s.set_accounts(cuentas);
        }
    }

    /// `olvidar`: también lo pendiente de enviar.
    pub(crate) fn desconectar_cuenta(self: &Arc<Self>, s: Service, olvidar: bool) {
        if s == Service::LastFm {
            self.intento_lastfm.fetch_add(1, SeqCst);
        }
        self.cambiar_cuentas(|a| match s {
            Service::LastFm => (a.last_fm_session, a.last_fm_user) = (None, None),
            Service::ListenBrainz => (a.listen_brainz_token, a.listen_brainz_user) = (None, None),
        });
        if olvidar && let Some(e) = self.scrobbler.get() {
            e.forget(s);
        }
        self.aviso(Aviso::Cuenta(s, None));
    }

    /// Pide el permiso, da a la app la página en la que se aprueba y espera a que se apruebe (hasta 5 minutos).
    pub(crate) fn conectar_lastfm(self: &Arc<Self>, clave: &str, secreto: &str) {
        let (clave, secreto) = (clave.trim().to_owned(), secreto.trim().to_owned());
        let decir = |n: &Nucleo, t: &str| n.aviso(Aviso::Cuenta(Service::LastFm, Some(t.into())));
        if clave.is_empty() || secreto.is_empty() {
            return decir(self, "Pega la API key y el Shared secret de tu cuenta de API de Last.fm.");
        }
        let intento = self.intento_lastfm.fetch_add(1, SeqCst) + 1;
        decir(self, "Conectando…");
        let n = self.clone();
        hilo("last.fm", move || {
            let ct = Cancel::new();
            let vale = || n.intento_lastfm.load(SeqCst) == intento && !n.cerrado.load(SeqCst);
            let ficha = match Scrobbler::lastfm_token(&n.red, &clave, &secreto, &ct) {
                _ if !vale() => return,
                Ok(f) => f,
                Err(e) => return decir(&n, &e),
            };
            n.aviso(Aviso::AbrirWeb(Scrobbler::lastfm_auth_url(&clave, &ficha)));
            decir(&n, "Pulsa «Yes, allow access» en la página de Last.fm que se ha abierto en el navegador…");
            for _ in 0..100 {
                std::thread::sleep(Duration::from_secs(3));
                if !vale() {
                    return;
                }
                match Scrobbler::lastfm_session(&n.red, &clave, &secreto, &ficha, &ct) {
                    _ if !vale() => return,
                    LastFmSession::Connected { session, user } => {
                        n.cambiar_cuentas(|a| {
                            a.last_fm_key = Some(clave.clone());
                            a.last_fm_secret = secreto::cifrar(&secreto);
                            a.last_fm_session = secreto::cifrar(&session);
                            a.last_fm_user = Some(user);
                        });
                        n.aviso(Aviso::Cuenta(Service::LastFm, None));
                        return n.enviar_pendientes();
                    }
                    LastFmSession::Pending => {}
                    LastFmSession::Failed(e) => return decir(&n, &e),
                }
            }
            decir(&n, "No llegó el permiso. Vuelve a pulsar Conectar.");
        });
    }

    pub(crate) fn conectar_listenbrainz(self: &Arc<Self>, ficha: &str) {
        let ficha = ficha.trim().to_owned();
        let decir = |n: &Nucleo, t: &str| n.aviso(Aviso::Cuenta(Service::ListenBrainz, Some(t.into())));
        if ficha.is_empty() {
            return decir(self, "Pega tu token de usuario de ListenBrainz.");
        }
        decir(self, "Comprobando el token…");
        let n = self.clone();
        hilo("listenbrainz", move || match Scrobbler::listenbrainz_validate(&n.red, &ficha, &Cancel::new()) {
            Ok(usuario) => {
                n.cambiar_cuentas(|a| {
                    a.listen_brainz_token = secreto::cifrar(&ficha);
                    a.listen_brainz_user = Some(usuario);
                });
                n.aviso(Aviso::Cuenta(Service::ListenBrainz, None));
                n.enviar_pendientes();
            }
            Err(e) => decir(&n, &e),
        });
    }

    pub(crate) fn enviar_pendientes(&self) {
        if let Some(s) = self.scrobbler.get() {
            s.flush();
        }
    }
}
