//! Animaciones: las que lanzan los disparadores del diseño (`EnterActions`, `ExitActions`) y las que pide el programa.
//! Como en WPF: sin `From` salen del valor de ahora, la nueva sustituye a la que hubiera y al acabar se quedan en su final.
use crate::{arbol::{Arbol, Id, V}, valor::duracion, xaml::{Atr, Nodo, Nombre}};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Modo { Entra, Sale, Ambos }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Curva { Lineal, Cubica(Modo), Exponencial(f64, Modo), Seno(Modo), Atras(f64, Modo), Acelera, Frena, /** el destello de una portada: sube a 0,55 y se apaga */ Destello }
impl Curva {
    pub fn en(self, t: f64) -> f64 {
        let f = |m: Modo, g: &dyn Fn(f64) -> f64| match m { Modo::Entra => g(t), Modo::Sale => 1.0 - g(1.0 - t), Modo::Ambos => if t < 0.5 { g(t * 2.0) / 2.0 } else { 1.0 - g((1.0 - t) * 2.0) / 2.0 } };
        match self {
            Curva::Lineal => t, Curva::Destello => 0.55 * if t < 0.18 { Curva::Cubica(Modo::Sale).en(t / 0.18) } else { 1.0 - Curva::Seno(Modo::Sale).en((t - 0.18) / 0.82) }, Curva::Acelera => t * t, Curva::Frena => t * (2.0 - t), Curva::Cubica(m) => f(m, &|t| t * t * t), Curva::Exponencial(e, m) => f(m, &|t| ((e * t).exp() - 1.0) / (e.exp() - 1.0)),
            Curva::Seno(m) => f(m, &|t| 1.0 - (std::f64::consts::FRAC_PI_2 * (1.0 - t)).sin()), Curva::Atras(a, m) => f(m, &|t| t * t * t - t * a * (std::f64::consts::PI * t).sin()),
        }
    }
}

/// Lo que mueve el programa sin que esté en el diseño; se suma a lo que este diga.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mov { X, Y, EscalaX, EscalaY, Giro, Borroso }
#[derive(Clone, PartialEq, Debug)]
pub enum Canal { Prop(Nombre), Nodo(*const Nodo, Nombre), Mov(Mov) }

/// Cuánto falta para el siguiente paso de algo que va cada `paso` ms. Todos van a la vez, en múltiplos de un treintavo de segundo:
/// cada uno con su reloj, la ventana se pintaría una vez por cada uno.
pub(crate) fn compas(ahora: f64, paso: f64) -> f64 {
    const T: f64 = 1000.0 / 30.0;
    let t = (((ahora + 1.0) / paso).floor() + 1.0) * paso; let t = (t / T - 0.01).ceil() * T; t - ahora
}
thread_local! {
    /// Cada cuánto se mueve el adorno (ms) si el equipo no da para más, lo que cuesta pintarlo y si se acaba de pintar.
    static ADORNO: std::cell::Cell<(f64, f64, bool)> = const { std::cell::Cell::new((0.0, 0.0, false)) };
}
/// Lo que se mueve despacio y sin parar (luces, fondos): a su paso, o más de tarde en tarde si no da tiempo.
pub(crate) fn paso_de(paso: f64) -> f64 { if paso > 0.0 { paso.max(ADORNO.get().0) } else { paso } }
/// Se acaba de pintar uno de esos: cuánto falta para el siguiente.
pub(crate) fn adorno(ahora: f64, paso: f64) -> f64 { let a = ADORNO.get(); ADORNO.set((a.0, a.1, true)); compas(ahora, paso_de(paso)) }
/// Lo que ha costado el fotograma. En un equipo flojo o a 4K sin tarjeta se iría todo el tiempo en el adorno, y no atendería.
pub(crate) fn ha_costado(ms: f64, vale: bool) { let a = ADORNO.get(); if a.2 { let m = if vale { (a.1 + ms) / 2.0 } else { a.1 }; ADORNO.set((descanso(m, a.0), m, false)); } }
/// De 100 ms en adelante, doblando: todos van en múltiplos, y no cambia por poco (cada cambio movería todo otra vez).
fn descanso(ms: f64, ya: f64) -> f64 {
    if ya > 0.0 && ms * 3.0 <= ya && ms * 10.0 >= ya { return ya; }
    if ms <= 40.0 { return 0.0; }
    let mut p = 100.0; while p < ms * 4.0 && p < 1600.0 { p *= 2.0; } p
}
#[derive(Clone, Debug)]
pub struct Guion {
    pub id: Id, pub canal: Canal, pub desde: Option<f64>, pub hasta: f64, pub ms: f64, pub retraso: f64, pub curva: Curva, pub vuelve: bool, pub siempre: bool, /** fotogramas por segundo; 0 = los de la pantalla */ pub fps: u32,
    /// El `BeginStoryboard` del que sale, para poder pararlo.
    pub grupo: *const Nodo,
    /// Con qué número avisar al acabar (0 = no avisar).
    pub aviso: u32,
    ini: f64, de: Option<f64>, visto: f64, contexto: Option<Id>,
    /// Desde cuándo está parado (NaN: no lo está).
    parado: f64,
}
impl Guion { pub fn nuevo(id: Id, canal: Canal, desde: Option<f64>, hasta: f64, ms: f64, curva: Curva) -> Guion { Guion { id, canal, desde, hasta, ms, retraso: 0.0, curva, vuelve: false, siempre: false, fps: 0, grupo: std::ptr::null(), aviso: 0, ini: f64::NAN, de: None, visto: f64::NEG_INFINITY, contexto: None, parado: f64::NAN } } }

