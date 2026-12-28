//! El editor de las cajas de texto (TextBox y PasswordBox de WPF).
//! Las posiciones son unidades UTF-16 (como en WPF) y caen siempre en límite de carácter visible.
mod ime;
mod pinta;
mod portapapeles;
mod reglas;

pub use pinta::{Tinta, OPACIDAD_SELECCION};
pub use portapapeles::{Portapapeles, PortapapelesFalso, PortapapelesWindows};
use std::ops::Range;
use windows::core::{Result, BOOL};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::DirectWrite::*;

/// Quien llama da la maqueta de un texto (letra, tamaño y alineación); el salto de línea lo pone el editor.
pub trait Maqueta {
    fn maqueta(&self, texto: &[u16], ancho: f32) -> Result<IDWriteTextLayout>;
}
impl<F: Fn(&[u16], f32) -> Result<IDWriteTextLayout>> Maqueta for F {
    fn maqueta(&self, t: &[u16], ancho: f32) -> Result<IDWriteTextLayout> { self(t, ancho) }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Opciones {
    /// AcceptsReturn
    pub varias_lineas: bool,
    /// TextWrapping = Wrap
    pub ajusta: bool,
    pub solo_lectura: bool,
    /// MaxLength (0 = sin límite), en unidades UTF-16
    pub max: usize,
    /// PasswordBox: se ven ● y no se puede copiar
    pub contrasena: bool,
}

#[derive(PartialEq, Clone, Copy)]
enum Clase { Escribe, Borra, Suprime, Otro }
struct Cambio { pos: usize, quitado: Vec<u16>, puesto: Vec<u16>, antes: (usize, usize), clase: Clase }
struct Linea { ini: usize, fin: usize, arriba: f32, alto: f32 }
const PUNTO: u16 = 0x25CF;
const DESHACER: usize = 100;

pub struct Editor {
    pub(crate) op: Opciones,
    fuente: Box<dyn Maqueta>,
    portapapeles: Box<dyn Portapapeles>,
    u: Vec<u16>,
    s: String,
    version: u64,
    ancla: usize,
    cursor: usize,
    /// El cursor está al final de una línea partida, no al principio de la siguiente.
    al_final: bool,
    x_deseada: Option<f32>,
    hechos: Vec<Cambio>,
    deshechos: Vec<Cambio>,
    agrupa: bool,
    /// Texto que está componiendo el IME, y su cursor.
    comp: Option<(Vec<u16>, usize)>,
    arrastre: Option<(u32, usize)>,
    pendiente_alta: u16,
    // lo calculado: solo se rehace al cambiar texto, ancho o selección
    pub(crate) maqueta: Option<IDWriteTextLayout>,
    cortes: Vec<usize>,
    lineas: Vec<Linea>,
    pub(crate) marcas: Vec<D2D_RECT_F>,
    pub(crate) punto: (f32, f32, f32),
    sucio: bool,
    /// Cuántas veces se ha pedido una maqueta (para comprobar que no se rehace de más).
    pub maquetas: u64,
    caja: (f32, f32),
    pub(crate) desp: (f32, f32),
    pub(crate) origen: (f32, f32),
    pub(crate) escala: f32,
    pub(crate) foco: bool,
    pub(crate) reinicia: bool,
    pub(crate) desde: u64,
    /// Medio periodo del cursor en ms; `None` = el del sistema.
    pub parpadeo: Option<u64>,
}

impl Editor {
    pub fn nuevo(op: Opciones, fuente: Box<dyn Maqueta>, portapapeles: Box<dyn Portapapeles>) -> Editor {
        Editor { op, fuente, portapapeles, u: Vec::new(), s: String::new(), version: 0, ancla: 0, cursor: 0, al_final: false, x_deseada: None,
            hechos: Vec::new(), deshechos: Vec::new(), agrupa: false, comp: None, arrastre: None, pendiente_alta: 0,
            maqueta: None, cortes: vec![0], lineas: Vec::new(), marcas: Vec::new(), punto: (0.0, 0.0, 0.0), sucio: true, maquetas: 0,
            caja: (1e6, 1e6), desp: (0.0, 0.0), origen: (0.0, 0.0), escala: 1.0, foco: false, reinicia: true, desde: 0, parpadeo: None }
    }
    pub fn texto(&self) -> &str { &self.s }
    /// Sube cada vez que cambia el texto.
    pub fn version(&self) -> u64 { self.version }
    pub fn cursor(&self) -> usize { self.cursor }
    pub fn seleccion(&self) -> Range<usize> { self.ancla.min(self.cursor)..self.ancla.max(self.cursor) }
    pub fn desplazamiento(&mut self) -> (f32, f32) { self.actualiza(); self.desp }
    pub fn opciones(&self) -> Opciones { self.op }
    pub fn pon_foco(&mut self, foco: bool) {
        self.foco = foco;
        self.reinicia = true;
        if !foco { self.agrupa = false; self.arrastre = None; }
    }
    /// Cambia el texto desde fuera (como asignar `Text`): cursor al principio y sin deshacer.
    pub fn pon_texto(&mut self, t: &str) {
        if t == self.s { return; }
        self.u = t.encode_utf16().collect();
        self.hechos.clear();
        self.deshechos.clear();
        self.comp = None;
        (self.ancla, self.cursor, self.al_final, self.desp, self.agrupa) = (0, 0, false, (0.0, 0.0), false);
        self.cambiado();
    }
    /// Select(inicio, largo)
    pub fn selecciona(&mut self, inicio: usize, largo: usize) {
        self.actualiza();
        let (a, b) = (self.corte(inicio), self.corte(inicio.saturating_add(largo)));
        self.ve(a, false);
        self.ve(b, true);
    }
    pub fn selecciona_todo(&mut self) { self.ve(0, false); self.ve(self.u.len(), true); }
    pub fn pon_caja(&mut self, ancho: f32, alto: f32) {
        if (ancho, alto) == self.caja { return; }
        let antes = self.caja.0;
        self.caja = (ancho, alto);
        match &self.maqueta {
            Some(m) if antes != ancho => { let _ = unsafe { m.SetMaxWidth(self.ancho()) }; self.mide(); }
            _ => {}
        }
        self.sucio = true;
    }

