//! La ventana de Ajustes: se crea dentro de `SettingsHost` al abrirla y se quita al cerrarla. Aquí, abrir y cerrar,
//! la barra lateral, el tamaño y lo que se pulsa; los datos, en `opciones_datos`; el ecualizador, en `ecualizador`.
use crate::app::{app, hora};
use crate::mando::{self, pon};
use crate::modelos::t;
use crate::opciones_datos as datos_;
use motor::arbol::{Id, V};
use motor::ventana::Ventana;
use motor::xaml::{Atr, Nodo};
use std::cell::RefCell;
use std::rc::Rc;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const DISENO: &str = include_str!(concat!(env!("OUT_DIR"), "/ajustes.xaml"));
const NOTAS: &str = include_str!(concat!(env!("OUT_DIR"), "/notas.md"));
const CERRADA: u32 = 902;
const NS: &str = r#"xmlns="http://schemas.microsoft.com/winfx/2006/xaml/presentation" xmlns:x="http://schemas.microsoft.com/winfx/2006/xaml""#;

/// (título, a dónde lleva, sección de la que cuelga)
pub const SECCIONES: &[(&str, &str, Option<usize>)] = &[
    ("Apariencia", "SecAppearance", None), ("Temas de Echoplex", "SubThemes", Some(0)), ("Neoplex", "NeoplexGroup", Some(0)), ("Más temas", "SubMoreThemes", Some(0)), ("Barra de progreso", "SubSeekBar", Some(0)), ("Animaciones", "SubAnimations", Some(0)),
    ("Biblioteca", "SecLibrary", None), ("Carpetas de música", "SubFolders", Some(6)), ("Carpetas en línea", "SubOnline", Some(6)), ("Títulos de las canciones", "SubTitles", Some(6)), ("Columnas de las listas", "SubColumns", Some(6)), ("Salud de la biblioteca", "SubHealth", Some(6)),
    ("Sonido", "SecSound", None), ("Ecualizador", "SubEq", Some(12)), ("Fundido entre canciones", "SubCrossfade", Some(12)), ("Normalización de volumen", "SubNormalization", Some(12)),
    ("Letras", "SecLyrics", None), ("Letras en internet", "SubOnlineLyrics", Some(16)),
    ("Discord", "SecDiscord", None), ("Estado en Discord", "SubDiscordStatus", Some(18)), ("En la lista de miembros", "SubDiscordList", Some(18)), ("Carátulas", "SubDiscordCovers", Some(18)),
    ("Scrobbling", "SecScrobble", None), ("Last.fm", "SubLastFm", Some(22)), ("ListenBrainz", "SubListenBrainz", Some(22)),
    ("Móvil", "SecMobile", None), ("Acceso desde el móvil", "SubMobileServer", Some(25)), ("Cómo conectarse", "SubMobileHowTo", Some(25)),
    ("General", "SecGeneral", None), ("Al pulsar la X", "SubCloseAction", Some(28)), ("Atajos globales", "SubGlobalKeys", Some(28)), ("Accesos", "SubShortcuts", Some(28)),
    ("Actualizaciones", "SecUpdates", None), ("Versión", "SubVersion", Some(32)), ("Novedades", "SubReleaseNotes", Some(32)),
];

#[derive(Default)]
struct Ventanita {
    raiz: Option<Id>,
    cerrando: bool,
    /// Lo elegido en la barra se queda marcado mientras no te muevas de ahí: (dónde, si ya ha llegado).
    fijada: Option<(f64, bool)>,
    tam: (f64, f64),
    rueda_eq: bool,
    diseno: Option<Rc<Nodo>>,
}
thread_local! { static O: RefCell<Ventanita> = RefCell::default(); }

pub fn sin_notas() -> bool {
    NOTAS.trim().is_empty()
}
pub fn abierto() -> bool {
    O.with(|o| o.borrow().raiz.is_some())
}
pub fn rueda_eq() -> bool {
    O.with(|o| o.borrow().rueda_eq)
}

