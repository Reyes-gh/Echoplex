//! Las luces de detrás del contenido (la aurora) se mueven todo el rato, y encima está casi toda la ventana. Repintarla entera en
//! cada paso es casi todo el gasto con el programa quieto. Aquí se guarda ya pintada: una vez sin luces y otra por cada luz, con su
//! color liso en toda la zona. Como todo lo de encima se mezcla en proporción, combinar esas imágenes con la forma de cada luz da
//! lo mismo que pintarlo todo otra vez (también con las letras en ClearType, que mezclan cada canal por su cuenta).
use crate::{arbol::Id, medir::Rect, pintar::Pintor, propios::Que};
use windows::{core::*, Win32::Graphics::{Direct2D::{Common::*, *}, Dxgi::Common::*}};

/// Pasos seguidos sin cambios grandes antes de guardarla.
pub const ESPERA: u32 = 3;
/// Cuánto de la zona puede estar cambiando sin que deje de valer la pena.
const MUCHO: f32 = 0.15;
/// Lo que lleva este tiempo sin cambiar vuelve a las imágenes (ms).
const POSADO: f64 = 700.0;

pub struct Luces {
    pub id: Id,
    /// La zona, en unidades y ajustada a píxeles.
    pub zona: Rect,
    mapas: Vec<ID2D1Bitmap1>,
    colores: Vec<Option<D2D1_COLOR_F>>,
    pinceles: Vec<ID2D1BitmapBrush1>,
    /// Lo que ha cambiado desde que se guardó, y cuándo por última vez: se pinta encima como siempre.
    pub sucios: Vec<(Rect, f64)>,
    horneado: f64,
}

pub fn area(r: &Rect) -> f32 { r.w * r.h }
/// Junta los que se pisan o casi; como mucho deja cinco.
pub fn junta(v: &mut Vec<Rect>) {
    v.retain(|r| !r.vacio());
    loop {
        let mut mejor: Option<(usize, usize, f32)> = None;
        for i in 0..v.len() {
            for j in i + 1..v.len() {
                let (u, s) = (area(&v[i].une(v[j])), area(&v[i]) + area(&v[j]));
                if mejor.is_none_or(|m| u - s < m.2) { mejor = Some((i, j, u - s)); }
            }
        }
        let Some((i, j, sobra)) = mejor else { return };
        // cada uno cuesta un repaso del árbol: unos 40.000 puntos de más salen a cuenta
        if sobra > 40_000.0 && v.len() <= 5 { return; }
        let b = v.swap_remove(j);
        v[i] = v[i].une(b);
    }
}

impl Luces {
    pub fn nuevas(dc: &ID2D1DeviceContext, id: Id, zona: Rect, escala: f32, colores: Vec<D2D1_COLOR_F>) -> Result<Luces> { unsafe {
        // desde la esquina de la ventana: con otro origen, el redondeo de las letras cae a veces en el píxel de al lado
        let tam = D2D_SIZE_U { width: ((zona.x + zona.w) * escala).round() as u32, height: ((zona.y + zona.h) * escala).round() as u32 };
        let dpi = 96.0 * escala;
        let bp = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: dpi, dpiY: dpi, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET, ..Default::default() };
        let colores: Vec<_> = std::iter::once(None).chain(colores.into_iter().map(Some)).collect();
        let mapas = colores.iter().map(|_| dc.CreateBitmap(tam, None, 0, &bp)).collect::<Result<Vec<_>>>()?;
        let pp = D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR };
        let pinceles = mapas[1..].iter().map(|m| dc.CreateBitmapBrush(m, Some(&pp), None)).collect::<Result<Vec<_>>>()?;
        Ok(Luces { id, zona, mapas, colores, pinceles, sucios: vec![], horneado: 0.0 })
    } }

    /// Pinta esas partes en todas las imágenes. `p` es para la ventana; el destino queda como estaba.
    pub fn hornea(&mut self, dc: &ID2D1DeviceContext, p: &Pintor, raiz: Id, partes: &[Rect], ahora: f64) -> Result<()> { unsafe {
        let antes = dc.GetTarget()?;
        let mut sale = Ok(());
        for (m, c) in self.mapas.iter().zip(&self.colores) {
            p.propios.borrow_mut().tapa = Some((self.id, *c));
            dc.SetTarget(m);
            dc.BeginDraw();
            for r in partes {
                dc.PushAxisAlignedClip(&caja(r), D2D1_ANTIALIAS_MODE_ALIASED);
                dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
                let x = Pintor { zona: *r, ..*p }.pinta(raiz);
                dc.PopAxisAlignedClip();
                sale = sale.and(x);
            }
            sale = sale.and(dc.EndDraw(None, None));
        }
        p.propios.borrow_mut().tapa = None;
        dc.SetTarget(&antes);
        self.horneado = ahora;
        sale
    } }

    /// Apunta lo que cambia. `false`: es demasiado, ya no compensa.
    pub fn ensucia(&mut self, r: Rect, ahora: f64) -> bool {
        let r = r.corta(self.zona);
        if r.vacio() { return true; }
        match self.sucios.iter_mut().find(|s| { let u = s.0.une(r); area(&u) <= area(&s.0) + area(&r) + 4_000.0 }) {
            Some(s) => *s = (s.0.une(r), ahora),
            None => self.sucios.push((r, ahora)),
        }
        self.sucios.len() <= 8 && self.sucios.iter().map(|s| area(&s.0)).sum::<f32>() < area(&self.zona) * MUCHO
    }
    /// Lo que ya se ha quedado quieto, para volver a guardarlo; de vez en cuando, que cuesta varias pasadas.
    pub fn posados(&mut self, ahora: f64) -> Vec<Rect> {
        if ahora - self.horneado < 1500.0 { return vec![]; }
        let (fuera, quedan) = std::mem::take(&mut self.sucios).into_iter().partition(|s: &(Rect, f64)| ahora - s.1 > POSADO);
        self.sucios = quedan;
        fuera.into_iter().map(|s: (Rect, f64)| s.0).collect()
    }

    /// La zona entera, con las luces donde toquen ahora.
    pub fn pinta(&self, dc: &ID2D1DeviceContext, p: &Pintor, sitio: Rect, mueve: bool) -> Result<()> { unsafe {
        let mut todos = p.propios.borrow_mut();
        let ahora = todos.ahora;
        let Some(x) = todos.cosas.get_mut(&self.id) else { return Ok(()) };
        let Que::Aurora(a) = &mut x.que else { return Ok(()) };
        dc.PushAxisAlignedClip(&caja(&self.zona), D2D1_ANTIALIAS_MODE_ALIASED);
        dc.DrawBitmap(&self.mapas[0], None, 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
        a.animada(mueve);
        a.corre(true, ahora);
        a.avanza(ahora);
        let r = a.pinta_con(dc, caja(&sitio), Some((&self.pinceles, 0.0, 0.0)));
        x.toca = a.avanza(ahora).map(|t| ahora + if t > 20.0 { crate::anima::adorno(ahora, t) } else { t });
        dc.PopAxisAlignedClip();
        r
    } }
}
fn caja(r: &Rect) -> D2D_RECT_F { D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h } }