    // ---- teclado ----

    /// WM_KEYDOWN. `ctrl` sin Alt (AltGr no es Ctrl). Devuelve si la ha usado. Intro llega por `caracter`.
    pub fn tecla(&mut self, vk: u16, ctrl: bool, mayus: bool) -> bool {
        if self.comp.is_some() { return false; }
        self.actualiza();
        let sel = self.seleccion();
        let c = self.cursor;
        match vk {
            0x25 | 0x27 => {
                let der = vk == 0x27;
                let p = if !mayus && !sel.is_empty() {
                    let borde = if der { sel.end } else { sel.start };
                    if !ctrl || (der && self.paradas().contains(&borde)) { borde } else if der { self.palabra_sig(borde) } else { self.palabra_ant(borde) }
                } else {
                    match (ctrl, der) { (false, false) => self.ant(c), (false, true) => self.sig(c), (true, false) => self.palabra_ant(c), (true, true) => self.palabra_sig(c) }
                };
                self.ve(p, mayus);
            }
            0x26 | 0x28 | 0x21 | 0x22 => {
                if !self.op.varias_lineas && !self.op.ajusta { return false; }
                let salto = if vk < 0x25 { self.lineas.first().map_or(1, |l| (self.caja.1 / l.alto).floor().max(1.0) as isize) } else { 1 };
                self.vertical(if vk == 0x26 || vk == 0x21 { -salto } else { salto }, mayus);
            }
            0x24 | 0x23 => {
                let fin = vk == 0x23;
                if ctrl { self.ve(if fin { self.u.len() } else { 0 }, mayus); }
                else {
                    let n = self.linea_de(c, self.al_final);
                    let (p, parte) = self.lineas.get(n).map_or((c, false), |l| if fin { (l.fin, self.lineas.get(n + 1).is_some_and(|s| s.ini == l.fin)) } else { (l.ini, false) });
                    self.ve(p, mayus);
                    self.al_final = parte;
                    self.sucio = true;
                }
            }
            8 => {
                if self.op.solo_lectura { return true; }
                let (r, clase) = if !sel.is_empty() { (sel, Clase::Otro) } else if ctrl { (self.palabra_ant(c)..c, Clase::Otro) } else { (self.ant(c)..c, Clase::Borra) };
                self.cambia(r, &[], clase);
            }
            0x2E => {
                if mayus && !sel.is_empty() { self.corta(); return true; }
                if self.op.solo_lectura { return true; }
                let (r, clase) = if !sel.is_empty() { (sel, Clase::Otro) } else if ctrl { (c..self.palabra_sig(c), Clase::Otro) } else { (c..self.sig(c), Clase::Suprime) };
                self.cambia(r, &[], clase);
            }
            0x2D if ctrl => self.copia(),
            0x2D if mayus => self.pega(),
            0x41 if ctrl => self.selecciona_todo(),
            0x43 if ctrl => self.copia(),
            0x58 if ctrl => self.corta(),
            0x56 if ctrl => self.pega(),
            0x5A if ctrl && !mayus => self.deshaz(),
            0x59 if ctrl => self.rehaz(),
            _ => return false,
        }
        true
    }

