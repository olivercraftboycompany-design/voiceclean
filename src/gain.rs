//! Spectral gain rules.

/// Exponential integral E1(x), x > 0.
/// Power series for x < 1, Abramowitz & Stegun 5.1.56 rational form otherwise
/// (|error| < 5e-5 relative).
pub fn expint_e1(x: f32) -> f32 {
    let x = (x as f64).max(1e-12);
    if x < 1.0 {
        const EULER: f64 = 0.577_215_664_901_532_9;
        let mut sum = 0.0;
        let mut term = 1.0; // x^k / k!
        for k in 1..30 {
            term *= x / k as f64;
            let t = term / k as f64;
            sum += if k % 2 == 1 { t } else { -t };
            if t < 1e-12 {
                break;
            }
        }
        (-EULER - x.ln() + sum) as f32
    } else {
        let (a1, a2, b1, b2) = (2.334_733, 0.250_621, 3.330_657, 1.681_534);
        let r = (x * x + a1 * x + a2) / (x * x + b1 * x + b2);
        ((-x).exp() / x * r) as f32
    }
}

/// Ephraim–Malah (1985) MMSE log-spectral amplitude gain.
#[inline]
pub fn lsa_gain(xi: f32, gamma: f32) -> f32 {
    let v = (xi * gamma / (1.0 + xi)).max(1e-6);
    let g = xi / (1.0 + xi) * (0.5 * expint_e1(v)).min(20.0).exp();
    g.min(1.0)
}

/// Wiener gain from the a-priori SNR.
#[inline]
pub fn wiener_gain(xi: f32) -> f32 {
    xi / (1.0 + xi)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn e1_values() {
        // reference values of E1
        let cases = [(0.1, 1.822_923_9), (0.5, 0.559_773_6), (1.0, 0.219_383_9), (2.0, 0.048_900_5), (5.0, 0.001_148_3)];
        for (x, want) in cases {
            let got = expint_e1(x);
            assert!(((got - want) / want).abs() < 1e-3, "E1({x}) = {got}, want {want}");
        }
    }
    #[test]
    fn lsa_limits() {
        assert!(lsa_gain(100.0, 101.0) > 0.98);
        assert!(lsa_gain(0.01, 1.0) < 0.2);
    }
}
