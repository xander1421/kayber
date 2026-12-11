//! Statistical math primitives for keybr-engine:
//! exponential moving average smoothing, polynomial representation,
//! linear system solver, polynomial least-squares regression, and R-squared.

use serde::{Deserialize, Serialize};

/// Exponential moving average filter (`S_t = alpha * x_t + (1 - alpha) * S_{t-1}`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct EmaFilter {
    alpha: f64,
    count: usize,
    value: f64,
}

impl EmaFilter {
    pub const fn new(alpha: f64) -> Self {
        Self {
            alpha,
            count: 0,
            value: f64::NAN,
        }
    }

    pub const fn count(&self) -> usize {
        self.count
    }

    pub fn value(&self) -> Option<f64> {
        if self.count == 0 {
            None
        } else {
            Some(self.value)
        }
    }

    pub fn push(&mut self, sample: f64) -> f64 {
        self.count += 1;
        if self.count == 1 {
            self.value = sample;
        } else {
            self.value = self.alpha * sample + (1.0 - self.alpha) * self.value;
        }
        self.value
    }

    /// Fast-start adaptive EMA: uses higher initial gain `2 / (count + 1)` floored at `self.alpha`
    /// so a slow first-lesson key hunt does not anchor the learner for 30+ lessons.
    pub fn push_adaptive(&mut self, sample: f64) -> f64 {
        self.count += 1;
        if self.count == 1 {
            self.value = sample;
        } else {
            let eff_alpha = (2.0 / ((self.count + 1) as f64)).max(self.alpha).min(0.65);
            self.value = eff_alpha * sample + (1.0 - eff_alpha) * self.value;
        }
        self.value
    }
}

/// Real-valued polynomial `c[0] + c[1]*x + c[2]*x^2 + ...`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Polynomial {
    coeffs: Vec<f64>,
}

impl Polynomial {
    pub fn new(coeffs: Vec<f64>) -> Self {
        Self { coeffs }
    }

    pub fn coeffs(&self) -> &[f64] {
        &self.coeffs
    }

    pub fn degree(&self) -> usize {
        self.coeffs.len().saturating_sub(1)
    }

    /// Evaluate polynomial at `x` using Horner's method.
    pub fn eval(&self, x: f64) -> f64 {
        let mut acc = 0.0;
        for &c in self.coeffs.iter().rev() {
            acc = acc * x + c;
        }
        acc
    }

    /// First derivative `p'(x)`.
    pub fn derivative(&self) -> Self {
        if self.coeffs.len() <= 1 {
            return Self::new(vec![0.0]);
        }
        let derived = self
            .coeffs
            .iter()
            .enumerate()
            .skip(1)
            .map(|(power, &c)| c * (power as f64))
            .collect();
        Self::new(derived)
    }
}

/// Solve `A * x = b` via Gaussian elimination with partial pivoting.
/// Returns `None` if matrix is singular or degenerate.
pub fn solve_linear_system(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    if n == 0 || a.len() != n || a.iter().any(|row| row.len() != n) {
        return None;
    }

    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_abs = a[col][col].abs();
        for (row, rdata) in a.iter().enumerate().skip(col + 1) {
            let candidate = rdata[col].abs();
            if candidate > pivot_abs {
                pivot_abs = candidate;
                pivot_row = row;
            }
        }
        if !pivot_abs.is_finite() || pivot_abs < 1e-12 {
            return None;
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
            b.swap(col, pivot_row);
        }

        let pivot = a[col][col];
        for row in (col + 1)..n {
            let factor = a[row][col] / pivot;
            a[row][col] = 0.0;
            for k in (col + 1)..n {
                a[row][k] -= factor * a[col][k];
            }
            b[row] -= factor * b[col];
        }
    }

    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = b[i];
        for j in (i + 1)..n {
            sum -= a[i][j] * x[j];
        }
        let val = sum / a[i][i];
        if !val.is_finite() {
            return None;
        }
        x[i] = val;
    }
    Some(x)
}

