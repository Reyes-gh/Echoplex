//! Los ajustes del usuario (settings.json), con los mismos nombres que en el archivo. Lo que ponga una versión más nueva y esta no
//! conozca se vuelve a guardar tal cual.

use crate::json::{Leido, Otros, a_bytes, apartar, escribir, leer};
use crate::rutas::{del_disco, unir};
use crate::temas;
use crate::texto::{clave, iguales};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_Music, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::GUID;

/// Una carpeta en línea (Drive, OneDrive, servidor web…).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct CarpetaEnLinea {
    pub id: String,
    pub name: String,
    pub url: String,
    /// Desconectada sigue en el panel lateral, pero no aporta canciones ni se le pide nada a la nube.
    pub enabled: bool,
    #[serde(flatten, with = "crate::json::otros")]
    pub otros: Otros,
}

impl Default for CarpetaEnLinea {
    fn default() -> Self {
        Self { id: String::new(), name: String::new(), url: String::new(), enabled: true, otros: None }
    }
}

/// Claves de carpeta o canción (rutas) y su valor. Se buscan sin mirar mayúsculas con [`de_ruta`].
pub type PorRuta<T> = BTreeMap<String, T>;

macro_rules! ajustes {
    ($($(#[$doc:meta])* $n:ident: $t:ty = $v:expr,)*) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "PascalCase", default)]
        pub struct Ajustes {
            $($(#[$doc])* pub $n: $t,)*
            #[serde(flatten, with = "crate::json::otros")]
            pub otros: Otros,
        }

        impl Default for Ajustes {
            fn default() -> Self {
                Self { $($n: $v,)* otros: None }
            }
        }
    };
}

ajustes! {
    /// Carpetas de música.
    music_roots: Vec<String> = Vec::new(),
    volume: f64 = 0.7,
    shuffle: bool = false,
    repeat: i32 = 0,
    auto_radio: bool = true,
    exclusive_mode: bool = false,
    exclusive_device_id: Option<String> = None,
    eq_enabled: bool = false,
    /// La X esconde Echoplex en la bandeja en vez de cerrarlo.
    close_to_tray: bool = false,
    online_sources: Option<Vec<CarpetaEnLinea>> = None,
    /// Ganancia de cada una de las 15 bandas en dB (`None` = todo plano).
    eq_gains: Option<Vec<f64>> = None,
    eq_preamp: f64 = 0.0,
    /// Segundos de fundido entre canciones (0 = apagado).
    crossfade: f64 = 0.0,
    crossfade_same_album: bool = true,
    remote_enabled: bool = false,
    remote_port: i32 = 4040,
    remote_user: String = "echoplex".into(),
    remote_away_kbps: i32 = 192,
    remote_tailscale: bool = false,
    /// Cifrada: ver [`crate::secreto`], como las de Last.fm y ListenBrainz.
    remote_password: Option<String> = None,
    global_hotkeys: bool = false,
    global_hotkey_shift: bool = false,
    last_fm_key: Option<String> = None,
    last_fm_secret: Option<String> = None,
    last_fm_session: Option<String> = None,
    last_fm_user: Option<String> = None,
    listen_brainz_token: Option<String> = None,
    listen_brainz_user: Option<String> = None,
    waveform_seek: bool = false,
    /// off, track, album o smart.
    normalization: String = "off".into(),
    eq_auto_headroom: bool = false,
    eq_preset: String = "flat".into(),
    /// Clave del tema: ver [`crate::temas`].
    theme: String = "light".into(),
    dark_theme: String = "dark".into(),
    light_theme: String = "light".into(),
    animations: bool = true,
    light_when_away: bool = true,
    neoplex: bool = false,
    neo_big_sidebar: bool = true,
    neo_sidebar_scale: f64 = 1.2,
    neo_sidebar_fit: bool = true,
    neo_hidden_nav: Option<Vec<String>> = None,
    neo_explore_foldable: bool = true,
    neo_explore_folded: bool = false,
    neo_now_playing: bool = true,
    neo_top_bar: bool = true,
    neo_mini_resize: bool = true,
    mini_scale: f64 = 1.0,
    neo_settings_resize: bool = true,
    settings_width: f64 = 0.0,
    settings_height: f64 = 0.0,
    /// Nombre del archivo en lugar del título de los metadatos.
    prefer_file_name: bool = false,
    /// Excepciones por carpeta al ajuste anterior.
    folder_file_names: Option<PorRuta<bool>> = None,
    /// Carátulas elegidas: carpeta y nombre del archivo en `covers`.
    custom_covers: Option<PorRuta<String>> = None,
    /// Desfase de la letra por canción, en segundos (positivo = la letra va antes).
    lyric_offsets: Option<PorRuta<f64>> = None,
    /// De dónde sale la letra de una canción si no es lo de siempre (la suya y, si no tiene, LRCLIB): lrclib o url.
    lyric_sources: Option<PorRuta<String>> = None,
    /// La dirección de la letra puesta a mano, por canción (se conserva aunque se use otra).
    lyric_urls: Option<PorRuta<String>> = None,
    show_big_cover: bool = false,
    only_local_folders: bool = false,
    folder_favorites_only: bool = false,
    online_lyrics: bool = false,
    bpm_from_deezer: bool = true,
    bpm_from_audio: bool = true,
    discord_presence: bool = false,
    /// artist, title o app.
    discord_show: String = "artist".into(),
    discord_play_state: bool = true,
    discord_upload_command: Option<String> = None,
    /// `None` = sin elegir todavía.
    discord_manual_covers: Option<bool> = None,
    auto_update: bool = true,
    skipped_version: Option<String> = None,
    sidebar_width: f64 = 260.0,
    column_order: Option<Vec<String>> = None,
    column_sizes: Option<BTreeMap<String, f64>> = None,
    hidden_columns: Option<Vec<String>> = None,
    right_panel_width: f64 = 330.0,
    zoom: f64 = 1.0,
    show_right_panel: bool = true,
    full_view_lyrics: bool = true,
    right_panel_tab: String = "queue".into(),
    width: f64 = 1440.0,
    height: f64 = 900.0,
    maximized: bool = false,
    last_song: Option<String> = None,
    last_context: Option<String> = None,
    /// folder:…, playlist:…, album:…, artist:…, favorites
    recent_contexts: Vec<String> = Vec::new(),
}

/// El valor de una ruta en uno de los mapas de los ajustes, sin mirar mayúsculas.
pub fn de_ruta<'a, T>(m: &'a Option<PorRuta<T>>, ruta: &str) -> Option<&'a T> {
    let m = m.as_ref()?;
    m.get(ruta).or_else(|| m.iter().find(|(k, _)| iguales(k, ruta)).map(|x| x.1))
}

/// Lo pone (o lo quita, con `None`); el mapa vacío se queda en nada, como en C#. Da el que había.
pub fn poner_ruta<T>(m: &mut Option<PorRuta<T>>, ruta: &str, valor: Option<T>) -> Option<T> {
    let mapa = m.get_or_insert_default();
    let suya = if mapa.contains_key(ruta) { Some(ruta.to_owned()) } else { mapa.keys().find(|k| iguales(k, ruta)).cloned() };
    let habia = suya.and_then(|k| mapa.remove(&k));
    if let Some(v) = valor {
        mapa.insert(ruta.to_owned(), v);
    }
    if mapa.is_empty() {
        *m = None;
    }
    habia
}

fn carpeta_de_windows(cual: &GUID) -> Option<String> {
    // SAFETY: la cadena que da acaba en cero y es nuestra: se suelta aquí.
    unsafe {
        let p = SHGetKnownFolderPath(cual, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.as_ptr().cast()));
        s
    }
}

/// %LocalAppData%\Echoplex, o la carpeta de ECHOPLEX_DATA (las pruebas usan una copia y nunca tocan los datos de verdad).
pub fn carpeta_de_datos() -> String {
    if let Some(d) = std::env::var("ECHOPLEX_DATA").ok().filter(|d| !d.is_empty()) {
        return d;
    }
    let base = carpeta_de_windows(&FOLDERID_LocalAppData).or_else(|| std::env::var("LOCALAPPDATA").ok()).unwrap_or_else(|| ".".into());
    unir(&base, "Echoplex")
}

/// Los ajustes y dónde se guardan.
pub struct Almacen {
    ruta: String,
    /// No se pudieron leer porque otro programa los tenía cogidos: esta vez van los de fábrica, y no se guardan encima.
    pub ilegibles: bool,
}

impl Ajustes {
    /// Lee settings.json de esa carpeta. Si está dañado, lo aparta y usa la copia de la última vez que se leyó bien.
    pub fn cargar(datos: &str) -> (Self, Almacen) {
        let ruta = unir(datos, "settings.json");
        let copia = format!("{ruta}.bak");
        let leido = leer::<Map<String, Value>>(&ruta).y_luego(Self::de_json);
        let mut almacen = Almacen { ruta: ruta.clone(), ilegibles: false };
        let a = match leido {
            Leido::Bien(a) => {
                let _ = std::fs::copy(del_disco(&ruta), del_disco(&copia));
                Some(a)
            }
            Leido::Danado => {
                apartar(&ruta);
                leer::<Map<String, Value>>(&copia).y_luego(Self::de_json).bien()
            }
            Leido::Cogido => {
                almacen.ilegibles = true;
                None
            }
            Leido::Falta => None,
        };
        let mut a = a.unwrap_or_default();
        if a.music_roots.is_empty()
            && let Some(m) = carpeta_de_windows(&FOLDERID_Music).filter(|m| del_disco(m).is_dir())
        {
            a.music_roots.push(m);
        }
        (a, almacen)
    }

    fn de_json(mut m: Map<String, Value>) -> Option<Self> {
        // el ajuste antiguo de una sola carpeta
        let vieja = m.remove("MusicRoot").and_then(|v| v.as_str().filter(|s| !s.trim().is_empty()).map(str::to_owned));
        // un campo a null vale lo de fábrica; los que no se conocen se quedan como vengan
        let nulos: Vec<String> = m.iter().filter(|(_, v)| v.is_null()).map(|(k, _)| k.clone()).collect();
        nulos.iter().for_each(|k| drop(m.remove(k)));
        let mut a: Self = serde_json::from_value(Value::Object(m)).ok()?;
        if !nulos.is_empty() {
            let propios = serde_json::to_value(Self::default()).ok()?;
            for k in nulos.into_iter().filter(|k| propios.get(k).is_none()) {
                a.otros.get_or_insert_default().insert(k, Value::Null);
            }
        }
        if a.music_roots.is_empty() {
            a.music_roots.extend(vieja);
        }
        let hay = |k: &str, oscuro: Option<bool>| temas::todos().iter().any(|t| t.clave == k && oscuro.is_none_or(|o| t.oscuro == o));
        if !hay(&a.theme, None) {
            a.theme = "light".into();
        }
        if !hay(&a.dark_theme, Some(true)) {
            a.dark_theme = "dark".into();
        }
        if !hay(&a.light_theme, Some(false)) {
            a.light_theme = "light".into();
        }
        Some(a)
    }

    /// ¿Esta carpeta enseña nombres de archivo? Manda la más cercana hacia arriba con ajuste propio; si no, el general.
    pub fn usa_nombres(&self, carpeta: &str) -> bool {
        let mut dir = Some(carpeta);
        while let Some(d) = dir.filter(|d| !d.is_empty()) {
            if let Some(si) = de_ruta(&self.folder_file_names, d) {
                return *si;
            }
            dir = crate::rutas::padre(d);
        }
        self.prefer_file_name
    }

    /// Fija el modo de una carpeta; sus subcarpetas la siguen (se quitan sus excepciones). `None`: vuelve a seguir a la de encima.
    pub fn poner_nombres(&mut self, carpeta: &str, si: Option<bool>) {
        if si.is_some()
            && let Some(m) = &mut self.folder_file_names
        {
            m.retain(|k, _| !crate::rutas::dentro(k, carpeta));
        }
        poner_ruta(&mut self.folder_file_names, carpeta, si);
    }

    /// Las excepciones, como las pide [`crate::Biblioteca::aplicar_nombres`].
    pub fn excepciones(&self) -> std::collections::HashMap<String, bool> {
        self.folder_file_names.iter().flatten().map(|(k, v)| (clave(k), *v)).collect()
    }

    /// Apunta que ha empezado a sonar un contexto (los de Inicio → Reproducido recientemente).
    pub fn apuntar_reciente(&mut self, contexto: &str) {
        let tipo = contexto.split_once(':').map_or(contexto, |x| x.0);
        if !matches!(tipo, "folder" | "playlist" | "album" | "artist" | "favorites") {
            return;
        }
        if let Some(i) = self.recent_contexts.iter().position(|c| c == contexto) {
            self.recent_contexts.remove(i);
        }
        self.recent_contexts.insert(0, contexto.to_owned());
        self.recent_contexts.truncate(16);
    }
}

impl Almacen {
    /// A un temporal y luego en su sitio: un cierre a medias nunca deja los ajustes rotos.
    pub fn guardar(&self, a: &Ajustes) -> std::io::Result<()> {
        if self.ilegibles {
            return Ok(());
        }
        let b = a_bytes(a, true)?;
        escribir(&self.ruta, false, |w| w.write_all(&b))
    }
}