pub struct Vigia { trigger: Rc<Nodo>, puesto: bool }

impl Arbol {
    pub fn animado(&self, id: Id, c: &Canal) -> Option<f64> { self.e(id).animado.iter().find(|x| x.0 == *c).map(|x| x.1) }
    /// Fija un valor animado (sin guion). `None` lo quita y vuelve lo que diga el diseño.
    pub fn fija(&mut self, id: Id, c: Canal, v: Option<f64>) {
        self.guiones.retain(|g| g.id != id || g.canal != c); self.pon_animado(id, &c, v);
    }
    fn pon_animado(&mut self, id: Id, c: &Canal, v: Option<f64>) {
        self.mueve_a(id); let e = self.uno(id); if !matches!(c, Canal::Mov(_)) { e.dentro.set(e.dentro.get().wrapping_add(1)); } match (e.animado.iter().position(|x| x.0 == *c), v) { (Some(i), Some(v)) => e.animado[i].1 = v, (None, Some(v)) => e.animado.push((c.clone(), v)), (Some(i), None) => { e.animado.swap_remove(i); } _ => {} }
        // la opacidad y los giros no cambian el sitio de nada: solo hay que repintar
        if let Canal::Prop(p) = c { if *p == self.n.opacity { self.e(id).cache.borrow_mut().0 = 0; } else { self.toca(id); } }
        if !self.repinta.contains(&id) { self.repinta.push(id); }
    }
    /// La opacidad con la que se ve ahora.
    pub(crate) fn base_o_animada(&self, id: Id) -> f64 { let c = Canal::Prop(self.n.opacity); self.animado(id, &c).unwrap_or_else(|| self.base(id, &c)) }
    pub fn anima(&mut self, g: Guion) { if !self.vale(g.id) { return; } self.guiones.retain(|x| x.id != g.id || x.canal != g.canal); self.guiones.push(g); }
    pub fn anima_todas(&mut self, v: impl IntoIterator<Item = Guion>) { for g in v { self.anima(g); } }
    /// Lo que se movía era de la fila que enseñaba antes.
    pub(crate) fn para_guiones(&mut self, id: Id) {
        self.mueve(); let mut p = vec![id]; while let Some(i) = p.pop() { let e = self.uno(i); let habia = !e.animado.is_empty(); e.animado.clear(); e.abarca.set(Default::default()); for v in &mut e.vigias { v.puesto = false; } p.extend(&e.hijos); if habia { self.guiones.retain(|g| g.id != i); self.toca(i); } }
    }
    pub fn animando(&self) -> bool { !self.guiones.is_empty() }

    fn base(&self, id: Id, c: &Canal) -> f64 {
        match c { Canal::Prop(p) => self.valor(id, *p).num().unwrap_or(if *p == self.n.opacity { 1.0 } else { 0.0 }), Canal::Mov(Mov::EscalaX | Mov::EscalaY) => 1.0, Canal::Mov(_) => 0.0,
            Canal::Nodo(n, p) => { let n = unsafe { &**n }; n.atr(*p).and_then(|a| self.interpreta(id, a).num()).unwrap_or(if self.nombres.texto(*p).starts_with("Scale") { 1.0 } else { 0.0 }) } }
    }