/// Fit ordinary least-squares polynomial of given `degree` to `(xs, ys)`.
/// Falls back to lower degree if normal matrix is ill-conditioned.
pub fn polynomial_regression(xs: &[f64], ys: &[f64], degree: usize) -> Option<Polynomial> {
    let n = xs.len();
    if n == 0 || n != ys.len() {
        return None;
    }
    let max_deg = degree.min(n.saturating_sub(1));

    // Shift x by mean to keep normal equations numerically well-conditioned for large indices.
    let x_mean = xs.iter().sum::<f64>() / (n as f64);

    for deg in (0..=max_deg).rev() {
        let m = deg + 1;
        let mut pow_sums = vec![0.0; 2 * deg + 1];
        for &x in xs {
            let dx = x - x_mean;
            let mut p = 1.0;
            for slot in &mut pow_sums {
                *slot += p;
                p *= dx;
            }
        }

        let mut a = vec![vec![0.0; m]; m];
        for i in 0..m {
            for j in 0..m {
                a[i][j] = pow_sums[i + j];
            }
        }

        let mut rhs = vec![0.0; m];
        for (&x, &y) in xs.iter().zip(ys.iter()) {
            let dx = x - x_mean;
            let mut p = 1.0;
            for slot in &mut rhs {
                *slot += p * y;
                p *= dx;
            }
        }

        if let Some(shifted_coeffs) = solve_linear_system(a, rhs) {
            // Convert polynomial in (x - x_mean) back to standard power basis in x.
            let mut std_coeffs = vec![0.0; m];
            // Binomial expansion of c_k * (x - x_mean)^k
            let mut binom = vec![0.0; m];
            binom[0] = 1.0;
            for (k, &ck) in shifted_coeffs.iter().enumerate() {
                // Compute (x - x_mean)^k via iterative multiplication
                let mut poly = vec![0.0; k + 1];
                poly[0] = 1.0;
                for step in 0..k {
                    for j in (1..=step + 1).rev() {
                        poly[j] = poly[j - 1] - x_mean * poly[j];
                    }
                    poly[0] *= -x_mean;
                }
                for (j, &pj) in poly.iter().enumerate() {
                    std_coeffs[j] += ck * pj;
                }
            }
            return Some(Polynomial::new(std_coeffs));
        }
    }

    None
}

/// Coefficient of determination `R^2` in `(-inf, 1.0]`.
pub fn r_squared(xs: &[f64], ys: &[f64], model: &Polynomial) -> f64 {
    let n = xs.len();
    if n < 2 || n != ys.len() {
        return f64::NAN;
    }
    let y_mean = ys.iter().sum::<f64>() / (n as f64);
    let mut ss_tot = 0.0;
    let mut ss_res = 0.0;
    for (&x, &y) in xs.iter().zip(ys.iter()) {
        let diff = y - y_mean;
        ss_tot += diff * diff;
        let err = y - model.eval(x);
        ss_res += err * err;
    }
    if ss_tot <= 1e-12 {
        return if ss_res <= 1e-12 { 1.0 } else { 0.0 };
    }
    1.0 - (ss_res / ss_tot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ema_filter_matches_definition() {
        let mut f = EmaFilter::new(0.1);
        assert_eq!(f.value(), None);
        assert!((f.push(500.0) - 500.0).abs() < 1e-9);
        assert!((f.push(400.0) - 490.0).abs() < 1e-9);
        assert!((f.push(300.0) - 471.0).abs() < 1e-9);
        assert_eq!(f.count(), 3);
    }

    #[test]
    fn polynomial_regression_recovers_exact_quadratic() {
        let xs: Vec<f64> = (1..=15).map(|i| i as f64).collect();
        let ys: Vec<f64> = xs.iter().map(|&x| 10.0 + 2.5 * x + 0.3 * x * x).collect();
        let poly = polynomial_regression(&xs, &ys, 2).expect("regression");
        assert!((poly.coeffs()[0] - 10.0).abs() < 1e-6);
        assert!((poly.coeffs()[1] - 2.5).abs() < 1e-6);
        assert!((poly.coeffs()[2] - 0.3).abs() < 1e-6);
        assert!((r_squared(&xs, &ys, &poly) - 1.0).abs() < 1e-9);
        let deriv = poly.derivative();
        assert!((deriv.eval(10.0) - (2.5 + 0.6 * 10.0)).abs() < 1e-6);
    }
}
