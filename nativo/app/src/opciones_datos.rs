//! Lo que Ajustes enseña y cambia: los datos que pide el diseño, sus listas y lo que hace cada botón.
use crate::app::{App, app};
use crate::columnas::{self, ve};
use crate::mando::{self, pon, toast, toast_de};
use crate::modelos::{lista, t};
use crate::opciones::{abierto, anade, en, escapa, marca, pon_en, xml};
use crate::paginas::Destino;
use datos::formato::miles;
use motor::arbol::{Id, Modelo, V};
use motor::ventana::Ventana;
use red::Service;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use union_echoplex::Aviso;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Lo que llega de fuera (aunque Ajustes esté cerrado) y lo que solo vive mientras está abierto.
#[derive(Default)]
struct Estados {
    discord: Option<String>,
    movil: Option<String>,
    acceso: Option<String>,
    /// Los atajos globales que ya tiene otro programa.
    atajos: Option<String>,
    lastfm: Option<String>,
    listenbrainz: Option<String>,
    en_linea: HashMap<String, String>,
    /// La que se está añadiendo: (nombre, dirección).
    anadiendo: (String, String),
    /// Canciones que se están midiendo, y cómo va.
    midiendo: Option<u32>,
    medida: Option<String>,
    abre_enlace: bool,
    fuera: Option<String>,
    /// Listas ya hechas, con de qué salieron: rehacerlas en cada pintado sería rehacer sus filas.
    carpetas: Option<(String, V)>,
    enlinea: Option<(String, V)>,
    /// Lo que cuesta mirar, una vez por apertura.
    casa_en_red: Option<String>,
    clave: Option<String>,
}
thread_local! {
    static E: RefCell<Estados> = RefCell::default();
    static ACTIVA: Cell<usize> = const { Cell::new(0) };
}

/// Al abrir y al cerrar: lo calculado se vuelve a mirar.
pub fn olvida() {
    E.with(|e| {
        let mut e = e.borrow_mut();
        (e.carpetas, e.enlinea, e.casa_en_red, e.clave) = (None, None, None, None);
    });
    ACTIVA.with(|a| a.set(0));
}
pub fn activa(i: usize) {
    ACTIVA.with(|a| a.set(i));
}
pub fn cual_activa() -> usize {
    ACTIVA.with(|a| a.get())
}
pub fn segundos(s: f64) -> String {
    format!("{s:.1}").trim_end_matches(".0").replace('.', ",")
}
fn canciones(n: usize) -> String {
    if n == 1 { "1 canción".into() } else { format!("{} canciones", miles(n as i64)) }
}
fn o_nada(x: &Option<String>) -> V {
    x.as_ref().map_or(V::Nada, t)
}

// ---------- la barra lateral y los temas ----------

struct Nav {
    i: usize,
    icono: V,
    hijos: V,
}
impl Modelo for Nav {
    fn tipo(&self) -> &str {
        "SettingsNavItem"
    }
    fn dame(&self, p: &str) -> V {
        match p {
            "Indice" => V::Num(self.i as f64),
            "Title" => t(crate::opciones::SECCIONES[self.i].0),
            "Icon" => self.icono.clone(),
            "Children" => self.hijos.clone(),
            "IsActive" => V::Si(cual_activa() == self.i || crate::opciones::SECCIONES[cual_activa()].2 == Some(self.i)),
            _ => V::Nada,
        }
    }
}

