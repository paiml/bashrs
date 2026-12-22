//! Pure-Rust, `libm`-free IEEE-754 arithmetic for [`super::selfplay_codegen`].
//!
//! Every function here uses only `+`, `-`, `*`, `/`, and integer bit operations so that training
//! and inference produce bit-identical `f32` results across CPUs, operating systems, and C
//! libraries (GH-1274, contract `selfplay-codegen-v1`).

const LN2: f32 = core::f32::consts::LN_2;
const INV_LN2: f32 = core::f32::consts::LOG2_E;
pub(crate) const LN_EPS: f32 = 1e-5;

/// Deterministic SplitMix64 PRNG (self-contained, immune to external crate version drift).
#[derive(Clone, Debug)]
pub(crate) struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    pub(crate) fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform `f32` in `[-bound, +bound]`.
    pub(crate) fn next_f32_symmetric(&mut self, bound: f32) -> f32 {
        // 24 bits of mantissa precision -> exact float in [0, 1).
        let bits = (self.next_u64() >> 40) as u32;
        let u = (bits as f32) * (1.0_f32 / 16_777_216.0_f32);
        (u * 2.0_f32 - 1.0_f32) * bound
    }
}

/// Deterministic `sqrt(x)` via IEEE-754 bit seed + 5 Newton-Raphson iterations.
#[must_use]
pub(crate) fn det_sqrt(x: f32) -> f32 {
    if x <= 0.0 || x.is_nan() {
        return 0.0;
    }
    let mut y = f32::from_bits((x.to_bits() >> 1) + 0x1fc0_0000);
    for _ in 0..5 {
        y = 0.5_f32 * (y + x / y);
    }
    y
}

/// Deterministic `exp(x)` via base-2 range reduction + degree-6 Horner polynomial.
#[must_use]
pub(crate) fn det_exp(x: f32) -> f32 {
    let xc = x.clamp(-80.0, 80.0);
    let kf = xc * INV_LN2;
    let k = if kf >= 0.0 {
        (kf + 0.5_f32) as i32
    } else {
        (kf - 0.5_f32) as i32
    };
    let r = xc - (k as f32) * LN2;
    let p = 1.0_f32
        + r * (1.0_f32
            + r * (0.5_f32
                + r * (1.0_f32 / 6.0_f32
                    + r * (1.0_f32 / 24.0_f32
                        + r * (1.0_f32 / 120.0_f32 + r * (1.0_f32 / 720.0_f32))))));
    let exp_biased = k + 127;
    if exp_biased <= 0 {
        return 0.0;
    }
    if exp_biased >= 255 {
        return f32::MAX;
    }
    let scale = f32::from_bits((exp_biased as u32) << 23);
    p * scale
}

/// Deterministic `ln(x)` for `x > 0` via IEEE-754 mantissa decomposition + atanh series.
#[must_use]
pub(crate) fn det_ln(x: f32) -> f32 {
    if !x.is_finite() {
        return f32::NAN;
    }
    let clamped = if x < 1e-30 { 1e-30 } else { x };
    let bits = clamped.to_bits();
    let e = ((bits >> 23) & 0xff) as i32 - 127;
    let m = f32::from_bits((bits & 0x007f_ffff) | 0x3f80_0000);
    let t = (m - 1.0_f32) / (m + 1.0_f32);
    let t2 = t * t;
    let poly = 1.0_f32
        + t2 * (1.0_f32 / 3.0_f32
            + t2 * (1.0_f32 / 5.0_f32 + t2 * (1.0_f32 / 7.0_f32 + t2 * (1.0_f32 / 9.0_f32))));
    2.0_f32 * t * poly + (e as f32) * LN2
}

/// Numerically stable in-place softmax using [`det_exp`].
pub(crate) fn softmax_in_place(xs: &mut [f32]) {
    if xs.is_empty() {
        return;
    }
    let mut max_v = xs[0];
    for &v in &xs[1..] {
        if v > max_v {
            max_v = v;
        }
    }
    let mut sum = 0.0_f32;
    for v in xs.iter_mut() {
        let e = det_exp(*v - max_v);
        *v = e;
        sum += e;
    }
    let inv = if sum > 0.0 { 1.0_f32 / sum } else { 0.0_f32 };
    for v in xs.iter_mut() {
        *v *= inv;
    }
}

/// Forward pass of 1-D LayerNorm: returns `(out, x_hat, inv_std)`.
pub(crate) fn layer_norm_fwd(x: &[f32], gamma: &[f32], beta: &[f32]) -> (Vec<f32>, Vec<f32>, f32) {
    let n = x.len() as f32;
    let mut mean = 0.0_f32;
    for &v in x {
        mean += v;
    }
    mean /= n;
    let mut var = 0.0_f32;
    for &v in x {
        let d = v - mean;
        var += d * d;
    }
    var /= n;
    let inv_std = 1.0_f32 / det_sqrt(var + LN_EPS);
    let mut out = vec![0.0_f32; x.len()];
    let mut x_hat = vec![0.0_f32; x.len()];
    for i in 0..x.len() {
        let h = (x[i] - mean) * inv_std;
        x_hat[i] = h;
        out[i] = h * gamma[i] + beta[i];
    }
    (out, x_hat, inv_std)
}

/// Backward pass of 1-D LayerNorm: accumulates `dgamma`/`dbeta` and returns `dx`.
pub(crate) fn layer_norm_bwd(
    dout: &[f32],
    x_hat: &[f32],
    inv_std: f32,
    gamma: &[f32],
    dgamma: &mut [f32],
    dbeta: &mut [f32],
) -> Vec<f32> {
    let dim = dout.len();
    let n = dim as f32;
    let mut sum_dyg = 0.0_f32;
    let mut sum_dyg_xh = 0.0_f32;
    for i in 0..dim {
        dgamma[i] += dout[i] * x_hat[i];
        dbeta[i] += dout[i];
        let dyg = dout[i] * gamma[i];
        sum_dyg += dyg;
        sum_dyg_xh += dyg * x_hat[i];
    }
    let mut dx = vec![0.0_f32; dim];
    for i in 0..dim {
        let dyg = dout[i] * gamma[i];
        dx[i] = (inv_std / n) * (n * dyg - sum_dyg - x_hat[i] * sum_dyg_xh);
    }
    dx
}
