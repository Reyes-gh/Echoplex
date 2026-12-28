//! El ecualizador de Ajustes: sus bandas, los preajustes y las dos curvas.
use crate::app::{app, hora};
use crate::mando::pon;
use crate::modelos::{lista, t};
use crate::opciones::{anade, en, rueda_eq, todos};
use audio::ecualizador::{Ajustes as Eq, Diseno, FRECUENCIAS, frecuencias_curva};
use motor::arbol::{Id, Modelo, V};
use motor::ventana::Ventana;
use std::cell::OnceCell;
use std::rc::Rc;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const TOPE: f64 = 12.0;
const PREAJUSTES: &[(&str, &str, [f64; 15])] = &[
    ("flat", "Plano", [0.; 15]),
    ("bass", "Graves", [6., 6., 5.5, 5., 4., 2.5, 1., 0., 0., 0., 0., 0., 0., 0., 0.]),
    ("treble", "Agudos", [0., 0., 0., 0., 0., 0., 0., 0., 0.5, 1.5, 3., 4., 5., 5.5, 6.]),
    ("vocal", "Voces", [-2., -2., -1.5, -1., 0., 1., 2.5, 3.5, 4., 3.5, 2.5, 1.5, 0.5, 0., -0.5]),
    ("rock", "Rock", [4.5, 4., 3.5, 2.5, 1., -0.5, -1.5, -1.5, -0.5, 1., 2.5, 3.5, 4., 4.5, 4.5]),
    ("pop", "Pop", [-1., -0.5, 0., 1., 2.5, 3.5, 3.5, 2.5, 1., 0., -0.5, -0.5, 0., 0.5, 1.]),
    ("electronic", "Electrónica", [5.5, 5., 4.5, 3., 1., 0., -1., -1., 0., 1., 2., 3., 4., 4.5, 5.]),
    ("acoustic", "Acústica", [3., 3., 2.5, 2., 1.5, 1., 1.5, 2., 2., 2.5, 2.5, 2.5, 2., 1.5, 1.]),
    ("classical", "Clásica", [3., 3., 2.5, 2., 1., 0., 0., 0., 0., 0., 0.5, 1.5, 2.5, 3., 3.5]),
    ("loudness", "Sonoridad", [6., 5., 4., 2.5, 1., 0., -1., -1., -1., 0., 1., 2.5, 3.5, 4.5, 5.]),
];

fn ganancias() -> [f64; 15] {
    let s = app().ajustes.borrow();
    let mut g = [0.0; 15];
    for (d, x) in g.iter_mut().zip(s.eq_gains.iter().flatten()) {
        *d = *x;
    }
    g
}
fn decimas(x: f64) -> f64 {
    (x.clamp(-TOPE, TOPE) * 10.0).round() / 10.0
}
fn texto(x: f64) -> String {
    if x.abs() < 0.05 {
        return "0".into();
    }
    let n = format!("{:.1}", x.abs());
    format!("{}{}", if x > 0.0 { "+" } else { "−" }, n.trim_end_matches(".0").replace('.', ","))
}

/// Una banda (`-1`: el preamplificador).
struct Banda(i32);
impl Banda {
    fn valor(&self) -> f64 {
        if self.0 < 0 { app().ajustes.borrow().eq_preamp } else { ganancias()[self.0 as usize] }
    }
}
impl Modelo for Banda {
    fn tipo(&self) -> &str {
        "EqBand"
    }
    fn dame(&self, p: &str) -> V {
        let f = |khz: &str, hz: &str| {
            let f = FRECUENCIAS[self.0 as usize];
            if f >= 1000.0 { format!("{}{khz}", format!("{:.1}", f / 1000.0).trim_end_matches(".0").replace('.', ",")) } else { format!("{f:.0}{hz}") }
        };
        match p {
            "Index" => V::Num(self.0 as f64),
            "Value" => V::Num(self.valor()),
            "ValueText" => t(texto(self.valor())),
            "Label" if self.0 < 0 => t("Pre"),
            "Label" => t(f("k", "")),
            "Tip" if self.0 < 0 => t("Preamplificador: baja el volumen antes de ecualizar si al subir bandas satura"),
            "Tip" => t(f(" kHz", " Hz")),
            _ => V::Nada,
        }
    }
    fn pon(&self, p: &str, v: V) {
        if let (true, Some(x)) = (p == "Value", v.num()) {
            cambia(self.0, x);
        }
    }
}