/// El elemento de Ajustes con ese `x:Name` (en la principal hay nombres repetidos: solo se mira aquí dentro).
pub fn en(v: &Ventana, nombre: &str) -> Option<Id> {
    bajo(v, O.with(|o| o.borrow().raiz)?, nombre)
}
fn bajo(v: &Ventana, raiz: Id, nombre: &str) -> Option<Id> {
    let n = v.a.nombres.busca("x:Name")?;
    let mut p = vec![raiz];
    while let Some(i) = p.pop() {
        let e = v.a.e(i);
        if matches!(e.nodo.atr(n), Some(Atr::Texto(x)) if &**x == nombre) {
            return Some(i);
        }
        p.extend(e.hijos.iter().rev());
    }
    None
}
pub fn todos(v: &Ventana, raiz: Id, tipo: &str) -> Vec<Id> {
    let (mut p, mut r) = (vec![raiz], vec![]);
    while let Some(i) = p.pop() {
        if v.a.es(i, tipo) {
            r.push(i);
        }
        p.extend(v.a.e(i).hijos.iter().rev());
    }
    r
}
pub fn pon_en(v: &mut Ventana, nombre: &str, p: &str, x: V) {
    if let Some(i) = en(v, nombre) {
        pon(v, i, p, x);
    }
}
pub fn marca(v: &mut Ventana, nombre: &str) {
    if let Some(i) = en(v, nombre) {
        v.a.cambia_estado(i, "IsChecked", |e| e.marcado = true);
    }
}
fn num_de(v: &Ventana, i: Id, p: &str) -> f64 {
    v.a.nombres.busca(p).and_then(|p| v.a.valor(i, p).num()).unwrap_or(0.0)
}

/// Un trozo de XAML suelto.
pub fn xml(v: &mut Ventana, x: &str) -> Option<Rc<Nodo>> {
    let i = x.find([' ', '/', '>'])?;
    motor::xaml::leer(&format!("{} {NS}{}", &x[..i], &x[i..]), &mut v.a.nombres).ok().map(Rc::new)
}
pub fn anade(v: &mut Ventana, padre: Id, x: &str) -> Option<Id> {
    xml(v, x).map(|n| v.a.anade(padre, &n))
}
pub fn escapa(s: &str) -> String {
    let s = s.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    if s.starts_with('{') { format!("{{}}{s}") } else { s }
}

// ---------- abrir y cerrar ----------

pub fn abre(v: &mut Ventana) {
    if abierto() {
        if O.with(|o| !o.borrow().cerrando) {
            return cierra(v);
        }
        destruye(v);
    }
    let Some(host) = mando::id(v, "SettingsHost") else { return };
    v.cierra_menus();
    let Some(diseno) = O.with(|o| o.borrow().diseno.clone()).or_else(|| motor::xaml::leer(DISENO, &mut v.a.nombres).map_err(|e| eprintln!("Ajustes: {e:?}")).ok().map(Rc::new)) else { return };
    datos_::olvida();
    pon(v, host, "Visibility", t("Visible"));
    let raiz = v.a.anade(host, &diseno);
    let s = app().ajustes.borrow().clone();
    let propio = |x: f64, min: f64, de_serie: f64| if s.neoplex && s.neo_settings_resize && s.settings_width > 0.0 && s.settings_height > 0.0 { x.max(min) } else { de_serie };
    let tam = (propio(s.settings_width, 760.0, 1040.0), propio(s.settings_height, 520.0, 820.0));
    O.with(|o| *o.borrow_mut() = Ventanita { raiz: Some(raiz), tam, diseno: Some(diseno), ..Default::default() });
    pon(v, raiz, "MaxWidth", V::Num(tam.0));
    pon(v, raiz, "MaxHeight", V::Num(tam.1));
    prepara(v);
    if let Some(d) = mando::id(v, "SettingsDim") {
        v.oscurece(d, true);
    }
    if let Some(c) = en(v, "Card") {
        v.abre_tarjeta(c);
    }
    v.enfoca(None);
    v.a.cambia();
}

