use crate::Editor;
use windows::Win32::Graphics::Direct2D::{Common::D2D_RECT_F, *};
use windows::Win32::UI::WindowsAndMessaging::GetCaretBlinkTime;
use windows_numerics::Vector2;

/// Los pinceles de la caja (Foreground, CaretBrush y SelectionBrush).
pub struct Tinta<'a> { pub texto: &'a ID2D1Brush, pub cursor: &'a ID2D1Brush, pub seleccion: &'a ID2D1Brush }
/// SelectionOpacity de WPF; la selección va por encima del texto.
pub const OPACIDAD_SELECCION: f32 = 0.4;

impl Editor {
    /// Pinta en el hueco `TextBoxView` (x, y, ancho, alto en DIP): el texto empieza 2 px a la derecha.
    pub fn pinta(&mut self, d: &ID2D1RenderTarget, hueco: (f32, f32, f32, f32), tinta: &Tinta, ahora_ms: u64) {
        let (x, y, w, h) = hueco;
        self.pon_caja(w, h);
        let (mut px, mut py) = (96.0, 96.0);
        unsafe { d.GetDpi(&mut px, &mut py) };
        (self.origen, self.escala) = ((x, y), px / 96.0);
        self.actualiza();
        let visible = self.cursor_visible(ahora_ms);
        let Some(m) = self.maqueta.as_ref() else { return };
        let (ox, oy) = (x + 2.0 - self.desp.0, y - self.desp.1);
        unsafe {
            // 1 px de más a cada lado para que el cursor no se corte en los extremos
            d.PushAxisAlignedClip(&D2D_RECT_F { left: x + 1.0, top: y, right: x + w - 1.0, bottom: y + h }, D2D1_ANTIALIAS_MODE_ALIASED);
            d.DrawTextLayout(Vector2 { X: ox, Y: oy }, m, tinta.texto, D2D1_DRAW_TEXT_OPTIONS_NONE);
            if self.foco && !self.marcas.is_empty() {
                let antes = tinta.seleccion.GetOpacity();
                tinta.seleccion.SetOpacity(antes * OPACIDAD_SELECCION);
                for r in &self.marcas { d.FillRectangle(&D2D_RECT_F { left: ox + r.left, top: oy + r.top, right: ox + r.right, bottom: oy + r.bottom }, tinta.seleccion); }
                tinta.seleccion.SetOpacity(antes);
            }
            if visible {
                // en píxel entero, para que sea una raya nítida de 1 px
                let k = self.escala;
                let cx = ((ox + self.punto.0) * k).floor() / k;
                d.FillRectangle(&D2D_RECT_F { left: cx, top: oy + self.punto.1, right: cx + 1.0, bottom: oy + self.punto.1 + self.punto.2 }, tinta.cursor);
            }
            d.PopAxisAlignedClip();
        }
    }

    fn hay_cursor(&self) -> bool { self.foco && !self.op.solo_lectura && self.seleccion().is_empty() }
    fn medio_periodo(&self) -> u64 { match self.parpadeo { Some(p) => p, None => match unsafe { GetCaretBlinkTime() } { u32::MAX => 0, n => n as u64 } } }
    fn cursor_visible(&mut self, ahora: u64) -> bool {
        if std::mem::take(&mut self.reinicia) { self.desde = ahora; }
        let p = self.medio_periodo();
        self.hay_cursor() && (p == 0 || (ahora.saturating_sub(self.desde) / p) % 2 == 0)
    }
    /// Cuándo hay que volver a pintar por el parpadeo (ms, en el mismo reloj); `None` si no parpadea.
    pub fn proximo_parpadeo(&mut self, ahora_ms: u64) -> Option<u64> {
        if std::mem::take(&mut self.reinicia) { self.desde = ahora_ms; }
        let p = self.medio_periodo();
        (p > 0 && self.hay_cursor()).then(|| self.desde + (ahora_ms.saturating_sub(self.desde) / p + 1) * p)
    }
}
