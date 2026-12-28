//! Los controles que se dibujan solos (`Vinyl`, `BlurredCover`, `EqualizerBars`, `WaveformBar` y la aurora): aquí se les pasan sus valores y se sabe cuándo les toca otro fotograma.
use crate::{arbol::{Id, V}, medir::{Rect, Tam}, pintar::Pintor};
use dibujos::{Aurora, Barras, Onda, PortadaBorrosa, Vinilo};
use windows::{core::*, Win32::Graphics::Direct2D::{Common::*, *}};

pub enum Que { Vinilo(Box<Vinilo>), Borrosa(Box<PortadaBorrosa>), Barras(Barras), Onda(Onda), Aurora(Box<Aurora>), Foto(crate::gestos::Foto) }
/// `toca`: cuándo hay que volver a pintarlo (ms); `None` = está quieto.
pub struct Propio { pub que: Que, pub toca: Option<f64>, visto: Option<V>, pub(crate) falta: bool, si: bool, oculto: bool }
impl Propio {
    pub fn nuevo(que: Que) -> Propio { Propio { que, toca: None, visto: None, falta: false, si: false, oculto: true } }
    /// No se ve: no pide más fotogramas, y al volver aparece ya en su sitio.
    pub fn esconde(&mut self) { self.toca = None; self.oculto = true; }
    /// Suelta lo de la tarjeta gráfica; se vuelve a crear al pintar.
    pub fn suelta(&mut self) { self.visto = None; self.toca = None; match &mut self.que { Que::Vinilo(x) => { x.pon_portada(None, [0; 3]); x.suelta() } Que::Borrosa(x) => x.pon_portada(None), Que::Barras(x) => x.suelta(), Que::Onda(x) => x.suelta(), Que::Foto(_) => {} Que::Aurora(x) => x.suelta() } }
}
#[derive(Default)]
pub struct Propios { /** en vez de esa aurora, este color liso, o nada (`luces.rs`) */ pub(crate) tapa: Option<(Id, Option<D2D1_COLOR_F>)>, /** lo borroso que no cambia, ya hecho: de qué momento es, la imagen y dónde va */ pub(crate) halos: crate::rapido::Tabla<Id, ((u32, u32, u32), ID2D1Bitmap1, Rect)>, pub ahora: f64, pub cosas: crate::rapido::Tabla<Id, Propio> }

/// Lo que piden de sitio.
pub fn mide(tipo: &str, d: Tam) -> Tam { match tipo { "Vinyl" => { let k = (d.w / 304.0).min(d.h / 214.0); if k.is_finite() { Tam { w: 304.0 * k, h: 214.0 * k } } else { Tam { w: 304.0, h: 214.0 } } } "EqualizerBars" => Tam { w: Barras::TAMANO.0, h: Barras::TAMANO.1 }, _ => Tam::default() } }

fn nada() -> D2D1_COLOR_F { D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 } }
impl Pintor<'_> {
    fn tinta(&self, id: Id, p: &str, r: Rect) -> D2D1_COLOR_F { self.color_de(id, &self.v(id, p), r) }
    fn color_de(&self, id: Id, v: &V, r: Rect) -> D2D1_COLOR_F { unsafe { self.pincel(id, v, r).and_then(|b| b.cast::<ID2D1SolidColorBrush>().ok()).map_or(nada(), |b| { let mut c = b.GetColor(); c.a *= b.GetOpacity(); c }) } }

    pub(crate) fn propio(&self, id: Id, tipo: &str, r: Rect) -> Result<()> {
        let Ok(dc) = self.d.cast::<ID2D1DeviceContext>() else { return Ok(()) }; let mut todos = self.propios.borrow_mut(); let ahora = todos.ahora;
        if let Some((_, c)) = todos.tapa.filter(|t| t.0 == id) { if let Some(c) = c { unsafe { let b = dc.CreateSolidColorBrush(&c, None)?; dc.FillRectangle(&D2D_RECT_F { left: self.zona.x - 1.0, top: self.zona.y - 1.0, right: self.zona.x + self.zona.w + 1.0, bottom: self.zona.y + self.zona.h + 1.0 }, &b); } } return Ok(()); }
        let p = todos.cosas.entry(id).or_insert_with(|| Propio::nuevo(match tipo { "Vinyl" => Que::Vinilo(Box::new(Vinilo::nuevo())), "BlurredCover" => Que::Borrosa(Box::new(PortadaBorrosa::nueva())), "EqualizerBars" => Que::Barras(Barras::nuevas()), _ => Que::Onda(Onda::nueva()) }));
        let caja = D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }; let mueve = self.a.animaciones; let volvia = std::mem::take(&mut p.oculto);
        // la portada, al tamaño que tiene; si aún se está leyendo, se vuelve a pedir cuando llegue
        let portada = |que: &str, visto: &mut Option<V>, falta: &mut bool| -> Option<Option<ID2D1Bitmap>> { let v = self.v(id, que); if visto.as_ref() == Some(&v) && !*falta { return None; } let b = if v.vacio() { None } else { self.imagenes.entera(self.d, &v, id) }; *falta = b.is_none() && !v.vacio(); *visto = Some(v); Some(b) };
        let toca = match &mut p.que {
            Que::Vinilo(x) => {
                if let Some(b) = portada("Cover", &mut p.visto, &mut p.falta) { let c = self.color_de(id, &self.a.recurso(id, "AccentBrush"), r); let k = |v: f32| (v * 255.0).round() as u8; x.pon_portada(b, if c.a > 0.0 { [k(c.r), k(c.g), k(c.b)] } else { [0, 191, 255] }); }
                x.se_mueve(mueve, ahora); let si = self.v(id, "IsSpinning").si(); if si != p.si || volvia { p.si = si; x.gira(si, !volvia, ahora); } x.avanza(ahora); x.pinta(&dc, caja)?; x.avanza(ahora)
            }
            Que::Borrosa(x) => { if let Some(b) = portada("Source", &mut p.visto, &mut p.falta) { x.pon_portada(b); } x.radio = self.num(id, "Radius").unwrap_or(45.0) as _; x.avanza(ahora); x.pinta(&dc, caja)?; x.avanza(ahora) }
            Que::Barras(x) => { let si = self.v(id, "IsAnimating").si() && mueve; if si != p.si || volvia { p.si = si; x.anima(si, ahora); } x.avanza(ahora); x.pinta(&dc, caja, self.tinta(id, "Fill", r))?; x.avanza(ahora) }
            Que::Onda(x) => { let v = self.v(id, "Peaks"); if p.visto.as_ref() != Some(&v) { if let V::Lista(l) = &v { x.pon_picos(&(0..l.cuantos()).map(|i| l.elemento(i).num().unwrap_or(0.0) as f32).collect::<Vec<_>>()); } else { x.pon_picos(&[]); } p.visto = Some(v); } x.progreso(self.num(id, "Progress").unwrap_or(0.0) as f64); x.pinta(&dc, caja, self.tinta(id, "PlayedBrush", r), self.tinta(id, "RestBrush", r))?; None }
            Que::Foto(_) => None,
            Que::Aurora(x) => { x.animada(mueve); x.corre(true, ahora); x.avanza(ahora); x.pinta(&dc, caja)?; x.avanza(ahora) }
        };
        p.toca = toca.map(|t| ahora + if t > 20.0 { crate::anima::compas(ahora, t) } else { t }); Ok(())
    }
}