/// Lo que en C# hacía el constructor: chips, opciones marcadas y textos.
fn prepara(v: &mut Ventana) {
    let a = app();
    let s = a.ajustes.borrow().clone();
    datos_::chips(v);
    crate::ecualizador::chips(v);
    if s.animations {
        marca(v, "AnimationsBox");
    }
    marca(v, match s.discord_show.as_str() { "title" => "DiscordShowTitle", "app" => "DiscordShowApp", _ => "DiscordShowArtist" });
    marca(v, if s.close_to_tray { "CloseTrayChip" } else { "CloseExitChip" });
    marca(v, match s.normalization.as_str() { "track" => "NormTrack", "album" => "NormAlbum", "smart" => "NormSmart", _ => "NormOff" });
    let f = s.crossfade;
    let propio = if f > 0.0 && f != 3.0 && f != 6.0 && f != 9.0 { f } else { 5.0 };
    if let Some(i) = en(v, "FadeCustomBox") {
        v.escribe(i, "Text", t(datos_::segundos(propio)));
    }
    marca(v, if f == 0.0 { "FadeOff" } else if f == 3.0 { "Fade3" } else if f == 6.0 { "Fade6" } else if f == 9.0 { "Fade9" } else { "FadeCustom" });
    marca(v, if s.global_hotkey_shift { "HotkeyCtrlAltShift" } else { "HotkeyCtrlAlt" });
    marca(v, match s.remote_away_kbps { 0 => "AwayOriginal", k if k >= 320 => "Away320", k if k >= 192 => "Away192", _ => "Away128" });
    let n = datos::temas::todos().iter().filter(|x| x.familia.is_some()).count();
    pon_en(v, "MoreThemesToggle", "Tag", t(n.to_string()));
    let ver = env!("CARGO_PKG_VERSION");
    pon_en(v, "ReleaseNotesToggle", "Content", t(format!("Ver cambios de la versión {ver}")));
    if sin_notas() {
        for n in ["SubReleaseNotes", "ReleaseNotesGroup"] {
            pon_en(v, n, "Visibility", t("Collapsed"));
        }
    } else if let Some(c) = en(v, "ReleaseNotesBox") {
        notas(v, c);
    }
    datos_::busca_direccion();
}

