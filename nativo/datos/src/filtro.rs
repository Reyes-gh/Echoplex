//! El filtro de las páginas: cada palabra escrita tiene que estar en alguno de los textos, sin mirar mayúsculas ni acentos. Los
//! que tienen letras que no son un signo encima de una latina («ß», cirílico, japonés…) se comparan letra a letra con las
//! equivalencias de Unicode, sacadas de lo que hace C# (ICU).

use crate::tablas::{LETRA_IGUAL, LETRA_NADA, LETRA_OTRA, LETRA_VARIAS};
use crate::texto::{descomponer, en_clase, en_tramos, es_marca, minuscula, sencillo};

struct Termino {
    sencillo: String,
    letras: Vec<(char, bool)>,
}

pub struct Filtro(Vec<Termino>);

/// Las letras que cuentan, cada una con si ahí empieza una del texto: «ß» vale por «ss», pero no se encuentra media.
fn letras(s: &str) -> Vec<(char, bool)> {
    let mut v = Vec::with_capacity(s.len());
    for c in s.chars() {
        if en_clase(&LETRA_NADA, c) {
            continue;
        }
        if let Some((_, varias)) = u16::try_from(c as u32).ok().and_then(|u| LETRA_VARIAS.binary_search_by_key(&u, |t| t.0).ok()).and_then(|i| LETRA_VARIAS.get(i)) {
            v.extend(varias.chars().enumerate().map(|(i, x)| (x, i == 0)));
        } else if en_clase(&LETRA_IGUAL, c) {
            v.push((c, true));
        } else {
            let otra = en_tramos(&LETRA_OTRA, c);
            if otra != c {
                v.push((otra, true));
            } else if c.is_ascii() {
                v.push((c.to_ascii_lowercase(), true));
            } else {
                let mut b = [0; 4];
                let d = descomponer(c.encode_utf8(&mut b));
                v.extend(d.chars().filter(|x| !es_marca(*x)).map(minuscula).enumerate().map(|(i, x)| (x, i == 0)));
            }
        }
    }
    v
}

fn contiene_ascii(s: &str, t: &str) -> bool {
    let (s, t) = (s.as_bytes(), t.as_bytes());
    let Some((&p, resto)) = t.split_first() else { return true };
    let Some(ultimo) = s.len().checked_sub(t.len()) else { return false };
    (0..=ultimo).any(|i| s[i].to_ascii_lowercase() == p && s[i + 1..i + t.len()].iter().zip(resto).all(|(a, b)| a.to_ascii_lowercase() == *b))
}

impl Termino {
    fn esta(&self, texto: &str) -> bool {
        if texto.is_empty() {
            return false;
        }
        if texto.is_ascii() && self.sencillo.is_ascii() {
            return contiene_ascii(texto, &self.sencillo);
        }
        let s = sencillo(texto);
        if s.is_empty() {
            return false;
        }
        if s.is_ascii() && self.sencillo.is_ascii() {
            return s.contains(&self.sencillo);
        }
        let n = self.letras.len();
        if n == 0 {
            return true;
        }
        let v = letras(texto);
        v.windows(n).enumerate().any(|(i, w)| {
            w[0].1 && v.get(i + n).is_none_or(|x| x.1) && w.iter().zip(&self.letras).all(|(a, b)| a.0 == b.0)
        })
    }
}

impl Filtro {
    pub fn nuevo(filtro: &str) -> Self {
        Self(filtro.split(' ').filter(|t| !t.is_empty()).map(|t| Termino { sencillo: sencillo(t), letras: letras(t) }).collect())
    }

    pub fn vacio(&self) -> bool {
        self.0.is_empty()
    }

    pub fn encaja(&self, textos: &[&str]) -> bool {
        self.0.iter().all(|t| textos.iter().any(|x| t.esta(x)))
    }
}