fn navegacion(v: &mut Ventana) -> V {
    let icono = |v: &mut Ventana, i: usize| {
        let trazo = |v: &mut Ventana, estilo: &str, lado: u32, grueso: &str| {
            xml(v, &format!(r#"<Path Style="{{StaticResource {estilo}}}" Width="{lado}" Height="{lado}" StrokeThickness="{grueso}" Stroke="{{Binding Foreground, RelativeSource={{RelativeSource AncestorType=ContentControl}}}}"/>"#)).map_or(V::Nada, V::Nodo)
        };
        match i {
            0 => t("\u{E790}"), 6 => t("\u{E8F1}"), 12 => t("\u{E9E9}"), 16 => trazo(v, "SingMicIcon", 16, "1.3"), 18 => trazo(v, "DiscordIcon", 17, "1.2"),
            22 => t("\u{E81C}"), 25 => t("\u{E8EA}"), 28 => t("\u{E770}"), 32 => t("\u{E895}"), _ => V::Nada,
        }
    };
    let s = crate::opciones::SECCIONES;
    let sin_notas = crate::opciones::sin_notas();
    let mut r = vec![];
    for i in (0..s.len()).filter(|&i| s[i].2.is_none()) {
        let hijos = (0..s.len()).filter(|&h| s[h].2 == Some(i) && !(sin_notas && s[h].1 == "SubReleaseNotes")).map(|h| V::Modelo(Rc::new(Nav { i: h, icono: V::Nada, hijos: lista(vec![]) }))).collect();
        let icono = icono(v, i);
        r.push(V::Modelo(Rc::new(Nav { i, icono, hijos: lista(hijos) })));
    }
    lista(r)
}

struct Color(&'static datos::temas::Tema);
impl Modelo for Color {
    fn tipo(&self) -> &str {
        "ThemeInfo"
    }
    fn dame(&self, p: &str) -> V {
        let c = |c: u32| t(format!("#{c:06X}"));
        match p {
            "Name" => t(self.0.nombre),
            "Bg" => c(self.0.fondo),
            "Sidebar" => c(self.0.lateral),
            "Text" => c(self.0.texto),
            "Accent" => c(self.0.acento),
            _ => V::Nada,
        }
    }
}
struct Opcion(&'static datos::temas::Tema);
impl Modelo for Opcion {
    fn tipo(&self) -> &str {
        "ThemeOption"
    }
    fn dame(&self, p: &str) -> V {
        match p {
            "Clave" => t(self.0.clave),
            "Info" => V::Modelo(Rc::new(Color(self.0))),
            "IsSelected" => V::Si(app().ajustes.borrow().theme == self.0.clave),
            _ => V::Nada,
        }
    }
}
struct Grupo {
    nombre: String,
    glifo: &'static str,
    abierto: Cell<bool>,
    grupos: V,
    temas: V,
    claves: Vec<&'static str>,
}
impl Modelo for Grupo {
    fn tipo(&self) -> &str {
        "ThemeGroup"
    }
    fn dame(&self, p: &str) -> V {
        match p {
            "Name" => t(&self.nombre),
            "Glyph" => t(self.glifo),
            "IsOpen" => V::Si(self.abierto.get()),
            "Groups" => self.grupos.clone(),
            "Themes" => self.temas.clone(),
            "Summary" => {
                let a = app().ajustes.borrow();
                let n = self.claves.len();
                t(match self.claves.iter().find(|c| **c == a.theme) { Some(c) => format!("{n} · {}", datos::temas::tema(c).nombre), None => n.to_string() })
            }
            _ => V::Nada,
        }
    }
    fn pon(&self, p: &str, v: V) {
        if p == "IsOpen" {
            self.abierto.set(v.si());
            app().despues(|w| w.a.cambia());
        }
    }
}
fn grupo(nombre: &str, glifo: &'static str, grupos: V, temas: &[&'static datos::temas::Tema], claves: Vec<&'static str>) -> V {
    let temas = lista(temas.iter().map(|x| V::Modelo(Rc::new(Opcion(x)))).collect());
    V::Modelo(Rc::new(Grupo { nombre: nombre.into(), glifo, abierto: Cell::new(true), grupos, temas, claves }))
}
fn temas(v: &mut Ventana) {
    let todos = datos::temas::todos();
    let propios = lista(todos.iter().filter(|x| x.familia.is_none()).map(|x| V::Modelo(Rc::new(Opcion(x)))).collect());
    pon_en(v, "ThemeList", "ItemsSource", propios);
    let categorias = [("Claros", "\u{E706}", false), ("Oscuros", "\u{E708}", true)].map(|(nombre, glifo, oscuro)| {
        let (mut familias, mut claves) = (vec![], vec![]);
        for (f, familia) in datos::temas::FAMILIAS.iter().enumerate() {
            let suyos: Vec<_> = todos.iter().filter(|x| x.oscuro == oscuro && x.familia == Some(f as u8)).collect();
            if !suyos.is_empty() {
                claves.extend(suyos.iter().map(|x| x.clave));
                familias.push(grupo(familia, "", lista(vec![]), &suyos, suyos.iter().map(|x| x.clave).collect()));
            }
        }
        grupo(nombre, glifo, lista(familias), &[], claves)
    });
    pon_en(v, "ThemeCategories", "ItemsSource", lista(categorias.into()));
}

// ---------- chips de columnas y de Neoplex ----------

const COLUMNAS: &[(&str, &str, &str, bool)] = &[("number", "Número", "#", false), ("title", "Título", "Aa", false), ("artist", "Artista", "\u{E77B}", true), ("album", "Álbum", "\u{E93C}", true), ("format", "Tipo", "\u{E8EC}", true), ("bpm", "BPM", "♩", false), ("fav", "Favorita", "\u{EB51}", true), ("duration", "Duración", "\u{E823}", true)];
const ACCESOS: &[(&str, &str, &str)] = &[("home", "Inicio", "\u{E80F}"), ("search", "Buscar", "\u{E721}"), ("favorites", "Favoritas", "\u{EB52}"), ("history", "Historial", "\u{E81C}"), ("recent", "Añadidas recientemente", "\u{E710}"), ("stats", "Tu resumen", "\u{E9D2}"), ("artists", "Artistas", "\u{E77B}"), ("albums", "Álbumes", "\u{E93C}"), ("genres", "Géneros", "\u{E8D6}")];

fn chip(v: &mut Ventana, panel: Id, clave: &str, nombre: &str, glifo: &str, icono: bool, extra: &str) -> Option<Id> {
    let letra = if icono { r#"FontSize="12" FontFamily="{StaticResource IconFont}""# } else { r#"FontSize="13" FontWeight="SemiBold""# };
    anade(v, panel, &format!(r#"<ToggleButton Style="{{StaticResource ColumnChip}}" Tag="{clave}" {extra}><StackPanel Orientation="Horizontal"><TextBlock Text="{}" {letra} VerticalAlignment="Center" Margin="0,0,7,0" Opacity="0.8"/><TextBlock Text="{}" FontSize="13" VerticalAlignment="Center"/></StackPanel></ToggleButton>"#, escapa(glifo), escapa(nombre)))
}
fn chips_columnas(v: &mut Ventana) {
    let Some(panel) = en(v, "ColumnSwitches") else { return };
    v.a.vacia(panel);
    let orden: Vec<_> = std::iter::once("number".to_owned()).chain(v.a.columnas.cols.iter().map(|c| c.clave.to_string())).collect();
    for k in orden {
        let Some(&(k, nombre, glifo, icono)) = COLUMNAS.iter().find(|x| x.0 == k) else { continue };
        if let Some(i) = chip(v, panel, k, nombre, glifo, icono, r#"Click="Aj_Col_Click" ToolTip="Mostrar u ocultar la columna""#) {
            let si = ve(&v.a.columnas, k);
            v.a.cambia_estado(i, "IsChecked", |e| e.marcado = si);
        }
    }
}

/// Lo que se crea al abrir: listas fijas y chips.
pub fn chips(v: &mut Ventana) {
    let nav = navegacion(v);
    pon_en(v, "NavList", "ItemsSource", nav);
    temas(v);
    chips_columnas(v);
    if let Some(panel) = en(v, "NeoNavChips") {
        let ocultos = app().ajustes.borrow().neo_hidden_nav.clone().unwrap_or_default();
        for (k, nombre, glifo) in ACCESOS {
            if let Some(i) = chip(v, panel, k, nombre, glifo, true, r#"Click="Aj_Neo_Click" ToolTip="Quitar o poner en el menú de la izquierda""#) {
                let si = !ocultos.iter().any(|x| x == k);
                v.a.cambia_estado(i, "IsChecked", |e| e.marcado = si);
            }
        }
    }
    medidas(v);
}
fn medidas(v: &mut Ventana) {
    let (etiquetas, medidas, total) = app().casa(|c| c.resumen_volumen());
    pon_en(v, "NormSummary", "Text", t(format!("{} de {} canciones con su volumen conocido ({} por etiquetas ReplayGain, {} medidas por Echoplex).", miles((etiquetas + medidas) as i64), miles(total as i64), miles(etiquetas as i64), miles(medidas as i64))));
    pon_en(v, "MeasureButtonText", "Text", t(if E.with(|e| e.borrow().midiendo.is_some()) { "Parar" } else { "Medir la biblioteca" }));
}

// ---------- carpetas ----------

/// Una fila de carpeta, de disco o en línea.
struct Fila {
    tipo: &'static str,
    id: String,
    nombre: String,
    url: String,
    detalle: String,
    existe: bool,
    conectada: Cell<bool>,
    ocupada: bool,
}
impl Modelo for Fila {
    fn tipo(&self) -> &str {
        self.tipo
    }
    fn dame(&self, p: &str) -> V {
        match p {
            "Id" => t(&self.id),
            "Name" => t(&self.nombre),
            "Url" => t(&self.url),
            "Path" => t(&self.id),
            "Detail" => t(&self.detalle),
            "Exists" => V::Si(self.existe),
            "Enabled" => V::Si(self.conectada.get()),
            "IsBusy" => V::Si(self.ocupada),
            _ => V::Nada,
        }
    }
    fn pon(&self, p: &str, v: V) {
        if p == "Enabled" {
            self.conectada.set(v.si());
        }
    }
}
fn cuantas(a: &App, ruta: &str) -> (usize, bool) {
    a.con_biblioteca(|b| b.buscar_carpeta(ruta).map_or((0, false), |c| (b.carpeta(c).total as usize, b.presentes().contains(&c))))
}
fn carpetas() -> V {
    let a = app();
    let raices: Vec<String> = a.ajustes.borrow().music_roots.iter().filter(|r| !a.nucleo.linea.0.is_online(r)).cloned().collect();
    let filas: Vec<(String, usize, bool)> = raices.into_iter().map(|r| { let (n, si) = cuantas(a, &r); (r, n, si) }).collect();
    let de = format!("{filas:?}");
    if let Some((k, x)) = E.with(|e| e.borrow().carpetas.clone()) && k == de {
        return x;
    }
    let x = lista(filas.into_iter().map(|(r, n, existe)| {
        let nombre = datos::rutas::nombre(&r);
        let nombre = if nombre.is_empty() { r.clone() } else { nombre.to_owned() };
        let detalle = if existe { format!("{r} · {}", canciones(n)) } else { format!("No se encuentra: {r}") };
        V::Modelo(Rc::new(Fila { tipo: "MusicFolderItem", id: r, nombre, url: String::new(), detalle, existe, conectada: Cell::new(true), ocupada: false }))
    }).collect());
    E.with(|e| e.borrow_mut().carpetas = Some((de, x.clone())));
    x
}
fn en_linea() -> V {
    let a = app();
    let linea = &a.nucleo.linea.0;
    let mut filas: Vec<(String, String, String, bool, String, bool)> = linea.sources().into_iter().map(|s| {
        let estado = E.with(|e| e.borrow().en_linea.get(&s.id).cloned());
        let ocupada = estado.as_ref().is_some_and(|x| x.ends_with('…') || x.starts_with("Comprobando"));
        let detalle = if !s.enabled { "Desconectada".into() } else { estado.unwrap_or_else(|| canciones(cuantas(a, &linea.root_path(&s)).0)) };
        (s.id, s.name, s.url, s.enabled, detalle, ocupada)
    }).collect();
    E.with(|e| {
        let e = e.borrow();
        if let Some(x) = e.en_linea.get("") {
            filas.push((String::new(), e.anadiendo.0.clone(), e.anadiendo.1.clone(), true, x.clone(), true));
        }
    });
    let de = format!("{filas:?}");
    if let Some((k, x)) = E.with(|e| e.borrow().enlinea.clone()) && k == de {
        return x;
    }
    let x = lista(filas.into_iter().map(|(id, nombre, url, si, detalle, ocupada)| V::Modelo(Rc::new(Fila { tipo: "OnlineFolderItem", id, nombre, url, detalle, existe: true, conectada: Cell::new(si), ocupada }))).collect());
    E.with(|e| e.borrow_mut().enlinea = Some((de, x.clone())));
    x
}

/// Dos campos, como en C#: la dirección y el nombre.
fn anade_en_linea(v: &mut Ventana) {
    let n = app().nucleo.linea.0.sources().len() + 1;
    let mensaje = "Una carpeta compartida de Google Drive u OneDrive («Cualquier persona con el enlace»), el listado de carpetas de un servidor web o un archivo de audio. Se escucha desde la nube, sin copiar nada a tu PC.";
    mando::pregunta(v, "Añadir carpeta en línea", mensaje, Some(""), "Añadir", false, |v, url| {
        let nombre = mando::id(v, "DialogHost").and_then(|h| v.a.con_nombre(h, "Input2")).and_then(|i| v.a.nombres.busca("Text").map(|p| v.a.valor(i, p).texto().trim().to_owned())).unwrap_or_default();
        E.with(|e| e.borrow_mut().anadiendo = (if nombre.is_empty() { "Carpeta en línea".into() } else { nombre.clone() }, url.clone()));
        app().casa(|c| c.anadir_en_linea(&url, &nombre));
        v.a.cambia();
    });
    let Some(h) = mando::id(v, "DialogHost") else { return };
    for (n, p, x) in [("InputLabel", "Text", "Dirección (URL)".to_owned()), ("InputLabel", "Visibility", "Visible".into()), ("Input2Label", "Text", "Nombre en el panel lateral".into()), ("Input2Label", "Visibility", "Visible".into()), ("Input2", "Visibility", "Visible".into())] {
        if let Some(i) = v.a.con_nombre(h, n) {
            pon(v, i, p, t(x));
        }
    }
    if let Some(i) = v.a.con_nombre(h, "Input2") {
        v.escribe(i, "Text", t(format!("Música en línea {n}")));
    }
}

// ---------- el móvil y las actualizaciones ----------

/// La dirección de fuera de casa, sin parar la ventana.
pub fn busca_direccion() {
    let a = app();
    let buzon = a.buzon.clone();
    a.casa(|c| c.direccion_fuera_luego(move |(d, _)| buzon.vuelve(move |v| {
        E.with(|e| e.borrow_mut().fuera = d.clone());
        v.a.cambia();
    })));
}
fn en_casa() -> String {
    if let Some(x) = E.with(|e| e.borrow().casa_en_red.clone()) {
        return x;
    }
    let a = app();
    let p = a.ajustes.borrow().remote_port;
    let ips = a.nucleo.direcciones_movil();
    let x = if ips.is_empty() { format!("http://localhost:{p}") } else { ips.iter().map(|i| format!("http://{i}:{p}")).collect::<Vec<_>>().join("\n") };
    E.with(|e| e.borrow_mut().casa_en_red = Some(x.clone()));
    x
}
fn clave() -> String {
    if let Some(x) = E.with(|e| e.borrow().clave.clone()) {
        return x;
    }
    let x = app().nucleo.contrasena_movil();
    E.with(|e| e.borrow_mut().clave = Some(x.clone()));
    x
}
fn texto_fuera() -> String {
    let a = app();
    let (on, ts) = { let s = a.ajustes.borrow(); (s.remote_enabled, s.remote_tailscale) };
    if !a.casa(|c| c.tailscale_instalado()) {
        return "Para escuchar fuera de casa, descarga el paquete fuera de casa (Tailscale dentro de Echoplex, gratis): crea una red privada entre tu PC y tu móvil, sin abrir nada en el router ni instalar nada más. En el móvil, la app Echoplex lo lleva dentro.".into();
    }
    if !on {
        return "Activa el acceso desde el móvil para usarlo.".into();
    }
    let e = a.casa(|c| c.tailscale());
    match e.estado.as_str() {
        "Running" => format!("Conectado a Tailscale{}{}. El móvil con la app Echoplex llega desde cualquier sitio.", e.usuario.map_or(String::new(), |u| format!(" como {u}")), e.dns.map_or(String::new(), |d| format!(" ({d})"))),
        "Starting" => "Arrancando Tailscale…".into(),
        "NeedsLogin" => "Inicia sesión en Tailscale (se abre en el navegador; puedes crear la cuenta ahí mismo, gratis). Usa la misma cuenta en el móvil.".into(),
        "NeedsMachineAuth" => "Falta aprobar este PC en la consola de administración de Tailscale.".into(),
        "Error" => format!("Tailscale no ha podido arrancar{}", e.error.map_or(".".into(), |x| format!(": {x}"))),
        _ if !ts => "Paquete listo. Inicia sesión en Tailscale para escuchar fuera de casa.".into(),
        _ => "Tailscale está parado.".into(),
    }
}
// ---------- lo que pide el diseño ----------

pub fn dame(p: &str) -> Option<V> {
    if let Some(x) = crate::ecualizador::dame(p) {
        return Some(x);
    }
    // con Ajustes cerrado nadie pregunta por esto
    if !abierto() {
        return None;
    }
    let a = app();
    let s = || a.ajustes.borrow();
    let e = |f: fn(&Estados) -> &Option<String>| E.with(|x| o_nada(f(&x.borrow())));
    Some(match p {
        "VersionText" => t(concat!("Echoplex ", env!("CARGO_PKG_VERSION"))),
        "Neoplex" => s().neoplex.into(),
        "NeoBigSidebar" => s().neo_big_sidebar.into(),
        "NeoSidebarPercent" => V::Num((s().neo_sidebar_scale.clamp(1.0, 1.5) * 100.0).round()),
        "NeoSidebarFit" => s().neo_sidebar_fit.into(),
        "NeoExploreFoldable" => s().neo_explore_foldable.into(),
        "NeoNowPlaying" => s().neo_now_playing.into(),
        "NeoTopBar" => s().neo_top_bar.into(),
        "NeoMiniResize" => s().neo_mini_resize.into(),
        "NeoSettingsResize" => s().neo_settings_resize.into(),
        "SettingsResizable" => { let s = s(); (s.neoplex && s.neo_settings_resize).into() }
        "WaveformSeek" => s().waveform_seek.into(),
        "LightWhenAway" => s().light_when_away.into(),
        "PreferFileName" => s().prefer_file_name.into(),
        "OnlineBpm" => s().bpm_from_deezer.into(),
        "AudioBpm" => s().bpm_from_audio.into(),
        "EqEnabled" => s().eq_enabled.into(),
        "EqAutoHeadroom" => s().eq_auto_headroom.into(),
        "CrossfadeAlbums" => s().crossfade_same_album.into(),
        "MeasureStatus" => e(|x| &x.medida),
        "MusicFolders" => carpetas(),
        "OnlineFolders" => en_linea(),
        "DiscordEnabled" => s().discord_presence.into(),
        "DiscordStatus" => e(|x| &x.discord),
        "DiscordPlayState" => s().discord_play_state.into(),
        "DiscordManualCovers" => { let s = s(); s.discord_manual_covers.unwrap_or(s.discord_upload_command.as_deref().is_some_and(|c| !c.trim().is_empty())).into() }
        "DiscordUploadCommand" => t(s().discord_upload_command.clone().unwrap_or_default()),
        "LastFmUser" => { let s = s(); if s.last_fm_session.is_some() { t(s.last_fm_user.clone().unwrap_or_default()) } else { V::Nada } }
        "LastFmApiKey" => t(s().last_fm_key.clone().unwrap_or_default()),
        "LastFmStatus" => e(|x| &x.lastfm),
        "ListenBrainzUser" => { let s = s(); if s.listen_brainz_token.is_some() { t(s.listen_brainz_user.clone().unwrap_or_default()) } else { V::Nada } }
        "ListenBrainzStatus" => e(|x| &x.listenbrainz),
        "ScrobbleStatus" => {
            let on = { let s = s(); s.last_fm_session.is_some() || s.listen_brainz_token.is_some() };
            match a.casa(|c| c.escuchas_pendientes()) {
                (n, err) if on && n > 0 => {
                    let x = if n == 1 { "1 escucha pendiente de enviar".into() } else { format!("{} escuchas pendientes de enviar", miles(n as i64)) };
                    t(match err { Some(e) => format!("{x} ({e}). Se reintentará sola."), None => format!("{x}…") })
                }
                _ => V::Nada,
            }
        }
        "RemoteEnabled" => s().remote_enabled.into(),
        "RemoteAddresses" => t(en_casa()),
        "RemoteAwayAddress" => e(|x| &x.fuera),
        "RemoteTsText" => t(texto_fuera()),
        "RemoteTsCanDownload" => (!a.casa(|c| c.tailscale_instalado())).into(),
        "RemoteTsInstalled" => a.casa(|c| c.tailscale_instalado()).into(),
        "RemoteTsConnected" => (a.casa(|c| c.tailscale().estado) == "Running").into(),
        "RemoteTsCanLogin" => (a.casa(|c| c.tailscale_instalado() && !matches!(c.tailscale().estado.as_str(), "Running" | "Starting"))).into(),
        "RemoteUser" => t(&s().remote_user),
        "RemotePassword" => t(clave()),
        "RemotePort" => t(s().remote_port.to_string()),
        "RemoteStatus" => e(|x| &x.movil),
        "RemoteLastAccess" => e(|x| &x.acceso),
        "GlobalHotkeysOn" => s().global_hotkeys.into(),
        "HotkeyHelp" => {
            let m = if s().global_hotkey_shift { "Ctrl+Alt+Mayús+" } else { "Ctrl+Alt+" };
            t(format!("{m}Espacio: reproducir o pausar\n{m}→ / ←: siguiente / anterior\n{m}↑ / ↓: subir / bajar el volumen\n{m}L: me gusta"))
        }
        "HotkeyStatus" => e(|x| &x.atajos),
        "AutoUpdate" => s().auto_update.into(),
        _ => return None,
    })
}

/// Lo que cambia un interruptor o una caja. Devuelve si era de Ajustes.
pub fn pon_dato(p: &str, x: &V) -> bool {
    if !abierto() {
        return false;
    }
    let a = app();
    let si = x.si();
    macro_rules! guarda {
        ($c:ident) => {
            a.cambia_ajustes(|s| s.$c = si)
        };
    }
    // cada parte de Neoplex se aplica al momento
    let mut neo = true;
    let mut luego: Option<fn(&mut Ventana)> = None;
    match p {
        "Neoplex" => guarda!(neoplex),
        "NeoBigSidebar" => guarda!(neo_big_sidebar),
        "NeoSidebarPercent" => { let n = ((x.num().unwrap_or(120.0) / 5.0).round() * 5.0).clamp(100.0, 150.0) / 100.0; a.cambia_ajustes(|s| s.neo_sidebar_scale = n) }
        "NeoSidebarFit" => guarda!(neo_sidebar_fit),
        "NeoExploreFoldable" => guarda!(neo_explore_foldable),
        "NeoNowPlaying" => guarda!(neo_now_playing),
        "NeoTopBar" => guarda!(neo_top_bar),
        "NeoMiniResize" => guarda!(neo_mini_resize),
        "NeoSettingsResize" => guarda!(neo_settings_resize),
        _ => {
            neo = false;
            match p {
                "WaveformSeek" => { guarda!(waveform_seek); luego = Some(crate::onda::carga) }
                "LightWhenAway" => guarda!(light_when_away),
                "PreferFileName" => { guarda!(prefer_file_name); luego = Some(mando::rehace) }
                "OnlineBpm" => guarda!(bpm_from_deezer),
                "AudioBpm" => guarda!(bpm_from_audio),
                "EqEnabled" => { guarda!(eq_enabled); luego = Some(crate::ecualizador::aplicado) }
                "EqAutoHeadroom" => { guarda!(eq_auto_headroom); luego = Some(crate::ecualizador::aplicado) }
                "CrossfadeAlbums" => guarda!(crossfade_same_album),
                "DiscordEnabled" => guarda!(discord_presence),
                "DiscordPlayState" => guarda!(discord_play_state),
                "DiscordManualCovers" => a.cambia_ajustes(|s| s.discord_manual_covers = Some(si)),
                "DiscordUploadCommand" => { let c = x.texto().trim().to_owned(); a.cambia_ajustes(|s| s.discord_upload_command = (!c.is_empty()).then_some(c)) }
                "RemoteEnabled" => { guarda!(remote_enabled); E.with(|e| e.borrow_mut().casa_en_red = None) }
                "RemoteUser" => { let u: String = x.texto().chars().filter(|c| !c.is_whitespace()).collect(); if !u.is_empty() { a.cambia_ajustes(|s| s.remote_user = u) } }
                "RemotePort" => if let Ok(n) = x.texto().trim().parse::<i32>() {
                    a.cambia_ajustes(|s| s.remote_port = n.clamp(1024, 65535));
                    E.with(|e| e.borrow_mut().casa_en_red = None);
                },
                "GlobalHotkeysOn" => { guarda!(global_hotkeys); luego = Some(atajos) }
                "AutoUpdate" => guarda!(auto_update),
                _ => return false,
            }
        }
    }
    a.despues(move |v| {
        if neo {
            neoplex(v);
            crate::mini::al_dia(v);
        }
        if let Some(f) = luego {
            f(v);
        }
        v.a.cambia();
    });
    true
}
/// Los registra según los ajustes y cuenta cuáles no se pudieron.
fn atajos(v: &mut Ventana) {
    let o = crate::sistema::atajos(v);
    atajos_ocupados(&o);
    v.a.cambia();
}
pub fn atajos_ocupados(o: &[String]) {
    let mut m = match o {
        [] => None,
        [uno] => Some(format!("{uno} ya lo usa otro programa: ese atajo no funcionará.")),
        _ => Some(format!("{} ya los usa otro programa: esos atajos no funcionarán.", o.join(", "))),
    };
    if let (Some(m), false) = (&mut m, app().ajustes.borrow().global_hotkey_shift) {
        m.push_str(" Prueba con Ctrl + Alt + Mayús.");
    }
    E.with(|e| e.borrow_mut().atajos = m);
}
fn qr_a_la_vista(v: &Ventana) -> bool {
    en(v, "RemoteQrPanel").is_some_and(|p| v.a.visible(p))
}
/// El QR para la app del móvil: se hace al momento y no se guarda en ningún sitio.
fn qr(v: &mut Ventana, si: bool) {
    let Some(hueco) = en(v, "RemoteQrBox") else { return };
    v.a.vacia(hueco);
    if si {
        let fuera = E.with(|e| e.borrow().fuera.clone());
        let datos = app().casa(|c| c.qr_movil(fuera.as_deref()));
        let Ok(q) = qrcodegen::QrCode::encode_text(&datos, qrcodegen::QrCodeEcc::Medium) else { return };
        // con su margen de cuatro cuadros, a 220 puntos; cada tira seguida es un solo rectángulo
        let n = q.size();
        let p = 220.0 / (n + 8) as f64;
        let mut d = String::new();
        for y in 0..n {
            let mut x = 0;
            while x < n {
                let de = x;
                while x < n && q.get_module(x, y) { x += 1 }
                if x > de {
                    let (a, b, c, e) = ((de + 4) as f64 * p, (x + 4) as f64 * p, (y + 4) as f64 * p, (y + 5) as f64 * p + 0.05);
                    d += &format!("M{a:.3},{c:.3}L{b:.3},{c:.3}L{b:.3},{e:.3}L{a:.3},{e:.3}Z");
                }
                x += 1;
            }
        }
        anade(v, hueco, &format!(r#"<Path Data="{d}" Fill="Black" Width="220" Height="220"/>"#));
    }
    pon_en(v, "RemoteQrPanel", "Visibility", t(if si { "Visible" } else { "Collapsed" }));
    pon_en(v, "RemoteQrButton", "Content", t(if si { "Ocultar el QR" } else { "Mostrar QR para la app Echoplex" }));
    v.a.cambia();
}
fn neoplex(v: &mut Ventana) {
    let s = app().ajustes.borrow().clone();
    crate::marco::lateral(v, &s, None);
    crate::marco::barra(v);
    // cuando ya esté colocado con el tamaño nuevo
    app().despues(crate::marco::menu_fijo);
}

// ---------- lo que se pulsa ----------

fn etiqueta(v: &Ventana, i: Id) -> String {
    v.a.nombres.busca("Tag").map_or(String::new(), |n| v.a.valor(i, n).texto().to_string())
}
fn campo(v: &Ventana, nombre: &str, p: &str) -> String {
    match (en(v, nombre), v.a.nombres.busca(p)) { (Some(i), Some(p)) => v.a.valor(i, p).texto().to_string(), _ => String::new() }
}
fn fila(v: &Ventana, i: Id, p: &str) -> String {
    match v.a.datos(i) { V::Modelo(m) => m.dame(p).texto().to_string(), _ => String::new() }
}

/// Los segundos escritos, de 1 a 10 en medios segundos.
fn fundido_propio(v: &mut Ventana) {
    let Some(caja) = en(v, "FadeCustomBox") else { return };
    if en(v, "FadeCustom").is_none_or(|i| !v.a.estado(i, "IsChecked").si()) {
        return;
    }
    let escrito = campo(v, "FadeCustomBox", "Text");
    let ya = app().ajustes.borrow().crossfade;
    let s = match crate::ecualizador::lee_db(escrito.trim().trim_end_matches(['s', 'S'])) {
        Some(s) if s > 0.0 => ((s * 2.0).round() / 2.0).clamp(1.0, 10.0),
        _ => if ya <= 0.0 { 5.0 } else { ya },
    };
    app().cambia_ajustes(|x| x.crossfade = s);
    v.escribe(caja, "Text", t(segundos(s)));
}

pub fn evento(v: &mut Ventana, i: Id, _que: &str, m: &str) {
    let a = app();
    match m {
        "Theme_Click" => mando::pon_tema(v, &fila(v, i, "Clave")),
        "Animations_Click" => if v.a.estado(i, "IsChecked").si() != a.ajustes.borrow().animations { mando::animaciones(v) },
        "Brand_Click" => mando::abre_web("https://github.com/Reyes-gh"),
        "GitHub_Click" => mando::abre_web("https://github.com/Reyes-gh/echoplex"),
        "DataFolder_Click" => mando::enlaza_archivo(v, &a.nucleo.dir, false),
        "Mini_Click" => {
            crate::opciones::cierra(v);
            crate::mini::abre(v);
        }
        "RemoteQr_Click" => {
            let si = !qr_a_la_vista(v);
            qr(v, si);
        }
        "Health_Click" => {
            crate::opciones::cierra(v);
            mando::ve_a(v, Destino::Salud);
        }
        "Col_Click" => {
            let k = etiqueta(v, i);
            // la última a la vista no se puede ocultar
            let si = !ve(&v.a.columnas, &k);
            if !columnas::ensena(v, &k, si) {
                v.a.cambia_estado(i, "IsChecked", |e| e.marcado = true);
            }
        }
        "ResetColumns_Click" => {
            columnas::de_serie(v);
            chips_columnas(v);
            v.a.cambia();
        }
        "Neo_Click" => {
            let (k, si) = (etiqueta(v, i), v.a.estado(i, "IsChecked").si());
            a.cambia_ajustes(|s| {
                let ocultos = s.neo_hidden_nav.get_or_insert_default();
                ocultos.retain(|x| *x != k);
                if !si {
                    ocultos.push(k);
                }
            });
            v.a.cambia();
        }
        "Crossfade_Checked" => {
            match etiqueta(v, i).parse::<f64>() {
                Ok(s) => a.cambia_ajustes(|x| x.crossfade = s),
                Err(_) => {
                    fundido_propio(v);
                    if let Some(c) = en(v, "FadeCustomBox") {
                        v.enfoca(Some(c));
                        v.selecciona_todo(c);
                    }
                }
            }
            v.a.cambia();
        }
        "FadeCustomBox_LostFocus" => fundido_propio(v),
        "FadeCustomBox_KeyDown" => if v.dedo.tecla == VK_RETURN.0 as u32 {
            marca(v, "FadeCustom");
            for n in ["FadeOff", "Fade3", "Fade6", "Fade9"] {
                if let Some(x) = en(v, n) {
                    v.a.cambia_estado(x, "IsChecked", |e| e.marcado = false);
                }
            }
            fundido_propio(v);
            v.atendido = true;
        },
        "Normalization_Checked" => { let k = etiqueta(v, i); a.cambia_ajustes(|x| x.normalization = k); v.a.cambia(); }
        "Measure_Click" => {
            let antes = E.with(|e| e.borrow_mut().midiendo.take());
            let n = a.casa(|c| c.medir_biblioteca());
            E.with(|e| {
                let mut e = e.borrow_mut();
                (e.midiendo, e.medida) = match (antes, n) {
                    (Some(_), _) => (None, Some("Parado.".into())),
                    (None, 0) => (None, Some("Ya estaba todo medido.".into())),
                    (None, n) => (Some(n), Some(format!("Midiendo el volumen: 0 de {} canciones…", miles(n.into())))),
                };
            });
            medidas(v);
            v.a.cambia();
        }
        "DiscordShow_Checked" => { let k = etiqueta(v, i); a.cambia_ajustes(|x| x.discord_show = k); v.a.cambia(); }
        "DiscordUploadBox_KeyDown" => if v.dedo.tecla == VK_RETURN.0 as u32 { v.enfoca(None); v.atendido = true },
        "CloseAction_Checked" => {
            let si = en(v, "CloseTrayChip") == Some(i);
            a.cambia_ajustes(|x| x.close_to_tray = si);
        }
        "HotkeyMods_Checked" => { let si = etiqueta(v, i) == "shift"; a.cambia_ajustes(|x| x.global_hotkey_shift = si); atajos(v); v.a.cambia(); }
        "AwayQuality_Checked" => if let Ok(k) = etiqueta(v, i).parse::<i32>() { a.cambia_ajustes(|x| x.remote_away_kbps = k) },
        "AddFolder_Click" => mando::anade_raiz(v),
        "Rescan_Click" => mando::reescanea(v),
        "OpenFolder_Click" => mando::enlaza_archivo(v, &fila(v, i, "Path"), false),
        "RemoveFolder_Click" => mando::quita_raiz(v, &fila(v, i, "Path")),
        "AddOnline_Click" => anade_en_linea(v),
        "OnlineEnabled_Click" => {
            let (id, si) = (fila(v, i, "Id"), fila(v, i, "Enabled") == "True");
            a.casa(|c| c.conectar_en_linea(&id, si));
            *a.ajustes.borrow_mut() = a.casa(|c| c.ajustes());
            v.a.cambia();
        }
        "OpenOnline_Click" => mando::abre_web(&fila(v, i, "Url")),
        "RemoveOnline_Click" => {
            let id = fila(v, i, "Id");
            a.casa(|c| c.quitar_en_linea(&id));
            *a.ajustes.borrow_mut() = a.casa(|c| c.ajustes());
            v.a.cambia();
        }
        "RefreshOnline_Click" => a.casa(|c| c.refrescar_en_linea(true)),
        "LastFmConnect_Click" => {
            let (k, s) = (campo(v, "LastFmKeyBox", "Text"), campo(v, "LastFmSecretBox", "Text"));
            a.casa(|c| c.conectar_lastfm(&k, &s));
        }
        "LastFmDisconnect_Click" => a.casa(|c| c.desconectar(Service::LastFm)),
        "ListenBrainzConnect_Click" => { let k = campo(v, "ListenBrainzTokenBox", "Text"); a.casa(|c| c.conectar_listenbrainz(&k)) }
        "ListenBrainzDisconnect_Click" => a.casa(|c| c.desconectar(Service::ListenBrainz)),
        "ScrobbleFlush_Click" => a.casa(|c| c.enviar_pendientes()),
        "RemoteCopyPassword_Click" => if mando::copia(v, &clave()) { toast(v, "Contraseña copiada") },
        "RemoteNewPassword_Click" => {
            a.nucleo.otra_contrasena_movil();
            E.with(|e| e.borrow_mut().clave = None);
            *a.ajustes.borrow_mut() = a.casa(|c| c.ajustes());
            // el QR viejo ya no vale
            if qr_a_la_vista(v) {
                qr(v, true);
            }
            v.a.cambia();
        }
        "TsDownload_Click" => { E.with(|e| e.borrow_mut().abre_enlace = true); a.casa(|c| c.descargar_tailscale()) }
        "TsLogin_Click" => { E.with(|e| e.borrow_mut().abre_enlace = true); a.casa(|c| c.entrar_en_tailscale()) }
        "TsLogout_Click" => a.casa(|c| c.salir_de_tailscale()),
        "TsRemove_Click" => {
            a.casa(|c| c.quitar_tailscale());
            *a.ajustes.borrow_mut() = a.casa(|c| c.ajustes());
            toast_de(v, "Quitando el paquete…", 3.0);
        }
        x => crate::actualiza::evento(v, x),
    }
}

/// Los avisos de fondo que la ventana no usa: se guardan para enseñarlos en Ajustes.
pub fn aviso(v: &mut Ventana, x: Aviso) {
    let a = app();
    match x {
        Aviso::Discord(x) => E.with(|e| e.borrow_mut().discord = (!x.is_empty()).then_some(x)),
        Aviso::Movil(x) => E.with(|e| e.borrow_mut().movil = x),
        Aviso::AccesoMovil(x) => E.with(|e| e.borrow_mut().acceso = Some(x)),
        Aviso::Cuenta(s, x) => {
            *a.ajustes.borrow_mut() = a.casa(|c| c.ajustes());
            E.with(|e| { let mut e = e.borrow_mut(); match s { Service::LastFm => e.lastfm = x, Service::ListenBrainz => e.listenbrainz = x } });
            if a.ajustes.borrow().last_fm_session.is_some() { pon_en(v, "LastFmSecretBox", "Text", t("")) }
        }
        Aviso::Cuentas => {}
        Aviso::EnLinea { id, texto, ocupada: _ } => E.with(|e| { let mut e = e.borrow_mut(); match texto { Some(x) => { e.en_linea.insert(id, x); } None => { e.en_linea.remove(&id); } } }),
        Aviso::Midiendo { hechas, acabado } => {
            E.with(|e| {
                let mut e = e.borrow_mut();
                if acabado {
                    if e.midiendo.take().is_some() {
                        e.medida = Some(if hechas == 0 { "Ya estaba todo medido.".into() } else { format!("Listo: {} canciones medidas.", miles(hechas.into())) });
                        // para que la próxima vez mida y no pare
                        a.casa(|c| c.medir_biblioteca());
                    }
                } else if let Some(n) = e.midiendo {
                    e.medida = Some(format!("Midiendo el volumen: {} de {} canciones…", miles(hechas.into()), miles(n.into())));
                }
            });
            if acabado && abierto() {
                medidas(v);
            }
        }
        Aviso::Tailscale(x) => {
            *a.ajustes.borrow_mut() = a.casa(|c| c.ajustes());
            if let Some(u) = x.enlace.as_deref().filter(|_| x.estado == "NeedsLogin") && E.with(|e| std::mem::take(&mut e.borrow_mut().abre_enlace)) {
                mando::abre_web(u);
            }
            if abierto() {
                busca_direccion();
            }
        }
        _ => return,
    }
    if abierto() {
        v.a.cambia();
    }
}
