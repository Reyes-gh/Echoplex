//! Números al azar: el de siempre y el de .NET con semilla, que hace falta para que «Redescubre» enseñe hoy los mismos discos en
//! las dos versiones.

use std::hash::{BuildHasher, Hasher, RandomState};

/// Para barajar (no para nada de seguridad).
pub struct Azar(u64);

impl Default for Azar {
    fn default() -> Self {
        Self::nuevo()
    }
}

impl Azar {
    pub fn nuevo() -> Self {
        Self(RandomState::new().build_hasher().finish())
    }

    pub fn con_semilla(s: u64) -> Self {
        Self(s)
    }

    /// splitmix64.
    pub fn siguiente(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ z >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ z >> 31
    }

    /// Pone `cuantas` elegidas al azar al principio de `v`, en orden aleatorio, y quita las demás.
    pub fn elegir<T>(&mut self, v: &mut Vec<T>, cuantas: usize) {
        let n = v.len();
        for i in 0..cuantas.min(n) {
            v.swap(i, i + (self.siguiente() % (n - i) as u64) as usize);
        }
        v.truncate(cuantas);
    }
}

/// `new Random(semilla)` de .NET, para `Next()`.
pub struct AzarNet {
    v: [i32; 56],
    a: usize,
    b: usize,
}

impl AzarNet {
    pub fn nuevo(semilla: i32) -> Self {
        let mut v = [0i32; 56];
        let mut mj = 161_803_398 - if semilla == i32::MIN { i32::MAX } else { semilla.abs() };
        v[55] = mj;
        let mut mk = 1i32;
        let mut ii = 0;
        for _ in 1..55 {
            ii = if ii + 21 >= 55 { ii + 21 - 55 } else { ii + 21 };
            v[ii] = mk;
            mk = mj.wrapping_sub(mk);
            if mk < 0 {
                mk = mk.wrapping_add(i32::MAX);
            }
            mj = v[ii];
        }
        for _ in 1..5 {
            for i in 1..56 {
                let n = if i + 30 >= 55 { i + 30 - 55 } else { i + 30 };
                v[i] = v[i].wrapping_sub(v[1 + n]);
                if v[i] < 0 {
                    v[i] = v[i].wrapping_add(i32::MAX);
                }
            }
        }
        Self { v, a: 0, b: 21 }
    }

    pub fn siguiente(&mut self) -> i32 {
        let avanza = |x: usize| if x + 1 >= 56 { 1 } else { x + 1 };
        (self.a, self.b) = (avanza(self.a), avanza(self.b));
        let mut r = self.v[self.a].wrapping_sub(self.v[self.b]);
        if r == i32::MAX {
            r -= 1;
        }
        if r < 0 {
            r = r.wrapping_add(i32::MAX);
        }
        self.v[self.a] = r;
        r
    }
}