    /// Mueve todo a la hora `ahora` (ms). Devuelve cuánto falta para el próximo cambio: 0 = al siguiente fotograma; `None` = nada que mover.
    /// Lo que haya que repintar queda en `repinta`.
    pub fn avanza(&mut self, ahora: f64) -> Option<f64> {
        let mut gs = std::mem::take(&mut self.guiones); let mut falta: Option<f64> = None; let nuevos = |a: &mut Option<f64>, v: f64| *a = Some(a.map_or(v, |x: f64| x.min(v)));
        let delante = self.tapando();
        gs.retain_mut(|g| {
            if !self.vale(g.id) { return false; }
            if g.siempre && delante.is_some_and(|d| !self.dentro(g.id, d)) { if g.parado.is_nan() { g.parado = ahora; } return true; }
            if !g.parado.is_nan() { g.ini += ahora - g.parado; g.parado = f64::NAN; }
            if g.ini.is_nan() { g.ini = ahora + g.retraso; if let (Some(d), true) = (g.desde, g.retraso > 0.0) { self.pon_animado(g.id, &g.canal.clone(), Some(d)); } }
            let t = ahora - g.ini; if t < 0.0 { nuevos(&mut falta, -t); return true; }
            let paso = paso_de(if g.fps > 0 { 1000.0 / g.fps as f64 } else { 0.0 }); let acaba = !g.siempre && t >= g.ms;
            if !acaba && paso > 0.0 && ((ahora + 1.0) / paso).floor() == ((g.visto + 1.0) / paso).floor() { nuevos(&mut falta, compas(ahora, paso)); return true; }
            let de = *g.de.get_or_insert_with(|| g.desde.or_else(|| self.animado(g.id, &g.canal)).unwrap_or_else(|| self.base(g.id, &g.canal)));
            let mut k = if g.ms > 0.0 { t / g.ms } else { 1.0 }; if g.siempre { let vuelta = k.floor(); k -= vuelta; if g.vuelve && vuelta as i64 % 2 == 1 { k = 1.0 - k; } } else { k = k.min(1.0); }
            let v = de + (g.hasta - de) * g.curva.en(k); g.visto = ahora;
            if self.animado(g.id, &g.canal) != Some(v) { let c = g.canal.clone(); self.pon_animado(g.id, &c, Some(v)); }
            if acaba { if g.aviso != 0 { self.terminados.push(g.aviso); } false } else { nuevos(&mut falta, if paso > 0.0 { adorno(ahora, paso) } else { 0.0 }); true }
        });
        // lo que se haya pedido mientras tanto
        gs.append(&mut self.guiones); self.guiones = gs; falta
    }

    // ---------- disparadores con guion ----------

