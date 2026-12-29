//! Las animaciones que lanza el programa y no el diseño: cambiar de página, la portada de cabecera y su destello, las tarjetas, el saludo y la portada de la barra. Tiempos y curvas, los del C# (`MainWindow.Animations.cs`).
use crate::{anima::{Canal, Curva, Guion, Modo, Mov}, arbol::{Id, V}, medir::Rect, pintar::Pintor, propios::{Propio, Que}, ventana::Ventana};
use dibujos::{transicion::{self, Anim, Estilo, Propiedad, Trozo}, curvas::Curva as Suya};
use windows::{core::*, Win32::Graphics::Direct2D::{Common::*, *}};
use windows_numerics::Matrix3x2;

const EASE: Curva = Curva::Cubica(Modo::Sale); const SEDA: Curva = Curva::Exponencial(5.0, Modo::Sale); const SALTO: Curva = Curva::Atras(0.45, Modo::Sale);
fn curva(c: Suya) -> Curva { match c { Suya::Lineal => Curva::Lineal, Suya::CubicaEntrada => Curva::Cubica(Modo::Entra), Suya::CubicaSalida => EASE, Suya::CubicaEntradaSalida => Curva::Cubica(Modo::Ambos), Suya::ExpoSalida => SEDA, Suya::SenoSalida => Curva::Seno(Modo::Sale), Suya::SenoEntradaSalida => Curva::Seno(Modo::Ambos), Suya::Atras(a) => Curva::Atras(a, Modo::Sale) } }

/// Una imagen hecha aparte que se enseña en un `Image` del diseño, o rota en trozos en un `Canvas`.
pub struct Foto { mapa: ID2D1Bitmap, trozos: Vec<Trozo>, desde: f64 }
/// Lo de dentro de algo borroso que se mueve entero: mientras no cambie, no se vuelve a pintar.
pub struct Capa { pub mapa: ID2D1Bitmap1, pub sitio: Rect, pub mitad: f32 }
pub type Capas = std::cell::RefCell<crate::rapido::Tabla<Id, Capa>>;
/// Pinta el procesador: lo borroso, a menos resolución.
pub(crate) static SIN_TARJETA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[derive(Default)]
pub(crate) struct Gestos { azar: u64, estilo: Option<Estilo>, entra: Option<Vec<Anim>>, pagina: f64, tarjeta: (f64, u32), sin_vuelo: f64, brillo: Option<(V, ID2D1Bitmap)>, /** un destello cuya portada aún no ha llegado */ espera: Option<(Id, V, Id, f64)>, desliza: Option<Desliza> }

struct Desliza { id: Id, de: f64, a: f64, desde: f64, ms: f64, puesto: f64 }
impl Gestos { pub fn suelta(&mut self) { self.brillo = None; } }
impl Pintor<'_> {
    /// Pinta la foto de un elemento, si la tiene. Devuelve si la tenía.
    pub(crate) fn foto(&self, id: Id, r: Rect) -> bool { unsafe {
        let p = self.propios.borrow(); let Some(Propio { que: Que::Foto(f), .. }) = p.cosas.get(&id) else { return false };
        let rf = |x: f32, y: f32, w: f32, h: f32| D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }; if f.trozos.is_empty() { self.d.DrawBitmap(&f.mapa, Some(&rf(r.x, r.y, r.w, r.h)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None); return true; }
        let t = p.ahora - f.desde; let q = f.mapa.GetSize(); let (c, l) = (transicion::COLUMNAS as f32, transicion::FILAS as f32); let (w, h, qw, qh) = (r.w / c, r.h / l, q.width / c, q.height / l); let mut m = Matrix3x2::default(); self.d.GetTransform(&mut m);
        for z in &f.trozos {
            let k = |p: Propiedad, si_no: f64| z.anims.iter().find(|a| a.propiedad == p).map_or(si_no, |a| a.valor(t)) as f32; let op = k(Propiedad::Opacidad, 1.0); if op <= 0.0 { continue; } let (x, y) = (r.x + z.columna as f32 * w, r.y + z.fila as f32 * h); let (mx, my) = (x + (w + 1.0) / 2.0, y + (h + 1.0) / 2.0);
            self.d.SetTransform(&(Matrix3x2::translation(-mx, -my) * Matrix3x2::scale(k(Propiedad::EscalaX, 1.0), k(Propiedad::EscalaY, 1.0)) * Matrix3x2::rotation(k(Propiedad::Angulo, 0.0)) * Matrix3x2::translation(mx + k(Propiedad::X, 0.0), my + k(Propiedad::Y, 0.0)) * m));
            self.d.DrawBitmap(&f.mapa, Some(&rf(x, y, w + 1.0, h + 1.0)), op, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, Some(&rf(z.columna as f32 * qw, z.fila as f32 * qh, qw, qh)));
        } self.d.SetTransform(&m); true
    } }
}

