//! Los dibujos escritos como texto (`Data="M 4,4 L 18,18"`, `StreamGeometry`): el mismo lenguaje que SVG.
use windows::{core::*, Win32::Graphics::Direct2D::{Common::*, *}};
use windows_numerics::Vector2;

struct Lee<'a> { t: &'a [u8], i: usize }
impl Lee<'_> {
    fn salta(&mut self) { while self.t.get(self.i).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') { self.i += 1; } }
    fn orden(&mut self) -> Option<u8> { self.salta(); let c = *self.t.get(self.i)?; c.is_ascii_alphabetic().then(|| { self.i += 1; c }) }
    // «.0741.0741» y «1-2» son dos números
    fn num(&mut self) -> Option<f32> {
        self.salta(); let a = self.i; let (mut punto, mut exp) = (false, false);
        while let Some(&c) = self.t.get(self.i) { match c { b'0'..=b'9' => {} b'.' if !punto && !exp => punto = true, b'e' | b'E' if self.i > a && !exp => exp = true, b'+' | b'-' if self.i == a || matches!(self.t[self.i - 1], b'e' | b'E') => {} _ => break } self.i += 1; }
        let v = std::str::from_utf8(&self.t[a..self.i]).ok()?.parse().ok(); if v.is_none() { self.i = a; } v
    }
    // las dos banderas de un arco pueden ir pegadas: «a1 1 0 01.5 0»
    fn bandera(&mut self) -> Option<bool> { self.salta(); let c = *self.t.get(self.i)?; matches!(c, b'0' | b'1').then(|| { self.i += 1; c == b'1' }) }
    fn punto(&mut self, o: Vector2) -> Option<Vector2> { Some(Vector2 { X: self.num()? + o.X, Y: self.num()? + o.Y }) }
}

/// Lo que ocupa sin estirar, como en WPF: hasta donde llega el dibujo, con su línea.
pub fn medida(t: &str, linea: f32) -> crate::medir::Tam { unsafe {
    thread_local! { static F: Option<ID2D1Factory> = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok() }; }
    let caja = F.with(|f| f.as_ref().filter(|_| !t.is_empty()).and_then(|f| geometria(f, t).ok()?.GetBounds(None).ok()));
    caja.map_or_else(Default::default, |c| crate::medir::Tam { w: (c.right + linea / 2.0).max(0.0), h: (c.bottom + linea / 2.0).max(0.0) })
} }

pub fn geometria(f: &ID2D1Factory, t: &str) -> Result<ID2D1PathGeometry> { unsafe {
    let g = f.CreatePathGeometry()?; let s = g.Open()?; let mut l = Lee { t: t.as_bytes(), i: 0 };
    let cero = Vector2 { X: 0.0, Y: 0.0 }; let (mut p, mut ini, mut dentro, mut orden) = (cero, cero, false, 0u8); let (mut c3, mut c2) = (None::<Vector2>, None::<Vector2>);
    let refleja = |p: Vector2, c: Option<Vector2>| c.map_or(p, |c| Vector2 { X: 2.0 * p.X - c.X, Y: 2.0 * p.Y - c.Y });
    loop {
        match l.orden() { Some(c) => orden = c, None => { l.salta(); if l.i >= l.t.len() || orden == 0 { break; } if orden == b'M' { orden = b'L' } if orden == b'm' { orden = b'l' } } }
        let o = if orden.is_ascii_lowercase() { p } else { cero }; let que = orden.to_ascii_uppercase();
        if que == b'F' { let n = l.num(); s.SetFillMode(if n == Some(1.0) { D2D1_FILL_MODE_WINDING } else { D2D1_FILL_MODE_ALTERNATE }); orden = 0; continue; }
        if que == b'Z' { if dentro { s.EndFigure(D2D1_FIGURE_END_CLOSED); dentro = false; } p = ini; orden = 0; continue; }
        if que != b'M' && !dentro { s.BeginFigure(p, D2D1_FIGURE_BEGIN_FILLED); ini = p; dentro = true; }
        let (mut n3, mut n2) = (None, None);
        let hecho = (|| Some(match que {
            b'M' => { let q = l.punto(o)?; if dentro { s.EndFigure(D2D1_FIGURE_END_OPEN); } s.BeginFigure(q, D2D1_FIGURE_BEGIN_FILLED); dentro = true; ini = q; q }
            b'L' => { let q = l.punto(o)?; s.AddLine(q); q }
            b'H' => { let q = Vector2 { X: l.num()? + o.X, Y: p.Y }; s.AddLine(q); q }
            b'V' => { let q = Vector2 { X: p.X, Y: l.num()? + o.Y }; s.AddLine(q); q }
            b'C' | b'S' => { let a = if que == b'C' { l.punto(o)? } else { refleja(p, c3) }; let b = l.punto(o)?; let q = l.punto(o)?; s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: a, point2: b, point3: q }); n3 = Some(b); q }
            b'Q' | b'T' => { let a = if que == b'Q' { l.punto(o)? } else { refleja(p, c2) }; let q = l.punto(o)?; s.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: a, point2: q }); n2 = Some(a); q }
            b'A' => { let (rx, ry, giro) = (l.num()?, l.num()?, l.num()?); let (grande, horario) = (l.bandera()?, l.bandera()?); let q = l.punto(o)?; s.AddArc(&D2D1_ARC_SEGMENT { point: q, size: D2D_SIZE_F { width: rx, height: ry }, rotationAngle: giro, sweepDirection: if horario { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE }, arcSize: if grande { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL } }); q }
            _ => return None,
        }))();
        // un dibujo mal escrito se queda en lo que se entendió
        let Some(q) = hecho else { break }; p = q; c3 = n3; c2 = n2;
    }
    if dentro { s.EndFigure(D2D1_FIGURE_END_OPEN); } s.Close()?; Ok(g)
} }