    /// Apunta los disparadores con `EnterActions`/`ExitActions` de un elemento recién hecho.
    pub(crate) fn apunta_vigias(&mut self, id: Id) {
        let mut v: Vec<Rc<Nodo>> = vec![]; let n = self.n;
        let con = |t: &Nodo, v: &mut Vec<Rc<Nodo>>| for k in [n.triggers, n.st_triggers, n.ct_triggers, n.dt_triggers] { if let Some(Atr::Nodos(ts)) = t.atr(k) { v.extend(ts.iter().filter(|t| t.atr(n.enter).is_some() || t.atr(n.exit).is_some()).cloned()); } };
        let e = self.e(id); if let Some(t) = e.plantilla() { con(t, &mut v); } if let Some((c, t)) = &e.ambito { if *c == id { con(t, &mut v); } }
        let mut s = self.estilo(id); while let Some(x) = s { con(&x, &mut v); s = self.base_de(id, &x); }
        if v.is_empty() { self.uno(id).vigias = vec![]; return; }
        self.uno(id).vigias = v.into_iter().map(|trigger| Vigia { trigger, puesto: false }).collect(); if !self.con_vigia.contains(&id) { self.con_vigia.push(id); }
    }
    /// Como `Anim.SmoothOpacity` en C#: una opacidad que llega con un fundido cada vez que cambia (las líneas de la letra).
    pub(crate) fn apunta_suave(&mut self, id: Id) {
        if !self.suaves.is_empty() { self.suaves.retain(|x| x.0 != id); } if self.busca(id, self.n.suave).is_some() { self.suaves.push((id, f64::NAN)); }
    }
    fn mira_suaves(&mut self) {
        if self.suaves.is_empty() { return; } let mut v = std::mem::take(&mut self.suaves); v.retain(|x| self.vale(x.0));
        for (id, antes) in &mut v {
            let a = self.valor(*id, self.n.suave).num().unwrap_or(1.0); if a == *antes { continue; } let c = Canal::Prop(self.n.opacity);
            // recién puesta, sin fundido; si hay otro a medias, sigue desde donde vaya
            if antes.is_nan() || self.de_golpe || !self.animaciones { self.fija(*id, c, Some(a)); } else { self.anima(Guion::nuevo(*id, c, None, a, 420.0, Curva::Seno(Modo::Ambos))); } *antes = a;
        }
        v.append(&mut self.suaves); self.suaves = v;
    }
    /// Mira si algún disparador ha entrado o salido y lanza lo suyo. Solo mira los elementos en los que ha cambiado algo.
    pub fn vigila(&mut self) {
        self.mira_suaves();
        let ver = self.version(); let ids = std::mem::take(&mut self.con_vigia); let mut quedan = Vec::with_capacity(ids.len());
        for id in ids {
            if !self.vale(id) || self.e(id).vigias.is_empty() { continue; } quedan.push(id);
            if self.e(id).mirado.get() == ver { continue; } self.e(id).mirado.set(ver);
            for i in 0..self.e(id).vigias.len() {
                let v = &self.e(id).vigias[i]; let (t, antes) = (v.trigger.clone(), v.puesto); let ahora = self.cumple(id, &t); if ahora == antes { continue; }
                self.uno(id).vigias[i].puesto = ahora; let acciones = t.atr(if ahora { self.n.enter } else { self.n.exit }).cloned(); if let Some(Atr::Nodos(v)) = acciones { for a in v.iter() { self.accion(id, &t, a); } }
            }
        }
        quedan.append(&mut self.con_vigia); self.con_vigia = quedan;
    }
    fn txt(&self, n: &Nodo, k: &str) -> Option<Rc<str>> { match self.nombres.busca(k).and_then(|k| n.atr(k)) { Some(Atr::Texto(t)) => Some(t.clone()), _ => None } }

