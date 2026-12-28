//! Lo que se pinta fuera de su sitio: transformaciones, sombras y desenfoques. Aquí se sabe dónde acaba cada cosa en la ventana.
use crate::{anima::{Canal, Mov}, arbol::{Arbol, Id, V}, medir::Rect, valor::numero, xaml::Nodo};
use windows_numerics::{Matrix3x2, Vector2};

pub use crate::rapido::Cajas;
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Efecto { Borroso(f32), Sombra { radio: f32, x: f32, y: f32, op: f32 } }
impl Efecto {
    /// Cuánto se sale de lo que pinta el elemento.
    pub fn crece(self, r: Rect) -> Rect { let (m, x, y) = match self { Efecto::Borroso(m) => (m, 0.0, 0.0), Efecto::Sombra { radio, x, y, .. } => (radio, x, y) }; let m = m.ceil() + 1.0; r.une(Rect { x: r.x + x - m, y: r.y + y - m, w: r.w + 2.0 * m, h: r.h + 2.0 * m }) }
}

pub fn envuelve(m: &Matrix3x2, r: Rect) -> Rect {
    let p = |x: f32, y: f32| (x * m.M11 + y * m.M21 + m.M31, x * m.M12 + y * m.M22 + m.M32); let v = [p(r.x, r.y), p(r.x + r.w, r.y), p(r.x, r.y + r.h), p(r.x + r.w, r.y + r.h)];
    let f = |k: fn(&(f32, f32)) -> f32| (v.iter().map(k).fold(f32::MAX, f32::min), v.iter().map(k).fold(f32::MIN, f32::max)); let ((a, b), (c, d)) = (f(|p| p.0), f(|p| p.1)); Rect { x: a, y: c, w: b - a, h: d - c }
}

pub fn al_reves(m: &Matrix3x2) -> Option<Matrix3x2> {
    let d = m.M11 * m.M22 - m.M12 * m.M21; if d.abs() < 1e-9 { return None; } let (a, b, c, e) = (m.M22 / d, -m.M12 / d, -m.M21 / d, m.M11 / d);
    Some(Matrix3x2 { M11: a, M12: b, M21: c, M22: e, M31: -(m.M31 * a + m.M32 * c), M32: -(m.M31 * b + m.M32 * e) })
}

impl Arbol {
    pub(crate) fn atr_de(&self, id: Id, n: &Nodo, p: &str) -> Option<V> { let k = self.nombres.busca(p)?; if !self.e(id).animado.is_empty() { if let Some(v) = self.animado(id, &Canal::Nodo(n, k)) { return Some(V::Num(v)); } } Some(self.interpreta(id, n.atr(k)?)) }