    /// WM_CHAR ya en `char`. Los de control se ignoran, salvo Intro con AcceptsReturn.
    pub fn caracter(&mut self, c: char) -> bool {
        if self.op.solo_lectura || self.comp.is_some() { return false; }
        let mut b = [0u16; 2];
        let t: &[u16] = if c == '\r' { if !self.op.varias_lineas { return false; } &[13, 10] } else if c.is_control() { return false } else { c.encode_utf16(&mut b) };
        self.actualiza();
        self.cambia(self.seleccion(), t, if c == '\r' { Clase::Otro } else { Clase::Escribe });
        true
    }
    /// WM_CHAR tal cual: junta las dos mitades de una pareja sustituta.
    pub fn caracter_utf16(&mut self, c: u16) -> bool {
        if (0xD800..0xDC00).contains(&c) { self.pendiente_alta = c; return true; }
        let alta = std::mem::take(&mut self.pendiente_alta);
        let v = if (0xDC00..0xE000).contains(&c) { char::decode_utf16([alta, c]).next() } else { char::decode_utf16([c]).next() };
        match v { Some(Ok(c)) => self.caracter(c), _ => false }
    }

    pub fn copia(&mut self) {
        let r = self.seleccion();
        if !r.is_empty() && !self.op.contrasena { self.portapapeles.pon(&String::from_utf16_lossy(&self.u[r])); }
    }
    pub fn corta(&mut self) {
        if self.op.contrasena { return; }
        self.copia();
        if !self.op.solo_lectura { self.cambia(self.seleccion(), &[], Clase::Otro); }
    }
    pub fn pega(&mut self) {
        if self.op.solo_lectura { return; }
        let Some(mut t) = self.portapapeles.lee() else { return };
        // sin AcceptsReturn, WPF pega solo la primera línea
        if !self.op.varias_lineas { if let Some(i) = t.find(['\r', '\n']) { t.truncate(i); } }
        if t.is_empty() { return; }
        self.actualiza();
        let u: Vec<u16> = t.encode_utf16().collect();
        self.cambia(self.seleccion(), &u, Clase::Otro);
    }
    pub fn deshaz(&mut self) {
        if self.op.solo_lectura { return; }
        let Some(c) = self.hechos.pop() else { return };
        self.u.splice(c.pos..c.pos + c.puesto.len(), c.quitado.iter().copied());
        (self.ancla, self.cursor) = c.antes;
        self.deshechos.push(c);
        self.tras_historia();
    }
    pub fn rehaz(&mut self) {
        if self.op.solo_lectura { return; }
        let Some(c) = self.deshechos.pop() else { return };
        self.u.splice(c.pos..c.pos + c.quitado.len(), c.puesto.iter().copied());
        self.cursor = c.pos + c.puesto.len();
        self.ancla = self.cursor;
        self.hechos.push(c);
        self.tras_historia();
    }
    fn tras_historia(&mut self) {
        (self.agrupa, self.al_final, self.x_deseada) = (false, false, None);
        self.cambiado();
    }