thread_local! { static BANDAS: OnceCell<(V, V)> = const { OnceCell::new() }; }
pub fn dame(p: &str) -> Option<V> {
    let (bandas, pre) = BANDAS.with(|b| b.get_or_init(|| (lista((0..15).map(|i| V::Modelo(Rc::new(Banda(i)))).collect()), V::Modelo(Rc::new(Banda(-1))))).clone());
    Some(match p {
        "EqBands" => bandas,
        "EqPreamp" => pre,
        _ => return None,
    })
}

/// Cada movimiento se aplica ya; el preajuste pasa a «personalizado» si no coincide con ninguno.
fn cambia(banda: i32, x: f64) {
    let x = decimas(x);
    let a = app();
    let mut g = ganancias();
    if banda >= 0 {
        g[banda as usize] = x;
    }
    a.cambia_ajustes(|s| {
        s.eq_gains = Some(g.to_vec());
        if banda < 0 {
            s.eq_preamp = x;
        } else {
            s.eq_preset = PREAJUSTES.iter().find(|p| p.2 == g).map_or("custom", |p| p.0).into();
        }
    });
    a.despues(aplicado);
}
/// Lo que hay que repintar cuando cambia el ecualizador.
pub fn aplicado(v: &mut Ventana) {
    marca_preajuste(v);
    dibuja_luego(v);
    v.a.cambia();
}

fn preajuste(v: &mut Ventana, clave: &str) {
    let Some(p) = PREAJUSTES.iter().find(|p| p.0 == clave) else { return };
    // elegir un preajuste es querer oírlo: se enciende
    app().cambia_ajustes(|s| (s.eq_gains, s.eq_preset, s.eq_enabled) = (Some(p.2.to_vec()), p.0.into(), true));
    aplicado(v);
}
fn restablece(v: &mut Ventana) {
    app().cambia_ajustes(|s| (s.eq_gains, s.eq_preset, s.eq_preamp) = (Some(vec![0.0; 15]), "flat".into(), 0.0));
    aplicado(v);
}

