//! Tablas rápidas para lo que se consulta miles de veces por fotograma.
use crate::{arbol::Id, medir::Caja};
use std::hash::{BuildHasherDefault, Hasher};

/// Mezcla sencilla (la de Firefox y rustc): aquí las claves no vienen de fuera, no hace falta más.
#[derive(Default, Clone, Copy)]
pub struct Mezcla(u64);
impl Hasher for Mezcla {
    fn finish(&self) -> u64 { self.0 ^ (self.0 >> 32) }
    fn write(&mut self, b: &[u8]) { let mut c = b.chunks_exact(8); for x in &mut c { self.write_u64(u64::from_le_bytes(x.try_into().unwrap())); } let r = c.remainder(); if !r.is_empty() { let mut x = [0; 8]; x[..r.len()].copy_from_slice(r); self.write_u64(u64::from_le_bytes(x)); } }
    fn write_u64(&mut self, v: u64) { self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95); }
    fn write_u8(&mut self, v: u8) { self.write_u64(v as u64); }
    fn write_u16(&mut self, v: u16) { self.write_u64(v as u64); }
    fn write_u32(&mut self, v: u32) { self.write_u64(v as u64); }
    fn write_usize(&mut self, v: usize) { self.write_u64(v as u64); }
}
pub type Tabla<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Mezcla>>;

/// Dónde está cada elemento, por su número: sin hash.
#[derive(Default)]
pub struct Cajas(Vec<Option<Caja>>);
impl Cajas {
    pub fn get(&self, id: &Id) -> Option<&Caja> { self.0.get(id.0 as usize)?.as_ref() }
    pub fn get_mut(&mut self, id: &Id) -> Option<&mut Caja> { self.0.get_mut(id.0 as usize)?.as_mut() }
    pub fn pon(&mut self, id: Id) -> &mut Caja { let i = id.0 as usize; if i >= self.0.len() { self.0.resize(i + 64, None); } self.0[i].get_or_insert_with(Caja::default) }
    pub fn remove(&mut self, id: &Id) { if let Some(c) = self.0.get_mut(id.0 as usize) { *c = None; } }
}
impl std::ops::Index<&Id> for Cajas { type Output = Caja; fn index(&self, id: &Id) -> &Caja { self.get(id).expect("sin colocar") } }