    // ---- ratón (coordenadas relativas al hueco TextBoxView) ----

    /// `clics`: 1, 2 (palabra) o 3 (párrafo).
    pub fn raton_abajo(&mut self, x: f32, y: f32, clics: u32, mayus: bool) {
        if self.comp.is_some() { return; }
        self.actualiza();
        let (p, final_) = self.en(x, y);
        match clics {
            0 | 1 => { self.ve(p, mayus); self.al_final = final_; self.sucio = true; self.arrastre = Some((1, self.ancla)); }
            n => {
                let r = self.trozo(p, n);
                self.ve(r.start, false);
                self.ve(r.end, true);
                self.arrastre = Some((n, p));
            }
        }
    }
    pub fn raton_mueve(&mut self, x: f32, y: f32) {
        let Some((n, origen)) = self.arrastre else { return };
        self.actualiza();
        let (p, final_) = self.en(x, y);
        let (a, b) = if n < 2 { (origen, p) } else {
            let (de, a) = (self.trozo(origen, n), self.trozo(p, n));
            if p < de.start { (de.end, a.start) } else { (de.start, a.end.max(de.end)) }
        };
        if (a, b) == (self.ancla, self.cursor) { return; }
        self.ve(a, false);
        self.ve(b, true);
        self.al_final = final_ && n < 2;
    }
    pub fn raton_arriba(&mut self) { self.arrastre = None; }
    pub fn arrastrando(&self) -> bool { self.arrastre.is_some() }

    // ---- IME ----

    /// Texto en composición (subrayado, sin entrar aún en `texto()`); la selección se borra al empezar.
    pub fn compone(&mut self, t: &[u16], cursor: usize) {
        if !self.seleccion().is_empty() { self.cambia(self.seleccion(), &[], Clase::Otro); }
        self.comp = Some((t.to_vec(), cursor.min(t.len())));
        (self.maqueta, self.sucio, self.reinicia) = (None, true, true);
    }
    pub fn confirma(&mut self, t: &[u16]) {
        self.comp = None;
        self.maqueta = None;
        self.actualiza();
        if !t.is_empty() && !self.op.solo_lectura { self.cambia(self.seleccion(), t, Clase::Escribe); }
        self.sucio = true;
    }
    pub fn fin_composicion(&mut self) {
        if self.comp.take().is_some() { (self.maqueta, self.sucio) = (None, true); }
    }
    /// Dónde está el cursor en píxeles de la ventana (x, y, alto), según la última pintada.
    pub fn cursor_en_ventana(&mut self) -> (i32, i32, i32) {
        self.actualiza();
        let k = self.escala;
        (((self.origen.0 + 2.0 - self.desp.0 + self.punto.0) * k) as i32, ((self.origen.1 - self.desp.1 + self.punto.1) * k) as i32, (self.punto.2 * k).ceil() as i32)
    }

    // ---- por dentro ----