/// Las novedades, como en C#: sin el título ni lo que es para quien descarga el zip.
fn notas(v: &mut Ventana, caja: Id) {
    let mut x = String::from("<StackPanel>");
    let mut salta = false;
    for l in NOTAS.lines().map(str::trim_end) {
        if l.starts_with("# ") {
            continue;
        }
        if let Some(titulo) = l.strip_prefix("## ") {
            salta = ["Actualizar", "Instalación", "Requisitos"].iter().any(|x| x.eq_ignore_ascii_case(titulo.trim()));
            if !salta {
                x += &format!(r#"<TextBlock Text="{}" FontSize="15" FontWeight="SemiBold" Margin="0,8,0,6" Foreground="{{DynamicResource TextBrush}}"/>"#, escapa(titulo.trim()));
            }
            continue;
        }
        let limpio = l.trim().replace("**", "").replace('`', "");
        if salta || limpio.is_empty() || limpio.starts_with('>') {
            continue;
        }
        let (texto, margen) = match limpio.strip_prefix("- ").or_else(|| limpio.strip_prefix("* ")) {
            Some(r) => (format!("•  {r}"), 8 + (l.len() - l.trim_start().len()) * 8),
            None => (limpio.clone(), 0),
        };
        x += &format!(r#"<TextBlock Text="{}" TextWrapping="Wrap" FontSize="13" Margin="{margen},2,0,2"/>"#, escapa(&texto));
    }
    x += "</StackPanel>";
    anade(v, caja, &x);
}

pub fn cierra(v: &mut Ventana) {
    if !abierto() || O.with(|o| o.borrow().cerrando) {
        return;
    }
    // lo escrito sin salir de la caja también se guarda
    v.enfoca(None);
    if let Some(d) = mando::id(v, "SettingsDim") {
        v.oscurece(d, false);
    }
    O.with(|o| o.borrow_mut().cerrando = true);
    if en(v, "Card").is_none_or(|c| !v.cierra_tarjeta(c, CERRADA)) {
        destruye(v);
    }
}
/// Sin esperar a su animación (se cierra o se esconde la ventana).
pub fn cierra_ya(v: &mut Ventana) {
    if abierto() {
        if let Some(d) = mando::id(v, "SettingsDim") {
            v.oscurece(d, false);
        }
        destruye(v);
    }
}
fn destruye(v: &mut Ventana) {
    v.enfoca(None);
    v.ya_no(hora::AJ_CURVA);
    O.with(|o| {
        let mut o = o.borrow_mut();
        (o.raiz, o.cerrando) = (None, false);
    });
    if let Some(h) = mando::id(v, "SettingsHost") {
        v.a.vacia(h);
        pon(v, h, "Visibility", t("Collapsed"));
    }
    datos_::olvida();
    v.a.cambia();
}
pub fn acabada(v: &mut Ventana, aviso: u32) {
    if aviso == CERRADA {
        if O.with(|o| o.borrow().cerrando) {
            destruye(v);
        }
    } else {
        mando::acabada(v, aviso);
    }
}

/// Con Ajustes abierto, los atajos de la ventana no valen; lo demás sigue hacia lo que tenga el teclado.
pub fn tecla(v: &mut Ventana, tecla: u32) -> bool {
    let k = VIRTUAL_KEY(tecla as u16);
    if k == VK_ESCAPE && crate::ecualizador::suelta_caja(v) {
        return true;
    }
    if k == VK_ESCAPE || k == VK_OEM_COMMA && v.dedo.ctrl && !v.dedo.alt {
        cierra(v);
        return true;
    }
    false
}

// ---------- la barra lateral ----------

/// Cuánto hay que bajar para tener eso arriba del todo.
fn arriba_de(v: &Ventana, nombre: &str) -> Option<f64> {
    let (e, p) = (en(v, nombre)?, en(v, "ContentPanel")?);
    let n = v.a.nombres.busca("Visibility")?;
    if !matches!(&*v.a.valor(e, n).texto(), "" | "Visible") {
        return None;
    }
    Some((v.cajas.get(&e)?.sitio.y - v.cajas.get(&p)?.sitio.y) as f64 + 14.0)
}
fn bajado(v: &Ventana, i: Id) -> f64 {
    v.bajado.get(&i).map_or(0.0, |b| b.1)
}

fn ve_a(v: &mut Ventana, i: usize) {
    let (Some(sv), Some(y)) = (en(v, "ContentScroll"), arriba_de(v, SECCIONES[i].1)) else { return };
    let y = (y - 14.0).clamp(0.0, num_de(v, sv, "ScrollableHeight"));
    datos_::activa(i);
    let ya = (y - bajado(v, sv)).abs() < 1.0;
    O.with(|o| o.borrow_mut().fijada = Some((y, ya)));
    v.desliza_a(sv, y);
    migas(v);
    v.a.cambia();
}
fn migas(v: &mut Ventana) {
    let (titulo, _, padre) = SECCIONES[datos_::cual_activa()];
    let x = match padre { Some(p) => format!("{}  ›  {titulo}", SECCIONES[p].0), None => titulo.into() };
    pon_en(v, "Breadcrumb", "Text", t(x));
}
fn bajada(v: &mut Ventana) {
    let Some(sv) = en(v, "ContentScroll") else { return };
    let y = bajado(v, sv);
    if let Some((meta, llego)) = O.with(|o| o.borrow().fijada) {
        let esta = (y - meta).abs() < 1.0;
        if !llego || esta {
            O.with(|o| o.borrow_mut().fijada = Some((meta, llego || esta)));
            return;
        }
        O.with(|o| o.borrow_mut().fijada = None);
    }
    let linea = y + 60.0;
    let mut actual = 0;
    for (i, (_, ancla, _)) in SECCIONES.iter().enumerate() {
        match arriba_de(v, ancla) {
            Some(a) if a <= linea => actual = i,
            Some(_) => break,
            None => {}
        }
    }
    if actual != datos_::cual_activa() {
        datos_::activa(actual);
        v.a.cambia();
    }
    migas(v);
}
/// Lo que necesita saber dónde ha quedado cada cosa.
pub fn colocado(v: &mut Ventana) {
    if abierto() {
        crate::ecualizador::dibuja(v);
        hueco(v);
    }
}
/// El hueco del final: así la última sección también puede subir hasta arriba.
fn hueco(v: &mut Ventana) {
    let (Some(sv), Some(p), Some(h)) = (en(v, "ContentScroll"), en(v, "ContentPanel"), en(v, "BottomSpacer")) else { return };
    let (Some(alto), Some(fin)) = (v.cajas.get(&p).map(|c| c.sitio.h as f64), arriba_de(v, "SecUpdates")) else { return };
    let (ver, ya) = (num_de(v, sv, "ViewportHeight"), v.cajas.get(&h).map_or(0.0, |c| c.sitio.h as f64));
    if alto <= 0.0 || ver <= 0.0 {
        return;
    }
    let quiero = (ver - (alto - ya - (fin - 14.0)) - 4.0).max(0.0);
    if (quiero - ya).abs() > 1.0 {
        pon(v, h, "Height", V::Num(quiero));
        v.a.cambia();
    }
    migas(v);
}

// ---------- lo que se pulsa ----------

fn estira(v: &mut Ventana, i: Id) {
    let Some(donde) = v.a.nombres.busca("Tag").map(|n| v.a.valor(i, n).texto()) else { return };
    let (Some(raiz), Some(host)) = (O.with(|o| o.borrow().raiz), mando::id(v, "SettingsHost")) else { return };
    let (Some(ya), Some(cabe)) = (v.cajas.get(&raiz).map(|c| c.sitio), v.cajas.get(&host).map(|c| c.sitio)) else { return };
    // va centrada: para que el borde siga al ratón, crece el doble
    let (dx, dy) = (v.dedo.dx as f64 * 2.0, v.dedo.dy as f64 * 2.0);
    let w = ya.w as f64 + if donde.contains('r') { dx } else if donde.contains('l') { -dx } else { 0.0 };
    let h = ya.h as f64 + if donde.contains('b') { dy } else if donde.contains('t') { -dy } else { 0.0 };
    let tam = (w.clamp(760.0f64.min(cabe.w as f64), cabe.w as f64), h.clamp(520.0f64.min(cabe.h as f64), cabe.h as f64));
    O.with(|o| o.borrow_mut().tam = tam);
    pon(v, raiz, "MaxWidth", V::Num(tam.0));
    pon(v, raiz, "MaxHeight", V::Num(tam.1));
    v.a.cambia();
}

pub fn evento(v: &mut Ventana, i: Id, que: &str, maneja: &str) {
    if !abierto() || O.with(|o| o.borrow().cerrando) {
        return;
    }
    let Some(m) = maneja.strip_prefix("Aj_") else {
        // fuera de la tarjeta: se cierra
        if maneja == "Opc_Fuera" {
            let (x, y) = (v.dedo.x, v.dedo.y);
            if en(v, "Card").and_then(|c| v.cajas.get(&c)).is_some_and(|c| !(x >= c.sitio.x && y >= c.sitio.y && x < c.sitio.x + c.sitio.w && y < c.sitio.y + c.sitio.h)) {
                v.atendido = true;
                cierra(v);
            }
        }
        return;
    };
    match m {
        "Close_Click" => cierra(v),
        "Nav_Click" => if let V::Modelo(x) = v.a.datos(i) && let Some(n) = x.dame("Indice").num() { ve_a(v, n as usize) },
        "ContentScroll_ScrollChanged" => bajada(v),
        "Rueda" => O.with(|o| o.borrow_mut().fijada = None),
        "Hueco" => crate::ecualizador::dibuja_luego(v),
        "Grip_DragDelta" => estira(v, i),
        "Grip_DragCompleted" => {
            let (w, h) = O.with(|o| o.borrow().tam);
            app().cambia_ajustes(|x| (x.settings_width, x.settings_height) = (w.round(), h.round()));
        }
        "Grip_DragStarted" | "Header_MouseDown" => {}
        "Curva" | "EqResponse_SizeChanged" => crate::ecualizador::dibuja_luego(v),
        "EqBox_PreviewMouseDown" => O.with(|o| o.borrow_mut().rueda_eq = true),
        "EqBox_MouseLeave" => O.with(|o| o.borrow_mut().rueda_eq = false),
        x if x.starts_with("Eq") => crate::ecualizador::evento(v, i, x),
        x => datos_::evento(v, i, que, x),
    }
}