    /// La transformación del elemento (la del diseño y la que le ponga el programa), ya con su origen, para un sitio dado.
    pub fn gira(&self, id: Id, r: Rect) -> Option<Matrix3x2> {
        let (k, x, y) = self.e(id).escala.get(); let m = self.gira_solo(id, r); if k == 1.0 { return m; } let e = Matrix3x2::scale_around(k, k, Vector2 { X: x, Y: y }); Some(m.map_or(e, |m| m * e))
    }
    fn gira_solo(&self, id: Id, r: Rect) -> Option<Matrix3x2> {
        let v = self.busca(id, self.n.giro); let mut m = Matrix3x2::identity(); if let Some(V::Nodo(n)) = &v { m = self.matriz(id, n); }
        let e = self.e(id); if e.animado.iter().any(|x| matches!(x.0, Canal::Mov(_))) {
            let k = |q: Mov, si_no: f32| self.animado(id, &Canal::Mov(q)).map_or(si_no, |v| v as f32); m = m * Matrix3x2::scale(k(Mov::EscalaX, 1.0), k(Mov::EscalaY, 1.0)) * Matrix3x2::rotation(k(Mov::Giro, 0.0)) * Matrix3x2::translation(k(Mov::X, 0.0), k(Mov::Y, 0.0)); }
        if m == Matrix3x2::identity() { return None; }
        let o: Vec<f32> = self.nombres.busca("RenderTransformOrigin").map(|n| self.valor(id, n).texto()).iter().flat_map(|t| t.split(',').filter_map(numero)).collect(); let o = if o.len() == 2 { (r.x + o[0] * r.w, r.y + o[1] * r.h) } else { (r.x, r.y) };
        Some(Matrix3x2::translation(-o.0, -o.1) * m * Matrix3x2::translation(o.0, o.1))
    }
    pub(crate) fn matriz(&self, id: Id, n: &Nodo) -> Matrix3x2 {
        let k = |p: &str, si_no: f32| self.atr_de(id, n, p).and_then(|v| v.num()).map_or(si_no, |v| v as f32); let c = Vector2 { X: k("CenterX", 0.0), Y: k("CenterY", 0.0) };
        match self.nombres.texto(n.tipo) { "RotateTransform" => Matrix3x2::rotation_around(k("Angle", 0.0), c), "TranslateTransform" => Matrix3x2::translation(k("X", 0.0), k("Y", 0.0)), "ScaleTransform" => Matrix3x2::scale_around(k("ScaleX", 1.0), k("ScaleY", 1.0), c), "TransformGroup" => n.hijos.iter().fold(Matrix3x2::identity(), |m, h| m * self.matriz(id, h)), _ => Matrix3x2::identity() }
    }
    pub fn efecto(&self, id: Id) -> Option<Efecto> {
        if let Some(r) = self.animado(id, &Canal::Mov(Mov::Borroso)) { return (r > 0.0).then_some(Efecto::Borroso(r as f32)); }
        let V::Nodo(n) = self.busca(id, self.n.effect)? else { return None }; let k = |p: &str, si_no: f32| self.atr_de(id, &n, p).and_then(|v| v.num()).map_or(si_no, |v| v as f32);
        match self.nombres.texto(n.tipo) {
            "BlurEffect" => Some(Efecto::Borroso(k("Radius", 5.0))).filter(|e| *e != Efecto::Borroso(0.0)),
            "DropShadowEffect" => { let (a, d) = (k("Direction", 315.0).to_radians(), k("ShadowDepth", 5.0)); Some(Efecto::Sombra { radio: k("BlurRadius", 5.0), x: d * a.cos(), y: -d * a.sin(), op: k("Opacity", 1.0) }) }
            _ => None,
        }
    }
    pub(crate) fn recorta(&self, id: Id) -> bool { matches!(self.nombres.texto(self.e(id).nodo.tipo), "ScrollViewer" | "ScrollContentPresenter") || self.nombres.busca("ClipToBounds").is_some_and(|n| self.valor(id, n).si()) || self.redondeado(id).is_some() }
    /// `Clip`: aquí, solo el radio de las esquinas a las que se recorta (en C# lo pone el código).
    pub(crate) fn redondeado(&self, id: Id) -> Option<f32> { self.nombres.busca("Clip").and_then(|n| self.valor(id, n).num()).map(|x| x as f32) }
    fn escondido(&self, id: Id) -> bool { !matches!(&*self.valor(id, self.n.visibility).texto(), "" | "Visible") }

    /// Lo que ocupa pintado, con lo de dentro, sus giros y su sombra, en el sitio de su padre.
    pub(crate) fn ocupa(&self, cajas: &Cajas, id: Id) -> Rect {
        let k = &self.e(id).abarca; let (t, r) = k.get(); if t == self.traza() { return r; } let r = self.ocupa_ya(cajas, id); k.set((self.traza(), r)); r
    }
    fn ocupa_ya(&self, cajas: &Cajas, id: Id) -> Rect {
        let Some(c) = cajas.get(&id) else { return Rect::default() }; if self.es(id, "Popup") || self.escondido(id) { return Rect::default(); } let mut r = c.sitio;
        if !self.recorta(id) { for h in &self.e(id).hijos { let q = self.ocupa(cajas, *h); if !q.vacio() { r = if r.vacio() { q } else { r.une(q) }; } } }
        if let Some(q) = c.corta { r = r.corta(q); } if let Some(e) = self.efecto(id) { r = e.crece(r); } self.gira(id, c.sitio).map_or(r, |m| envuelve(&m, r))
    }
    /// Lo que pinta por dentro, sin contar su propio giro ni su efecto.
    pub fn huella_dentro(&self, cajas: &Cajas, id: Id) -> Rect { let Some(c) = cajas.get(&id) else { return Rect::default() }; let r = c.sitio; if self.recorta(id) { return r; } let r = self.e(id).hijos.iter().fold(r, |r, h| { let q = self.ocupa(cajas, *h); if q.vacio() { r } else if r.vacio() { q } else { r.une(q) } }); c.corta.map_or(r, |q| r.corta(q)) }
    /// Lo mismo, pero en la ventana: contando lo que hagan los de fuera.
    pub fn huella(&self, cajas: &Cajas, id: Id) -> Rect {
        let mut r = self.ocupa(cajas, id); let mut a = self.e(id).padre;
        while let Some(i) = a.filter(|p| !self.es(*p, "Popup")) { if r.vacio() || self.escondido(i) { return Rect::default(); } if let Some(c) = cajas.get(&i) { if self.recorta(i) { r = r.corta(c.sitio); } if let Some(q) = c.corta { r = r.corta(q); } if let Some(e) = self.efecto(i) { r = e.crece(r); } if let Some(m) = self.gira(i, c.sitio) { r = envuelve(&m, r); } } a = self.e(i).padre; }
        if r.vacio() { r } else { Rect { x: r.x - 1.0, y: r.y - 1.0, w: r.w + 2.0, h: r.h + 2.0 } }
    }
}