    fn cambiado(&mut self) {
        self.s = String::from_utf16_lossy(&self.u);
        self.version += 1;
        (self.maqueta, self.sucio, self.reinicia) = (None, true, true);
    }
    /// Sustituye `r` por `t` (recortado a MaxLength) y lo apunta para deshacer.
    fn cambia(&mut self, r: Range<usize>, t: &[u16], clase: Clase) {
        let mut n = t.len();
        if self.op.max > 0 {
            let libre = self.op.max.saturating_sub(self.u.len() - r.len());
            if n > libre {
                let mut v = Vec::new();
                reglas::cortes(t, &mut v);
                n = v.into_iter().take_while(|&i| i <= libre).last().unwrap_or(0);
                if n == 0 { return; }
            }
        }
        let t = &t[..n];
        if r.is_empty() && t.is_empty() { return; }
        let antes = (self.ancla, self.cursor);
        let quitado: Vec<u16> = self.u.splice(r.clone(), t.iter().copied()).collect();
        self.deshechos.clear();
        let junta = self.agrupa && self.hechos.last_mut().is_some_and(|u| {
            if u.clase != clase { return false; }
            match clase {
                Clase::Escribe if quitado.is_empty() && r.start == u.pos + u.puesto.len() => u.puesto.extend_from_slice(t),
                Clase::Borra if r.end == u.pos => { u.pos = r.start; u.quitado.splice(0..0, quitado.iter().copied()); }
                Clase::Suprime if r.start == u.pos => u.quitado.extend_from_slice(&quitado),
                _ => return false,
            }
            true
        });
        if !junta {
            self.hechos.push(Cambio { pos: r.start, quitado, puesto: t.to_vec(), antes, clase });
            if self.hechos.len() > DESHACER { self.hechos.remove(0); }
        }
        self.cursor = r.start + n;
        self.ancla = self.cursor;
        (self.agrupa, self.al_final, self.x_deseada) = (true, false, None);
        self.cambiado();
    }

    /// Mueve el cursor; con `sel`, sin soltar el ancla.
    fn ve(&mut self, p: usize, sel: bool) {
        self.cursor = p.min(self.u.len());
        if !sel { self.ancla = self.cursor; }
        (self.agrupa, self.al_final, self.x_deseada, self.sucio, self.reinicia) = (false, false, None, true, true);
    }

    fn corte(&self, p: usize) -> usize { match self.cortes.binary_search(&p) { Ok(_) => p, Err(i) => self.cortes[i.saturating_sub(1)] } }
    fn ant(&self, p: usize) -> usize { let i = self.cortes.partition_point(|&c| c < p); self.cortes[i.saturating_sub(1)] }
    fn sig(&self, p: usize) -> usize { self.cortes.get(self.cortes.partition_point(|&c| c <= p)).copied().unwrap_or(self.u.len()) }
    /// En una contraseña no hay palabras (no se deben notar).
    fn paradas(&self) -> Vec<usize> { if self.op.contrasena { vec![0, self.u.len()] } else { reglas::palabras(&self.u, &self.cortes) } }
    fn palabra_ant(&self, p: usize) -> usize { self.paradas().into_iter().rev().find(|&i| i < p).unwrap_or(0) }
    fn palabra_sig(&self, p: usize) -> usize { self.paradas().into_iter().find(|&i| i > p).unwrap_or(self.u.len()) }
    /// Lo que coge un clic múltiple en `p`: la palabra (2) o el párrafo (3).
    fn trozo(&self, p: usize, clics: u32) -> Range<usize> {
        let v = if clics == 2 { self.paradas() } else {
            let mut v = vec![0];
            v.extend(self.u.iter().enumerate().filter(|(i, &c)| c == 10 && i + 1 < self.u.len()).map(|(i, _)| i + 1));
            v.push(self.u.len());
            v
        };
        let i = v.partition_point(|&i| i <= p).min(v.len() - 1).max(1);
        let ini = v[i - 1];
        let mut fin = v.get(i).copied().unwrap_or(ini);
        // el párrafo, sin su salto de línea
        if clics > 2 { while fin > ini && matches!(self.u[fin - 1], 10 | 13) { fin -= 1; } }
        ini..fin
    }