pub fn chips(v: &mut Ventana) {
    let Some(panel) = en(v, "EqPresetChips") else { return };
    for (clave, nombre) in PREAJUSTES.iter().map(|p| (p.0, p.1)).chain([("custom", "Personalizado")]) {
        let extra = if clave == "custom" { r#" IsHitTestVisible="False" ToolTip="Tus propios ajustes""# } else { r#" Click="Aj_EqChip_Click""# };
        anade(v, panel, &format!(r#"<RadioButton Style="{{StaticResource ColumnChip}}" GroupName="EqPreset" FontSize="13" Content="{nombre}" Tag="{clave}"{extra}/>"#));
    }
    marca_preajuste(v);
}
fn marca_preajuste(v: &mut Ventana) {
    let Some(panel) = en(v, "EqPresetChips") else { return };
    let actual = app().ajustes.borrow().eq_preset.clone();
    let Some(tag) = v.a.nombres.busca("Tag") else { return };
    for i in v.a.e(panel).hijos.clone() {
        let clave = v.a.valor(i, tag).texto();
        let si = *clave == actual;
        v.a.cambia_estado(i, "IsChecked", |e| e.marcado = si);
        if &*clave == "custom" {
            pon(v, i, "Visibility", t(if si { "Visible" } else { "Collapsed" }));
        }
    }
}

// ---------- las cajas y la rueda ----------

fn banda_de(v: &Ventana, i: Id) -> Option<Banda> {
    let V::Modelo(m) = v.a.datos(i) else { return None };
    (m.tipo() == "EqBand").then(|| m.dame("Index").num().map(|n| Banda(n as i32)))?
}
/// «3», «+4,5», «-2.5», «−1 dB»…
pub fn lee_db(s: &str) -> Option<f64> {
    let s = s.trim().replace('−', "-").replace(',', ".").to_lowercase();
    s.strip_suffix("db").unwrap_or(&s).trim().parse().ok().filter(|x: &f64| x.is_finite())
}
fn texto_de(v: &Ventana, i: Id) -> String {
    v.a.nombres.busca("Text").map_or(String::new(), |n| v.a.valor(i, n).texto().to_string())
}
/// La caja vuelve a enseñar lo que vale su banda.
fn iguala(v: &mut Ventana, i: Id) {
    if let Some(b) = banda_de(v, i) {
        v.escribe(i, "Text", t(texto(b.valor())));
        let n = v.a.nombres.de("Text");
        v.a.quita_puesto(i, n);
        v.a.toca(i);
    }
}
/// Esc dentro de una caja: vuelve el de antes, sin cerrar Ajustes.
pub fn suelta_caja(v: &mut Ventana) -> bool {
    let Some(i) = v.con_foco().filter(|i| v.a.vale(*i) && banda_de(v, *i).is_some() && v.a.es(*i, "TextBox")) else { return false };
    iguala(v, i);
    v.enfoca(None);
    true
}
fn confirma(v: &mut Ventana, i: Id) {
    if let (Some(b), Some(x)) = (banda_de(v, i), lee_db(&texto_de(v, i))) {
        if decimas(x) != b.valor() {
            cambia(b.0, x);
        }
    }
    iguala(v, i);
}
fn suma(v: &mut Ventana, b: Banda, d: f64) {
    cambia(b.0, b.valor() + d);
    v.a.cambia();
}

pub fn evento(v: &mut Ventana, i: Id, m: &str) {
    match m {
        "EqReset_Click" => restablece(v),
        "EqChip_Click" => if let Some(clave) = v.a.nombres.busca("Tag").map(|n| v.a.valor(i, n).texto()) { preajuste(v, &clave) },
        "EqSlider_DoubleClick" => if let Some(b) = banda_de(v, i) { cambia(b.0, 0.0); v.atendido = true },
        "EqSlider_Wheel" => if rueda_eq() && app().ajustes.borrow().eq_enabled && let Some(b) = banda_de(v, i) {
            let d = if v.dedo.rueda > 0.0 { 0.5 } else { -0.5 };
            suma(v, b, d);
            v.atendido = true;
        },
        "EqValue_GotFocus" => v.selecciona_todo(i),
        "EqValue_LostFocus" => confirma(v, i),
        "EqValue_MouseDown" => if v.con_foco() != Some(i) {
            v.enfoca(Some(i));
            v.selecciona_todo(i);
            v.atendido = true;
        },
        "EqValue_PreviewKeyDown" => match VIRTUAL_KEY(v.dedo.tecla as u16) {
            VK_RETURN => { confirma(v, i); v.enfoca(None); v.atendido = true }
            k @ (VK_UP | VK_DOWN) => if let Some(b) = banda_de(v, i) {
                suma(v, b, if k == VK_UP { 0.5 } else { -0.5 });
                iguala(v, i);
                v.selecciona_todo(i);
                v.atendido = true;
            },
            _ => {}
        },
        _ => {}
    }
}

// ---------- las curvas ----------

/// Cuando ya esté colocado.
pub fn dibuja_luego(v: &mut Ventana) {
    v.dentro_de(0.0, hora::AJ_CURVA);
}
pub fn dibuja(v: &mut Ventana) {
    tiradores(v);
    respuesta(v);
}

/// Une los tiradores de las 15 bandas con una curva suave y sombrea lo que queda hasta los 0 dB.
fn tiradores(v: &mut Ventana) {
    let (Some(lista), Some(lienzo)) = (en(v, "EqBandsList"), en(v, "EqCurveCanvas")) else { return };
    let Some(c) = v.cajas.get(&lienzo).map(|c| c.sitio) else { return };
    let g = ganancias();
    let (mut p, mut cero) = (vec![], 0.0f32);
    for (s, x) in todos(v, lista, "Slider").into_iter().zip(g) {
        let Some(r) = v.cajas.get(&s).map(|c| c.sitio) else { return };
        let y = |d: f64| 7.0 + (1.0 - (d + TOPE) / (2.0 * TOPE)) as f32 * (r.h - 14.0) + r.y - c.y;
        p.push((r.x + r.w / 2.0 - c.x, y(x)));
        cero = y(0.0);
    }
    if p.len() < 2 {
        return;
    }
    let mut d = format!("M {:.1},{:.1}", p[0].0, p[0].1);
    for i in 0..p.len() - 1 {
        let (a, b, q, r) = (p[i.saturating_sub(1)], p[i], p[i + 1], p[(i + 2).min(p.len() - 1)]);
        d += &format!(" C {:.1},{:.1} {:.1},{:.1} {:.1},{:.1}", b.0 + (q.0 - a.0) / 6.0, b.1 + (q.1 - a.1) / 6.0, q.0 - (r.0 - b.0) / 6.0, q.1 - (r.1 - b.1) / 6.0, q.0, q.1);
    }
    let relleno = format!("{d} L {:.1},{cero:.1} L {:.1},{cero:.1} Z", p[p.len() - 1].0, p[0].0);
    let y = cero.round() + 0.5;
    for (n, k, x) in [("EqCurve", "Data", t(d)), ("EqCurveFill", "Data", t(relleno)), ("EqZeroLine", "X2", V::Num(c.w as f64)), ("EqZeroLine", "Y1", V::Num(y as f64)), ("EqZeroLine", "Y2", V::Num(y as f64))] {
        if let Some(i) = en(v, n) {
            pon(v, i, k, x);
        }
    }
    v.a.cambia();
}

const ALCANCE: f64 = 15.0;
/// Lo que sale de verdad, calculado de los filtros.
fn respuesta(v: &mut Ventana) {
    let Some(lienzo) = en(v, "EqResponseCanvas") else { return };
    let Some(c) = v.cajas.get(&lienzo).map(|c| c.sitio) else { return };
    let (w, h) = (c.w as f64, c.h as f64);
    if w < 10.0 || h < 10.0 {
        return;
    }
    if v.a.e(lienzo).hijos.is_empty() {
        for x in [
            r#"<Path Stroke="{DynamicResource CardBorderBrush}" StrokeThickness="1" Opacity="0.6"/>"#,
            r#"<Path Stroke="{DynamicResource Text3Brush}" StrokeThickness="1" Opacity="0.5"/>"#,
            r#"<Path Fill="{DynamicResource AccentBrush}" Opacity="0.14"/>"#,
            r#"<Path Stroke="{DynamicResource AccentBrush}" StrokeThickness="2" StrokeLineJoin="Round"/>"#,
        ] {
            anade(v, lienzo, x);
        }
        for (s, derecha) in [("+12", true), ("+6", true), ("-6", true), ("-12", true), ("100", false), ("1k", false), ("10k", false)] {
            let extra = if derecha { r#" Width="30" TextAlignment="Right""# } else { "" };
            anade(v, lienzo, &format!(r#"<TextBlock Text="{s}" FontSize="10" Foreground="{{DynamicResource Text3Brush}}"{extra}/>"#));
        }
    }
    let (g, pre, margen) = { let s = app().ajustes.borrow(); (ganancias_de(&s.eq_gains), s.eq_preamp, s.eq_auto_headroom) };
    let diseno = Diseno::nuevo(&Eq::nuevos(true, &g, pre, margen), 44100.0);
    let f = frecuencias_curva(44100.0, 240);
    let db = diseno.respuesta(&f);
    let (lo, hi) = (f[0].ln(), f[f.len() - 1].ln());
    let x = |q: f64| (q.ln() - lo) / (hi - lo) * w;
    let y = |d: f64| h / 2.0 - d.clamp(-ALCANCE, ALCANCE) / ALCANCE * (h / 2.0 - 2.0);
    let mut rejilla = String::new();
    for d in [12.0, 6.0, -6.0, -12.0] {
        rejilla += &format!("M 0,{0:.1} L {w:.1},{0:.1} ", y(d).round() + 0.5);
    }
    for q in [100.0, 1000.0, 10000.0] {
        rejilla += &format!("M {0:.1},0 L {0:.1},{h:.1} ", x(q).round() + 0.5);
    }
    let mut curva = format!("M {:.1},{:.1}", x(f[0]), y(db[0]));
    for (q, d) in f.iter().zip(&db).skip(1) {
        curva += &format!(" L {:.1},{:.1}", x(*q), y(*d));
    }
    let area = format!("{curva} L {:.1},{2:.1} L {:.1},{2:.1} Z", x(f[f.len() - 1]), x(f[0]), y(0.0));
    let cero = format!("M 0,{0:.1} L {w:.1},{0:.1}", y(0.0).round() + 0.5);
    let hijos = v.a.e(lienzo).hijos.clone();
    for (i, d) in hijos.iter().zip([rejilla, cero, area, curva]) {
        pon(v, *i, "Data", t(d));
    }
    for (i, (px, py)) in hijos.iter().skip(4).zip([12.0, 6.0, -6.0, -12.0].map(|d| (w - 32.0, y(d) - 13.0)).into_iter().chain([100.0, 1000.0, 10000.0].map(|q| (x(q) + 3.0, h - 14.0)))) {
        pon(v, *i, "Canvas.Left", V::Num(px));
        pon(v, *i, "Canvas.Top", V::Num(py));
    }
    let pico = db.iter().fold(f64::MIN, |a, b| a.max(*b)) + pre;
    let decimal = |x: f64| format!("{x:.1}").replace('.', ",");
    let aviso = if diseno.margen_db < -0.05 { format!("Margen automático: {} dB", decimal(diseno.margen_db)) } else if pico > 0.05 { format!("Pico de +{} dB: el limitador frena lo que se pase", decimal(pico)) } else { String::new() };
    if let Some(i) = en(v, "EqHeadroomText") {
        pon(v, i, "Text", t(aviso));
    }
    v.a.cambia();
}
fn ganancias_de(g: &Option<Vec<f64>>) -> Vec<f64> {
    g.clone().unwrap_or_default()
}
