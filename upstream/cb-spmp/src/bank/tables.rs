//! Constant matrices of the four-voice engine.

use std::sync::OnceLock;

use super::Moments1;
use crate::exact::{COLLOCATION_STAGES, MOMENTS, gauss_legendre, legendre16};

/// Highest power of a polynomial that is projected: the product of two of degree 7.
pub(super) const POWERS: usize = 15;
/// Pairs of nodes `½ ± ½x` of the quadrature for smooth waveforms: the 18-point Gauss rule.
pub(super) const PAIRS: usize = 9;

pub(super) struct Tables {
    /// Gauss nodes of a piece, on `[0, 1]`.
    pub nodes: [f64; COLLOCATION_STAGES],
    /// `integrals[j][k]`: coefficient of `s^k` in `∫₀^s ℓ_j`, the Lagrange basis on the nodes.
    pub integrals: [[f64; 8]; COLLOCATION_STAGES],
    /// The integrals from the start of a piece to its nodes.
    pub stages: Stages,
    /// `powers[k][d] = ∫₀¹ P_d(2s − 1) s^k ds`, which is 0 for `d > k`.
    pub powers: [Moments1; POWERS],
    /// The positive nodes of the quadrature.
    pub pairs: [f64; PAIRS],
    /// `½ w_i P_d(x_i)`
    pub weights: [Moments1; PAIRS],
}

/// The Gauss matrix `a_ij = ∫₀^{c_i} ℓ_j`, folded about the middle node.
///
/// The nodes are symmetric. The even part of a function, made of the sums `K_{6−j} + K_j` and `K_3`, has an
/// integral from the middle that is odd, and the odd part, made of the differences `K_{6−j} − K_j`, an even
/// one. So one row serves two nodes (`BankProofs`, `stages_fold`).
pub(super) struct Stages {
    /// From the start to the middle, for the three sums, `K_3` and the three differences.
    pub half: [f64; 7],
    /// From the middle to node `6 − i`: for the three sums and `K_3`, …
    pub even: [[f64; 4]; 3],
    /// … and for the three differences.
    pub odd: [[f64; 3]; 3],
}

impl Stages {
    fn new(a: &[[f64; COLLOCATION_STAGES]; COLLOCATION_STAGES]) -> Self {
        let middle = &a[3];
        let sum = |row: &[f64; 7], j: usize| 0.5 * (row[6 - j] + row[j]);
        let difference = |row: &[f64; 7], j: usize| 0.5 * (row[6 - j] - row[j]);
        let mut stages = Self { half: [0.0; 7], even: [[0.0; 4]; 3], odd: [[0.0; 3]; 3] };
        for j in 0..3 {
            stages.half[j] = sum(middle, j);
            stages.half[4 + j] = difference(middle, j);
            for i in 0..3 {
                let row = &a[6 - i];
                stages.even[i][j] = sum(row, j) - sum(middle, j);
                stages.even[i][3] = row[3] - middle[3];
                stages.odd[i][j] = difference(row, j) - difference(middle, j);
            }
        }
        stages.half[3] = middle[3];
        stages
    }
}

pub(super) fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let collocation = crate::exact::colloc();
        let mut powers = [[0.0; MOMENTS]; POWERS];
        for (k, row) in powers.iter_mut().enumerate() {
            // k!² / ((k − d)! (k + d + 1)!)
            let mut value = 1.0 / (k + 1) as f64;
            for (d, out) in row.iter_mut().enumerate().take(k + 1) {
                *out = value;
                value *= (k - d) as f64 / (k + d + 2) as f64;
            }
        }
        let (x, w) = gauss_legendre(2 * PAIRS);
        let (mut pairs, mut weights) = ([0.0; PAIRS], [[0.0; MOMENTS]; PAIRS]);
        for i in 0..PAIRS {
            pairs[i] = x[PAIRS + i];
            weights[i] = legendre16(pairs[i]).map(|p| 0.5 * w[PAIRS + i] * p);
        }
        Tables {
            nodes: collocation.c,
            integrals: collocation.w,
            stages: Stages::new(&collocation.a),
            powers,
            pairs,
            weights,
        }
    })
}

/// The Legendre polynomials two degrees at a time:
/// `P_{n+2} = (RISE[n] x² − FALL[n]) P_n − BACK[n] P_{n−2}`.
///
/// Even and odd degrees make two chains that do not wait for each other.
pub(super) const TWO_STEPS: [[f64; 3]; DEGREES] = {
    let mut t = [[0.0; 3]; DEGREES];
    let mut n = 0;
    while n < DEGREES {
        // x P_n = up_n P_{n+1} + down_n P_{n−1}
        let k = n as f64;
        let (up, down) = ((k + 1.0) / (2.0 * k + 1.0), k / (2.0 * k + 1.0));
        let (up_next, down_next) = ((k + 2.0) / (2.0 * k + 3.0), (k + 1.0) / (2.0 * k + 3.0));
        // for n = 0 the terms with P_{−1} and P_{−2} vanish
        let (up_last, down_last) =
            if n == 0 { (0.0, 0.0) } else { (k / (2.0 * k - 1.0), (k - 1.0) / (2.0 * k - 1.0)) };
        let rise = 1.0 / (up * up_next);
        t[n] = [rise, rise * (up * down_next + down * up_last), rise * down * down_last];
        n += 1;
    }
    t
};

/// Legendre degrees that a jump with [`POWERS`] coefficients needs.
pub(super) const DEGREES: usize = MOMENTS + POWERS + 1;

/// `1 / (2 (2d + 1))`, the scale of `∫ P_d` in terms of `P_{d−1} − P_{d+1}`.
pub(super) const HALVED: [f64; DEGREES] = {
    let mut t = [0.0; DEGREES];
    let mut d = 0;
    while d < DEGREES {
        t[d] = 0.5 / (2 * d + 1) as f64;
        d += 1;
    }
    t
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exact::V3Filter;

    /// `BankProofs` assumes of the 18-point rule that its weights are positive and that it is exact up to
    /// degree 35 (`RuleError`). By symmetry it is exact for every odd degree.
    #[test]
    fn the_rule_is_as_the_proof_assumes() {
        let t = tables();
        assert!(t.weights.iter().all(|w| w[0] > 0.0));
        for degree in (0..=2 * (2 * PAIRS) - 1).step_by(2) {
            let mut sum = 0.0;
            for (x, w) in t.pairs.iter().zip(&t.weights) {
                let (mut last, mut p) = (1.0, *x);
                for n in 1..degree {
                    let k = n as f64;
                    (last, p) = (p, ((2.0 * k + 1.0) * x * p - k * last) / (k + 1.0));
                }
                sum += 2.0 * w[0] * if degree == 0 { 1.0 } else { p };
            }
            let exact = if degree == 0 { 1.0 } else { 0.0 };
            assert!((sum - exact).abs() < 4e-15, "degree {degree}: {sum:e}");
        }
    }

    /// The kernel is symmetric in time, as `kernel_folds` assumes: tick `m` and tick `31 − m` have the same
    /// even and opposite odd coordinates.
    #[test]
    fn the_kernel_folds() {
        let b = V3Filter::new().b;
        for (row, mirrored) in b.iter().zip(b.iter().rev()) {
            for (d, (x, y)) in row.iter().zip(mirrored).enumerate() {
                let y = if d % 2 == 0 { *y } else { -y };
                assert!((x - y).abs() < 4e-15, "degree {d}: {x:e} and {y:e}");
            }
        }
    }
}