    /// Índice en el texto -> índice en lo que se ve.
    fn a_visto(&self, p: usize) -> usize { if self.op.contrasena { self.cortes.partition_point(|&c| c < p) } else { p } }
    fn de_visto(&self, p: usize) -> usize { if self.op.contrasena { self.cortes[p.min(self.cortes.len() - 1)] } else { self.corte(p) } }
    fn ancho(&self) -> f32 { (self.caja.0 - 4.0).max(0.0).min(1e6) }

    /// Rehace solo lo que haya quedado viejo.
    pub(crate) fn actualiza(&mut self) {
        if self.maqueta.is_none() {
            reglas::cortes(&self.u, &mut self.cortes);
            let mut visto = std::borrow::Cow::Borrowed(&self.u[..]);
            if self.op.contrasena { visto = vec![PUNTO; self.cortes.len() - 1].into(); }
            else if let Some((t, _)) = &self.comp { let v = visto.to_mut(); v.splice(self.cursor..self.cursor, t.iter().copied()); }
            self.maquetas += 1;
            let Ok(m) = self.fuente.maqueta(&visto, self.ancho()) else { return };
            unsafe {
                let _ = m.SetWordWrapping(if self.op.ajusta { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
                if let Some((t, _)) = &self.comp { let _ = m.SetUnderline(true, DWRITE_TEXT_RANGE { startPosition: self.cursor as u32, length: t.len() as u32 }); }
            }
            // en escrituras complejas, además, manda lo que DirectWrite considere un solo grupo
            if !self.op.contrasena && self.comp.is_none() && self.u.iter().any(|&c| c >= 0x900) { grupos(&m, &self.u, &mut self.cortes); }
            self.maqueta = Some(m);
            self.mide();
            (self.ancla, self.cursor) = (self.corte(self.ancla.min(self.u.len())), self.corte(self.cursor.min(self.u.len())));
            self.sucio = true;
        }
        if std::mem::take(&mut self.sucio) { self.coloca(); }
    }

    fn mide(&mut self) {
        self.lineas.clear();
        let Some(m) = &self.maqueta else { return };
        let mut n = 0;
        let _ = unsafe { m.GetLineMetrics(None, &mut n) };
        let mut v = vec![DWRITE_LINE_METRICS::default(); n as usize];
        if unsafe { m.GetLineMetrics(Some(&mut v), &mut n) }.is_err() { return; }
        let (mut i, mut y) = (0, 0.0);
        for l in v {
            let (ini, fin) = (i, i + (l.length - l.newlineLength) as usize);
            self.lineas.push(Linea { ini: self.de_visto(ini), fin: self.de_visto(fin), arriba: y, alto: l.height });
            i += l.length as usize;
            y += l.height;
        }
    }

    /// Cursor, rectángulos de la selección y desplazamiento.
    fn coloca(&mut self) {
        let Some(m) = self.maqueta.clone() else { return };
        let mut p = self.a_visto(self.cursor) + self.comp.as_ref().map_or(0, |c| c.1);
        let detras = self.al_final && p > 0;
        if detras { p = self.a_visto(self.ant(self.cursor)); }
        let (mut x, mut y, mut h) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        if unsafe { m.HitTestTextPosition(p as u32, detras, &mut x, &mut y, &mut h) }.is_err() { return; }
        self.punto = (x, y, h.height);

        self.marcas.clear();
        let r = self.seleccion();
        if !r.is_empty() {
            let (a, b) = (self.a_visto(r.start), self.a_visto(r.end));
            let mut n = 0;
            let _ = unsafe { m.HitTestTextRange(a as u32, (b - a) as u32, 0.0, 0.0, None, &mut n) };
            let mut v = vec![DWRITE_HIT_TEST_METRICS::default(); n as usize];
            if unsafe { m.HitTestTextRange(a as u32, (b - a) as u32, 0.0, 0.0, Some(&mut v), &mut n) }.is_ok() {
                // un salto de línea seleccionado se ve como un hueco estrecho
                self.marcas.extend(v.iter().take(n as usize).map(|h| D2D_RECT_F { left: h.left, top: h.top, right: h.left + h.width.max(4.0), bottom: h.top + h.height }));
            }
        }

        let mut t = DWRITE_TEXT_METRICS::default();
        if unsafe { m.GetMetrics(&mut t) }.is_err() { return; }
        let sigue = |d: f32, p: f32, tam: f32, vista: f32, total: f32| {
            let d = if p < d { p } else if p + tam > d + vista { p + tam - vista } else { d };
            d.min((total - vista).max(0.0)).max(0.0)
        };
        let derecha = (t.left + t.widthIncludingTrailingWhitespace).max(x) + 1.0;
        self.desp = (sigue(self.desp.0, x, 1.0, self.ancho(), derecha), sigue(self.desp.1, y, h.height, self.caja.1, t.height));
    }

    /// Posición bajo un punto del hueco, y si es el final de una línea partida.
    fn en(&mut self, x: f32, y: f32) -> (usize, bool) {
        let Some(m) = &self.maqueta else { return (0, false) };
        let (mut detras, mut dentro, mut h) = (BOOL::default(), BOOL::default(), DWRITE_HIT_TEST_METRICS::default());
        if unsafe { m.HitTestPoint(x - 2.0 + self.desp.0, y + self.desp.1, &mut detras, &mut dentro, &mut h) }.is_err() { return (0, false); }
        let visto = h.textPosition as usize + if detras.as_bool() { h.length as usize } else { 0 };
        let mut p = self.de_visto(visto);
        // si cae a media pareja o medio grupo, al final del grupo
        if !self.op.contrasena && p < visto { p = self.sig(p); }
        // nunca entre el final de línea y su salto
        if p > 0 && p < self.u.len() && self.u[p - 1] == 10 && detras.as_bool() && self.u[h.textPosition as usize] == 13 { p = self.ant(p); }
        let final_ = detras.as_bool() && self.lineas.windows(2).any(|l| l[0].fin == p && l[1].ini == p);
        (p, final_)
    }

    fn linea_de(&self, p: usize, al_final: bool) -> usize {
        let n = self.lineas.partition_point(|l| l.ini <= p).saturating_sub(1);
        if al_final && n > 0 && self.lineas[n].ini == p { n - 1 } else { n }
    }

    fn vertical(&mut self, cuanto: isize, sel: bool) {
        let n = self.linea_de(self.cursor, self.al_final) as isize;
        let destino = (n + cuanto).clamp(0, self.lineas.len() as isize - 1);
        if destino == n { return; }
        let x = self.x_deseada.unwrap_or(self.punto.0);
        let l = &self.lineas[destino as usize];
        let (px, py) = (x + 2.0 - self.desp.0, l.arriba + l.alto / 2.0 - self.desp.1);
        let (p, final_) = self.en(px, py);
        self.ve(p, sel);
        (self.al_final, self.x_deseada) = (final_, Some(x));
    }
}

/// Quita los límites que caen dentro de un grupo de DirectWrite (de U+0900 en adelante; las ligaduras latinas no cuentan).
fn grupos(m: &IDWriteTextLayout, u: &[u16], cortes: &mut Vec<usize>) {
    let mut n = 0;
    let _ = unsafe { m.GetClusterMetrics(None, &mut n) };
    let mut v = vec![DWRITE_CLUSTER_METRICS::default(); n as usize];
    if unsafe { m.GetClusterMetrics(Some(&mut v), &mut n) }.is_err() { return; }
    let mut i = 0;
    let limites: Vec<usize> = v.iter().map(|c| { i += c.length as usize; i }).collect();
    cortes.retain(|&c| c == 0 || c >= u.len() || u[c] < 0x900 || limites.binary_search(&c).is_ok());
}