    fn accion(&mut self, id: Id, t: &Rc<Nodo>, a: &Rc<Nodo>) {
        match self.nombres.texto(a.tipo) {
            "StopStoryboard" => {
                // para el que se llame así en el mismo disparador
                let Some(n) = self.txt(a, "BeginStoryboardName") else { return }; let Some(Atr::Nodos(v)) = t.atr(self.n.enter) else { return }; let Some(b) = v.iter().find(|b| self.txt(b, "x:Name").as_ref() == Some(&n)).cloned() else { return };
                let mut fuera = vec![]; self.guiones.retain(|g| { let si = g.grupo == Rc::as_ptr(&b) && g.contexto == Some(id); if si { fuera.push((g.id, g.canal.clone())); } !si }); for (i, c) in fuera { self.pon_animado(i, &c, None); }
            }
            "BeginStoryboard" => for s in a.hijos.clone() {
                let todo = self.txt(&s, "RepeatBehavior").as_deref() == Some("Forever"); let fps = self.txt(&s, "Timeline.DesiredFrameRate").and_then(|t| t.parse().ok()).unwrap_or(0);
                for d in &s.hijos { if self.nombres.texto(d.tipo) == "DoubleAnimation" { if let Some(mut g) = self.lee_guion(id, d) { g.siempre |= todo; if g.fps == 0 { g.fps = fps; } g.grupo = Rc::as_ptr(a); g.contexto = Some(id); self.anima(g); } } }
            },
            _ => {}
        }
    }
    fn lee_guion(&self, id: Id, d: &Rc<Nodo>) -> Option<Guion> {
        let num = |k: &str| self.txt(d, k).and_then(|t| t.parse::<f64>().ok()); let ruta = self.txt(d, "Storyboard.TargetProperty")?;
        let pasos: Vec<&str> = ruta.split(").").map(|p| p.trim_matches(|c| c == '(' || c == ')')).collect(); let ultimo = |p: &str| p.rsplit('.').next().unwrap_or(p).to_owned();
        let (quien, mut nodo) = match self.txt(d, "Storyboard.TargetName") { None => (id, None), Some(n) => match self.con_nombre(id, &n) { Some(e) => (e, None), None => { let (e, n) = self.nodo_con_nombre(id, &n)?; (e, Some(n)) } } };
        for (i, p) in pasos[..pasos.len() - 1].iter().enumerate() {
            let k = self.nombres.busca(&ultimo(p))?; let v = match &nodo { None if i == 0 => self.valor(quien, k), Some(n) => self.interpreta(quien, n.atr(k)?), _ => return None }; let V::Nodo(n) = v else { return None }; nodo = Some(n);
        }
        let p = pasos[pasos.len() - 1]; let prop = self.nombres.busca(&ultimo(p))?;
        // dentro de un grupo, la transformación de ese tipo
        if let (Some(n), Some((tipo, _))) = (&nodo, p.rsplit_once('.')) { if self.nombres.texto(n.tipo) == "TransformGroup" { nodo = n.hijos.iter().find(|h| self.nombres.texto(h.tipo) == tipo).cloned(); } }
        let curva = match self.nombres.busca("EasingFunction").and_then(|k| d.atr(k)).map(|a| self.interpreta(id, a)) { Some(V::Nodo(n)) => self.curva(&n), _ => Curva::Lineal };
        let canal = match &nodo { Some(n) => Canal::Nodo(Rc::as_ptr(n), prop), None => Canal::Prop(prop) }; let mut g = Guion::nuevo(quien, canal, num("From"), num("To")?, (duracion(&self.txt(d, "Duration")?)? as f64 * 1000.0).round(), curva);
        g.vuelve = self.txt(d, "AutoReverse").as_deref() == Some("True"); g.siempre = self.txt(d, "RepeatBehavior").as_deref() == Some("Forever"); g.retraso = self.txt(d, "BeginTime").and_then(|t| duracion(&t)).unwrap_or(0.0) as f64 * 1000.0; g.retraso = g.retraso.round(); Some(g)
    }
    fn curva(&self, n: &Nodo) -> Curva {
        let m = match self.txt(n, "EasingMode").as_deref() { Some("EaseIn") => Modo::Entra, Some("EaseInOut") => Modo::Ambos, _ => Modo::Sale }; let k = |p: &str, si_no: f64| self.txt(n, p).and_then(|t| t.parse().ok()).unwrap_or(si_no);
        match self.nombres.texto(n.tipo) { "CubicEase" => Curva::Cubica(m), "ExponentialEase" => Curva::Exponencial(k("Exponent", 2.0), m), "SineEase" => Curva::Seno(m), "BackEase" => Curva::Atras(k("Amplitude", 1.0), m), _ => Curva::Lineal }
    }
    // una transformación con nombre (`<TranslateTransform x:Name="KnobMove" />`) y el elemento que la lleva
    fn nodo_con_nombre(&self, id: Id, nombre: &str) -> Option<(Id, Rc<Nodo>)> {
        fn busca(a: &Arbol, n: &Rc<Nodo>, nombre: &str) -> Option<Rc<Nodo>> { if matches!(n.atr(a.n.name), Some(Atr::Texto(t)) if &**t == nombre) { return Some(n.clone()); } n.hijos.iter().find_map(|h| busca(a, h, nombre)) }
        let mut p = vec![id]; while let Some(i) = p.pop() { let e = self.e(i); if let Some(Atr::Nodos(v)) = e.nodo.atr(self.n.giro) { if let Some(n) = v.iter().find_map(|n| busca(self, n, nombre)) { return Some((i, n)); } } p.extend(&e.hijos); } None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn monta(x: &str) -> (Arbol, Id) { let mut a = Arbol::nuevo(); let n = Rc::new(crate::xaml::leer(&x.replacen('>', " xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'>", 1), &mut a.nombres).unwrap()); let i = a.crea(&n, None, None); (a, i) }
    #[test]
    fn el_adorno_descansa_si_cuesta() {
        assert_eq!(descanso(16.0, 0.0), 0.0); assert_eq!(descanso(90.0, 0.0), 400.0); assert_eq!(descanso(5000.0, 0.0), 1600.0);
        assert_eq!(descanso(70.0, 400.0), 400.0); /* por poco no cambia */ assert_eq!(descanso(10.0, 400.0), 0.0);
    }
    #[test]
    fn curvas_de_wpf() { for (c, t, v) in [(Curva::Cubica(Modo::Sale), 0.5, 0.875), (Curva::Seno(Modo::Ambos), 0.5, 0.5), (Curva::Exponencial(2.0, Modo::Entra), 0.5, 0.26894), (Curva::Atras(1.0, Modo::Entra), 0.5, -0.375), (Curva::Frena, 0.5, 0.75)] { assert!((c.en(t) - v).abs() < 1e-4, "{c:?} {}", c.en(t)); assert!(c.en(0.0).abs() < 1e-9 && (c.en(1.0) - 1.0).abs() < 1e-9); } }
    #[test]
    fn opacidad_suave() {
        use crate::arbol::Modelo; use std::cell::Cell;
        struct Linea(Cell<f64>); impl Modelo for Linea { fn dame(&self, p: &str) -> V { if p == "Emphasis" { V::Num(self.0.get()) } else { V::Nada } } }
        let (mut a, r) = monta("<Grid><TextBlock x:Name='T'><TextBlock.Style><Style TargetType='TextBlock'><Setter Property='local:Anim.SmoothOpacity' Value='{Binding Emphasis}'/></Style></TextBlock.Style></TextBlock></Grid>");
        let l = Rc::new(Linea(Cell::new(0.4))); a.uno(r).datos = Some(V::Modelo(l.clone())); a.cambia(); let t = a.con_nombre(r, "T").unwrap(); let o = a.n.opacity; let ve = |a: &Arbol| a.valor(t, o).num().unwrap();
        // recién creada, sin fundido
        a.vigila(); assert!(!a.animando()); assert_eq!(ve(&a), 0.4);
        // al activarse, 420 ms con seno; a la mitad del tiempo, la mitad del camino
        l.0.set(1.0); a.cambia(); a.vigila(); a.avanza(1000.0); a.avanza(1210.0); assert!((ve(&a) - 0.7).abs() < 1e-6);
        // si cambia a medias, sigue desde donde va
        l.0.set(0.55); a.cambia(); a.vigila(); a.avanza(1210.0); assert!((ve(&a) - 0.7).abs() < 1e-6); assert_eq!(a.avanza(1700.0), None); assert_eq!(ve(&a), 0.55);
        // la ventana vuelve de no verse: ya
        a.de_golpe = true; l.0.set(1.0); a.cambia(); a.vigila(); assert!(!a.animando()); assert_eq!(ve(&a), 1.0);
    }
    #[test]
    fn entra_sale_y_se_queda() {
        let (mut a, r) = monta("<Grid><Button x:Name='B'><Button.Template><ControlTemplate><Border x:Name='C' Opacity='0'><Border.RenderTransform><TransformGroup><ScaleTransform/><TranslateTransform Y='6'/></TransformGroup></Border.RenderTransform></Border><ControlTemplate.Triggers><Trigger Property='IsMouseOver' Value='True'><Trigger.EnterActions><BeginStoryboard><Storyboard><DoubleAnimation Storyboard.TargetName='C' Storyboard.TargetProperty='Opacity' To='1' Duration='0:0:0.1'/><DoubleAnimation Storyboard.TargetName='C' Storyboard.TargetProperty='(UIElement.RenderTransform).(TranslateTransform.Y)' To='0' Duration='0:0:0.2'/></Storyboard></BeginStoryboard></Trigger.EnterActions><Trigger.ExitActions><BeginStoryboard><Storyboard><DoubleAnimation Storyboard.TargetName='C' Storyboard.TargetProperty='Opacity' To='0' Duration='0:0:0.1'/></Storyboard></BeginStoryboard></Trigger.ExitActions></Trigger></ControlTemplate.Triggers></ControlTemplate></Button.Template></Button></Grid>");
        let b = a.con_nombre(r, "B").unwrap(); let c = a.con_nombre(b, "C").unwrap(); let o = a.n.opacity; a.vigila(); assert!(!a.animando());
        assert!(a.cambia_estado(b, "IsMouseOver", |e| e.encima = true)); a.vigila(); assert_eq!(a.avanza(1000.0), Some(0.0)); a.avanza(1050.0); assert_eq!(a.valor(c, o).num(), Some(0.5));
        a.cambia_estado(b, "IsMouseOver", |e| e.encima = false); a.vigila(); a.avanza(1050.0); a.avanza(1100.0); assert_eq!(a.valor(c, o).num(), Some(0.25)); assert_eq!(a.avanza(5000.0), None);
        assert_eq!(a.valor(c, o).num(), Some(0.0)); let y = a.nombres.busca("Y").unwrap(); assert!(a.e(c).animado.iter().any(|x| matches!(x.0, Canal::Nodo(_, p) if p == y) && x.1 == 0.0));
    }
}