impl Ventana {
    // de 0 a 1, sin repetir
    fn azar(&mut self) -> f64 { let g = &mut self.gestos; if g.azar == 0 { g.azar = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64 | 1); } g.azar ^= g.azar << 13; g.azar ^= g.azar >> 7; g.azar ^= g.azar << 17; (g.azar >> 11) as f64 / (1u64 << 53) as f64 }
    fn lado(&mut self) -> f64 { if self.azar() < 0.5 { -1.0 } else { 1.0 } }
    fn se_anima(&self) -> bool { self.a.animaciones && self.a_la_vista_ya() }
    fn mueve(&mut self, id: Id, m: Mov, desde: impl Into<Option<f64>>, hasta: f64, ms: f64, retraso: f64, c: Curva) { let mut g = Guion::nuevo(id, Canal::Mov(m), desde.into(), hasta, ms, c); g.retraso = retraso; self.a.anima(g); }
    fn funde(&mut self, id: Id, desde: f64, hasta: f64, ms: f64, retraso: f64, c: Curva) { let mut g = Guion::nuevo(id, Canal::Prop(self.a.n.opacity), Some(desde), hasta, ms, c); g.retraso = retraso; self.a.anima(g); }
    fn lanza(&mut self, id: Id, v: &[Anim]) { for a in v { let c = curva(a.curva); let m = match a.propiedad { Propiedad::Opacidad => { self.funde(id, a.de, a.a, a.duracion_ms, a.retraso_ms, c); continue; } Propiedad::Desenfoque => Mov::Borroso, Propiedad::EscalaX => Mov::EscalaX, Propiedad::EscalaY => Mov::EscalaY, Propiedad::Angulo => Mov::Giro, Propiedad::X => Mov::X, Propiedad::Y => Mov::Y }; self.mueve(id, m, a.de, a.a, a.duracion_ms, a.retraso_ms, c); } }

    // enseña una imagen en un elemento durante `ms`
    fn ensena(&mut self, id: Id, mapa: ID2D1Bitmap, trozos: Vec<Trozo>, ms: f64) {
        let ahora = self.ahora(); let p = Propio::nuevo(Que::Foto(Foto { mapa, trozos, desde: ahora })); self.propios.borrow_mut().cosas.insert(id, p);
        let v = self.a.n.visibility; self.a.pon(id, v, "Visible".into()); self.a.repinta.push(id); self.citas.retain(|c| c.1 != crate::entrada::Cita::Quita(id)); self.citas.push((ahora + ms, crate::entrada::Cita::Quita(id)));
    }
    pub(crate) fn quita_foto(&mut self, id: Id) { self.propios.borrow_mut().cosas.remove(&id); if self.a.vale(id) { let v = self.a.n.visibility; self.a.pon(id, v, "Collapsed".into()); } }

    // ---------- páginas ----------

    /// Antes de cambiar de página: fotografía la vieja (`pagina`) y la despide en `foto` o, rota, en `trozos`.
    pub fn sale_pagina(&mut self, pagina: Id, foto: Id, trozos: Id) {
        self.gestos.entra = None; if !self.se_anima() { return; } let Some(r) = self.cajas.get(&pagina).map(|c| c.sitio) else { return }; if r.w < 20.0 || r.h < 20.0 { return; }
        // a un punto por cada dos: se va borrosa enseguida
        let Some(mapa) = self.fotografia(r, 0.5, |p| p.pinta(pagina)) else { return }; let s = (self.azar() * u64::MAX as f64) as u64; let e = transicion::estilo_siguiente(self.gestos.estilo.unwrap_or(Estilo::Estallido), s); self.gestos.estilo = Some(e); self.sale_con(e, s, r, mapa, foto, trozos);
    }
    fn sale_con(&mut self, e: Estilo, s: u64, r: Rect, mapa: ID2D1Bitmap, foto: Id, trozos: Id) {
        let t = transicion::transicion(Some(e), s, r.w as f64, r.h as f64); let dura = t.salida.iter().map(Anim::fin).fold(0.0, f64::max); self.quita_foto(foto); self.quita_foto(trozos); let en = if t.trozos.is_empty() { foto } else { trozos }; self.ensena(en, mapa, t.trozos, dura); self.lanza(en, &t.salida); self.gestos.entra = Some(t.entrada);
    }
    /// Al enseñar la nueva: entra según cómo se haya ido la otra, o con una entrada corta si no había.
    pub fn entra_pagina(&mut self, pagina: Id) { let t = self.ahora(); self.gestos.pagina = t; self.gestos.tarjeta.1 = 0; let v = self.gestos.entra.take(); if !self.se_anima() { return; } let v = v.unwrap_or_else(|| transicion::transicion(None, 1, 0.0, 0.0).entrada); self.lanza(pagina, &v); }
    fn fotografia(&self, r: Rect, k: f32, f: impl Fn(&Pintor) -> Result<()>) -> Option<ID2D1Bitmap> { let dc = self.tarjeta_ya()?; let d: ID2D1RenderTarget = dc.cast().ok()?; self.pintor(&d, r).aparte(&dc, r, k, &f).ok()?.cast().ok() }

    /// La portada pequeña de la cabecera aparece con un salto, y `brillo` suelta un destello con sus colores.
    pub fn sale_portada(&mut self, portada: Id, cual: &V, brillo: Id) {
        if !self.se_anima() || self.ahora() - self.gestos.pagina > 2500.0 { return; } let giro = self.lado() * (14.0 + self.azar() * 16.0); self.funde(portada, 0.0, 1.0, 260.0, 0.0, Curva::Lineal);
        self.mueve(portada, Mov::EscalaX, 0.35, 1.0, 780.0, 0.0, SALTO); self.mueve(portada, Mov::EscalaY, 0.35, 1.0, 780.0, 0.0, SALTO); self.mueve(portada, Mov::Giro, giro, 0.0, 780.0, 0.0, SALTO); self.destello(portada, cual, brillo);
    }
    /// Han llegado imágenes: suelta el destello que esperaba la suya.
    pub(crate) fn llega_foto(&mut self) { if let Some((a, v, b, tope)) = self.gestos.espera.take() { if self.ahora() < tope && self.a.vale(a) && self.a.vale(b) { if self.album.cargada(&v).is_some() { self.destello(a, &v, b); } else { self.gestos.espera = Some((a, v, b, tope)); } } } }
    fn destello(&mut self, ancla: Id, cual: &V, brillo: Id) {
        let (Some(a), Some(padre)) = (self.cajas.get(&ancla).map(|c| c.sitio), self.a.e(brillo).padre.and_then(|p| self.cajas.get(&p)).map(|c| c.sitio)) else { return };
        let mapa = match &self.gestos.brillo { Some((v, m)) if v == cual => m.clone(), _ => { let Some(m) = self.brillo_de(cual) else { self.gestos.espera = Some((ancla, cual.clone(), brillo, self.ahora() + 1500.0)); return }; self.gestos.brillo = Some((cual.clone(), m.clone())); m } };
        let n = self.a.nombres.de("Margin"); self.a.pon(brillo, n, format!("{},{},0,0", a.x + a.w / 2.0 - padre.x - 256.0, a.y + a.h / 2.0 - padre.y - 256.0).as_str().into()); self.ensena(brillo, mapa, vec![], 1100.0); self.funde(brillo, 0.0, 1.0, 1100.0, 0.0, Curva::Destello); for m in [Mov::EscalaX, Mov::EscalaY] { self.mueve(brillo, m, 0.4, 3.4, 1100.0, 0.0, SEDA); }
    }
    // la portada a 320, borrosa (radio 45), en un cuadro de 512, todo a la mitad (en puntos: un efecto no entiende de ppp)
    fn brillo_de(&self, cual: &V) -> Option<ID2D1Bitmap> {
        let r = Rect { x: 0.0, y: 0.0, w: 256.0, h: 256.0 }; let dc = self.tarjeta_ya()?; let d: ID2D1RenderTarget = dc.cast().ok()?; let b = self.album.cargada(cual)?; let q = unsafe { b.GetSize() }; let l = q.width.min(q.height); let de = D2D_RECT_F { left: (q.width - l) / 2.0, top: (q.height - l) / 2.0, right: (q.width + l) / 2.0, bottom: (q.height + l) / 2.0 };
        let p = self.pintor(&d, r); let limpia = p.aparte(&dc, r, 1.0, &|p| { unsafe { p.d.DrawBitmap(&b, Some(&D2D_RECT_F { left: 48.0, top: 48.0, right: 208.0, bottom: 208.0 }), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, Some(&de)) }; Ok(()) }).ok()?;
        let f = p.borra(&dc, &limpia, 22.5).ok()?; p.aparte(&dc, r, 1.0, &|p| unsafe { let c: ID2D1DeviceContext = p.d.cast()?; c.DrawImage(&f.GetOutput()?, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER); Ok(()) }).ok()?.cast().ok()
    }

    // ---------- lo demás ----------

    /// Ha cambiado la canción: la portada de la barra da la vuelta y su aro suelta luz.
    pub fn voltea(&mut self, portada: Id, aro: Id) { if !self.se_anima() || !self.a.visible(portada) { return; } let (v, l) = transicion::volteo(); self.lanza(portada, &v); self.lanza(aro, &l); }
    /// Cambian las columnas: las tarjetas que se vuelven a crear por eso aparecen sin vuelo.
    pub fn recoloca_tarjetas(&mut self) { self.gestos.sin_vuelo = self.ahora() + 400.0; }
    /// Para lo que se esté moviendo en ese elemento, y se queda como está.
    pub fn quieto(&mut self, id: Id) { self.a.guiones.retain(|g| g.id != id); }
    /// Lo que ocupa su texto en seminegrita, sin cortar.
    pub fn ancho_en_negrita(&self, id: Id) -> f64 { let mut l = self.a.letra(id); l.peso = "SemiBold".into(); crate::medir::Medidas::texto(&*self.letras, &self.a.texto(id), &l, crate::medir::SIN_LIMITE).w as f64 }
    /// Una tarjeta recién creada entra volando, una detrás de otra. Las que no se ven, no.
    pub fn entra_tarjeta(&mut self, id: Id) {
        if !self.se_anima() || self.ahora() < self.gestos.sin_vuelo || self.fuera_de_vista(id) { return; } let t = self.ahora(); if t - self.gestos.tarjeta.0 > 250.0 { self.gestos.tarjeta.1 = 0; } let ret = self.gestos.tarjeta.1.min(12) as f64 * 32.0; self.gestos.tarjeta = (t, self.gestos.tarjeta.1 + 1);
        let (x, y, g, e) = ((self.azar() - 0.5) * 90.0, 40.0 + self.azar() * 50.0, (self.azar() - 0.5) * 28.0, 0.78 + self.azar() * 0.1); self.funde(id, 0.0, 1.0, 320.0, ret, EASE); self.mueve(id, Mov::X, x, 0.0, 640.0, ret, SEDA); for (m, de, a) in [(Mov::Y, y, 0.0), (Mov::Giro, g, 0.0), (Mov::EscalaX, e, 1.0), (Mov::EscalaY, e, 1.0)] { self.mueve(id, m, de, a, 640.0, ret, SALTO); }
    }
    fn fuera_de_vista(&self, id: Id) -> bool { let mut a = self.a.e(id).padre; while let Some(i) = a { if self.a.es(i, "ScrollViewer") { return match (self.cajas.get(&i), self.cajas.get(&id)) { (Some(v), Some(c)) => v.sitio.h > 0.0 && (c.sitio.y >= v.sitio.y + v.sitio.h || c.sitio.y + c.sitio.h <= v.sitio.y), _ => false }; } a = self.a.e(i).padre; } false }
    /// El ratón entra en una tarjeta (se inclina y crece un poco) o sale.
    pub fn tarjeta(&mut self, id: Id, encima: bool) { if encima { if !self.se_anima() { return; } let g = self.lado() * (1.5 + self.azar() * 2.5); for (m, v) in [(Mov::Giro, g), (Mov::EscalaX, 1.045), (Mov::EscalaY, 1.045)] { self.mueve(id, m, None, v, 340.0, 0.0, SALTO); } } else { for (m, v) in [(Mov::Giro, 0.0), (Mov::EscalaX, 1.0), (Mov::EscalaY, 1.0)] { if self.a.animado(id, &Canal::Mov(m)).is_some() { self.mueve(id, m, None, v, 380.0, 0.0, EASE); } } } }
    /// Una letra del saludo.
    pub fn saluda(&mut self, id: Id, i: usize) { if !self.se_anima() { return; } let ret = 120.0 + i as f64 * 38.0; let (y, g, e) = ((self.azar() - 0.5) * 80.0, (self.azar() - 0.5) * 70.0, 1.5 + self.azar() * 0.6); self.funde(id, 0.0, 1.0, 300.0, ret, Curva::Lineal); for (m, de, a) in [(Mov::Y, y, 0.0), (Mov::Giro, g, 0.0), (Mov::EscalaX, e, 1.0), (Mov::EscalaY, e, 1.0)] { self.mueve(id, m, de, a, 700.0, ret, SALTO); } }
    /// El sol (gira) o la luna (flota) del saludo. A 10 fotogramas por segundo se ve igual.
    pub fn astro(&mut self, id: Id, noche: bool) { if !self.a.animaciones { return; } self.funde(id, 0.0, 1.0, 600.0, 0.0, Curva::Lineal); let mut g = if noche { Guion::nuevo(id, Canal::Mov(Mov::Y), Some(-2.0), 2.0, 3500.0, Curva::Seno(Modo::Ambos)) } else { Guion::nuevo(id, Canal::Mov(Mov::Giro), Some(0.0), 360.0, 90000.0, Curva::Lineal) }; g.siempre = true; g.vuelve = noche; g.fps = 10; self.a.anima(g); }

    // ---------- Ajustes ----------

    /// La tarjeta de Ajustes aparece con un fundido, creciendo un poco.
    pub fn abre_tarjeta(&mut self, id: Id) { if !self.se_anima() { return; } self.funde(id, 0.0, 1.0, 220.0, 0.0, EASE); for m in [Mov::EscalaX, Mov::EscalaY] { self.mueve(id, m, 0.94, 1.0, 320.0, 0.0, Curva::Atras(0.25, Modo::Sale)); } self.mueve(id, Mov::Y, 18.0, 0.0, 320.0, 0.0, EASE); }
    /// Y se va: al acabar llega `Programa::acabada` con `aviso`. Devuelve `false` si no hay animación (se cierra ya).
    pub fn cierra_tarjeta(&mut self, id: Id, aviso: u32) -> bool { if !self.se_anima() { return false; } let c = Curva::Cubica(Modo::Entra); for (m, v) in [(Mov::EscalaX, 0.96), (Mov::EscalaY, 0.96), (Mov::Y, 10.0)] { self.mueve(id, m, None, v, 180.0, 0.0, c); } let mut g = Guion::nuevo(id, Canal::Prop(self.a.n.opacity), None, 0.0, 180.0, c); g.aviso = aviso; self.a.anima(g); true }
    /// Oscurece un poco la ventana mientras Ajustes está abierto, y la aclara al cerrarlo.
    pub fn oscurece(&mut self, velo: Id, si: bool) { let v = self.a.n.visibility; let o = self.a.n.opacity; let hasta = if si { 0.25 } else { 0.0 }; if !self.se_anima() { self.a.fija(velo, Canal::Prop(o), Some(hasta)); self.a.pon(velo, v, if si { "Visible" } else { "Collapsed" }.into()); return; } self.a.pon(velo, v, "Visible".into()); self.citas.retain(|c| c.1 != crate::entrada::Cita::Quita(velo)); let ms = if si { 260.0 } else { 180.0 }; self.a.anima(Guion::nuevo(velo, Canal::Prop(o), None, hasta, ms, if si { EASE } else { Curva::Cubica(Modo::Entra) })); if !si { let t = self.ahora() + ms + 20.0; self.citas.push((t, crate::entrada::Cita::Quita(velo))); } }
    /// Baja hasta `y` con suavidad. Si alguien mueve la barra o la rueda mientras, manda él.
    pub fn desliza_a(&mut self, c: Id, y: f64) { let d = (y - self.bajado.get(&c).map_or(0.0, |b| b.1)).abs(); self.desliza_en(c, y, (180.0 + d / 8.0).clamp(220.0, 420.0)); }
    /// Lo mismo, en `ms` (0: ya).
    pub fn desliza_en(&mut self, c: Id, y: f64, ms: f64) { self.gestos.desliza = None; let de = self.bajado.get(&c).map_or(0.0, |b| b.1); let a = y.clamp(0.0, self.a.valor(c, self.a.n.max_y).num().unwrap_or(0.0)); let d = (a - de).abs(); if !self.se_anima() || d < 0.5 || ms <= 0.0 { self.baja_a(c, a); return; } let t = self.ahora(); self.gestos.desliza = Some(Desliza { id: c, de, a, desde: t, ms, puesto: de }); self.citas.retain(|c| c.1 != crate::entrada::Cita::Desliza); self.citas.push((t, crate::entrada::Cita::Desliza)); }
    pub(crate) fn sigue_deslizando(&mut self) { let t = self.ahora(); let Some(mut d) = self.gestos.desliza.take() else { return }; if !self.a.vale(d.id) || self.bajado.get(&d.id).map_or(0.0, |b| b.1) != d.puesto { return; } let p = ((t - d.desde) / d.ms).clamp(0.0, 1.0); d.puesto = d.de + (d.a - d.de) * EASE.en(p); self.baja_a(d.id, d.puesto); if p < 1.0 { self.citas.push((t + self.periodo, crate::entrada::Cita::Desliza)); self.gestos.desliza = Some(d); } }
}
