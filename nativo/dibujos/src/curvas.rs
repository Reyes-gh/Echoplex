//! Las curvas de WPF que usa Echoplex (p y resultado de 0 a 1).
use std::f64::consts::PI;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curva {
    Lineal,
    CubicaEntrada,
    CubicaSalida,
    CubicaEntradaSalida,
    /// ExponentialEase de salida, exponente 5.
    ExpoSalida,
    SenoSalida,
    SenoEntradaSalida,
    /// BackEase de salida con esa amplitud.
    Atras(f64),
}

impl Curva {
    pub fn en(self, p: f64) -> f64 {
        let p = p.clamp(0.0, 1.0);
        let q = 1.0 - p;
        match self {
            Curva::Lineal => p,
            Curva::CubicaEntrada => p * p * p,
            Curva::CubicaSalida => 1.0 - q * q * q,
            Curva::CubicaEntradaSalida => if p < 0.5 { 4.0 * p * p * p } else { 1.0 - 4.0 * q * q * q },
            Curva::ExpoSalida => 1.0 - ((5.0 * q).exp() - 1.0) / (5f64.exp() - 1.0),
            Curva::SenoSalida => (PI / 2.0 * p).sin(),
            Curva::SenoEntradaSalida => (1.0 - (PI * p).cos()) / 2.0,
            Curva::Atras(a) => 1.0 - (q * q * q - q * a * (PI * q).sin()),
        }
    }
}

/// Ida y vuelta sin fin (AutoReverse + Forever): `vueltas` es el tiempo entre la duración.
pub(crate) fn vaiven(vueltas: f64) -> f64 {
    let f = vueltas.rem_euclid(2.0);
    Curva::SenoEntradaSalida.en(if f > 1.0 { 2.0 - f } else { f })
}
