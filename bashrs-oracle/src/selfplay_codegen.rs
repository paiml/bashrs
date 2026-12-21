//! Embedded deterministic codegen Transformer for self-play (GH-1274, SP-8).
//!
//! Contract: `contracts/selfplay-codegen-v1.yaml`.
//!
//! A compact causal multi-head Transformer over shell tokens, embedded in the binary via
//! [`EMBEDDED_MODEL_BYTES`], that proposes purified POSIX rewrites. Every arithmetic operation
//! uses pure-Rust IEEE-754 operations ([`selfplay_codegen_math`], no platform `libm`) so that
//! inference and retraining from [`pinned_training_corpus`] + [`PINNED_TRAIN_SEED`] are
//! byte-for-byte deterministic across machines.

#[path = "selfplay_codegen_math.rs"]
mod math;

use crate::selfplay_codegen::math::{
    det_ln, det_sqrt, layer_norm_bwd, layer_norm_fwd, softmax_in_place, SplitMix64,
};
use crate::selfplay_loop::{heldout_ids, task_id_of};
use sha2::{Digest, Sha256};

// ------------------------------------------------------------------------------ constants

/// Special token IDs.
pub const TOK_PAD: u16 = 0;
/// Beginning-of-sequence token.
pub const TOK_BOS: u16 = 1;
/// Separator between original script and purified target script.
pub const TOK_SEP: u16 = 2;
/// End-of-sequence token.
pub const TOK_EOS: u16 = 3;
/// Offset of raw UTF-8 byte tokens (`4..260`).
const BYTE_OFFSET: u16 = 4;
/// Offset of multi-byte POSIX shell vocabulary tokens (`260..VOCAB_SIZE`).
const SHELL_TOK_OFFSET: u16 = 260;

/// Multi-byte POSIX shell tokens (longest-match encoded, lossless byte fallback).
pub const SHELL_TOKENS: [&str; 28] = [
    "#!/bin/sh\n",
    "#!/bin/bash\n",
    "mkdir -p ",
    "rm -f ",
    "cat ",
    " | wc -l",
    " | grep ",
    "grep -c ",
    "echo ",
    "printf ",
    "function ",
    "[[ ",
    " ]]",
    " == ",
    " != ",
    " > ",
    " >> ",
    " | ",
    " && ",
    " || ",
    "$(",
    "\"$",
    "\" ",
    "\n",
    "  ",
    "; ",
    "then\n",
    "fi\n",
];

/// Total vocabulary size: 4 specials + 256 raw bytes + 28 shell tokens.
pub const VOCAB_SIZE: usize = SHELL_TOK_OFFSET as usize + SHELL_TOKENS.len();
/// Transformer model hidden dimension.
pub const D_MODEL: usize = 32;
/// Number of self-attention heads.
pub const N_HEADS: usize = 2;
/// Per-head dimension (`D_MODEL / N_HEADS`).
pub const HEAD_DIM: usize = D_MODEL / N_HEADS;
/// Feed-forward intermediate dimension.
pub const D_FF: usize = 64;
/// Maximum total sequence length (prompt + generated tokens).
pub const MAX_SEQ_LEN: usize = 128;
/// Maximum prompt tokens (`<BOS> + original + <SEP>`).
pub const MAX_PROMPT_TOKENS: usize = 64;
/// Maximum generated tokens per proposal.
pub const MAX_GEN_TOKENS: usize = 64;

/// Binary format magic header.
const MAGIC: &[u8; 8] = b"BSHCG001";
/// Binary format version.
const FORMAT_VERSION: u32 = 1;
/// Header size in bytes: 8-byte magic + 6 `u32` fields = 32 bytes.
const HEADER_BYTES: usize = 32;

/// Pinned deterministic seed for the committed embedded model.
pub const PINNED_TRAIN_SEED: u64 = 0x5E1F_91A7_C0DE_0008;
/// Pinned SGD training epochs over [`pinned_training_corpus`] for the committed model.
pub const PINNED_TRAIN_STEPS: usize = 75;
/// Pinned SGD learning rate.
const TRAIN_LR: f32 = 0.08;
/// Pinned SGD momentum factor.
const TRAIN_MOMENTUM: f32 = 0.8;
/// Gradient element clipping bound for numerical stability.
const GRAD_CLIP: f32 = 2.0;

/// Committed deterministic model bytes (`bashrs-oracle/models/selfplay_codegen.bin`).
pub const EMBEDDED_MODEL_BYTES: &[u8] = include_bytes!("../models/selfplay_codegen.bin");

// ------------------------------------------------------------------------------ errors

/// Errors returned by the codegen Transformer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CodegenError {
    /// Token ID is outside `0..VOCAB_SIZE`.
    #[error("token id {0} is outside vocabulary 0..{VOCAB_SIZE}")]
    InvalidToken(u16),
    /// Decoded token bytes are not valid UTF-8.
    #[error("decoded token bytes are not valid UTF-8")]
    InvalidUtf8,
    /// Sequence length is zero or exceeds [`MAX_SEQ_LEN`].
    #[error("sequence length {len} outside 1..={max}")]
    SequenceLength {
        /// Observed length.
        len: usize,
        /// Allowed maximum.
        max: usize,
    },
    /// Training corpus is empty or exceeds [`MAX_SEQ_LEN`].
    #[error("invalid training corpus: {0}")]
    InvalidCorpus(String),
    /// Model binary is malformed, corrupted, or fails SHA-256 verification.
    #[error("invalid codegen model bytes: {0}")]
    InvalidModel(String),
    /// Forward pass produced a non-finite logit (overflow or NaN).
    #[error("forward pass produced non-finite logits")]
    NonFiniteLogits,
    /// Autoregressive decoding did not emit `<EOS>` within [`MAX_GEN_TOKENS`].
    #[error("generation did not terminate within {0} tokens")]
    UnterminatedGeneration(usize),
}

// ------------------------------------------------------------------------------ tokenizer

/// Lossless, deterministic shell tokenizer (`contracts/selfplay-codegen-v1.yaml`: `tokenize`).
#[must_use]
#[contract("selfplay-codegen-v1", equation = "tokenize")]
pub fn tokenize(script: &str) -> Vec<u16> {
    let bytes = script.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let rest = &bytes[i..];
        let mut best: Option<(u16, usize)> = None;
        for (idx, tok) in SHELL_TOKENS.iter().enumerate() {
            let tb = tok.as_bytes();
            if rest.starts_with(tb) && best.is_none_or(|(_, len)| tb.len() > len) {
                best = Some((SHELL_TOK_OFFSET + idx as u16, tb.len()));
            }
        }
        if let Some((id, len)) = best {
            out.push(id);
            i += len;
        } else {
            out.push(BYTE_OFFSET + u16::from(bytes[i]));
            i += 1;
        }
    }
    out
}

/// Lossless inverse of [`tokenize`]. Refuses out-of-range IDs, special tokens, and invalid UTF-8.
///
/// # Errors
/// [`CodegenError::InvalidToken`] or [`CodegenError::InvalidUtf8`].
pub fn detokenize(tokens: &[u16]) -> Result<String, CodegenError> {
    let mut bytes = Vec::with_capacity(tokens.len() * 2);
    for &id in tokens {
        if id < BYTE_OFFSET || (id as usize) >= VOCAB_SIZE {
            return Err(CodegenError::InvalidToken(id));
        }
        if id < SHELL_TOK_OFFSET {
            bytes.push((id - BYTE_OFFSET) as u8);
        } else {
            let idx = (id - SHELL_TOK_OFFSET) as usize;
            bytes.extend_from_slice(SHELL_TOKENS[idx].as_bytes());
        }
    }
    String::from_utf8(bytes).map_err(|_| CodegenError::InvalidUtf8)
}

// ------------------------------------------------------------------------------ model

/// Compact 1-layer causal multi-head Transformer over shell tokens.
#[derive(Clone, Debug, PartialEq)]
pub struct CodegenTransformer {
    embed: Vec<f32>,     // [VOCAB_SIZE * D_MODEL]
    pos_embed: Vec<f32>, // [MAX_SEQ_LEN * D_MODEL]
    ln1_g: Vec<f32>,     // [D_MODEL]
    ln1_b: Vec<f32>,     // [D_MODEL]
    wq: Vec<f32>,        // [D_MODEL * D_MODEL]
    wk: Vec<f32>,        // [D_MODEL * D_MODEL]
    wv: Vec<f32>,        // [D_MODEL * D_MODEL]
    wo: Vec<f32>,        // [D_MODEL * D_MODEL]
    ln2_g: Vec<f32>,     // [D_MODEL]
    ln2_b: Vec<f32>,     // [D_MODEL]
    w1: Vec<f32>,        // [D_MODEL * D_FF]
    b1: Vec<f32>,        // [D_FF]
    w2: Vec<f32>,        // [D_FF * D_MODEL]
    b2: Vec<f32>,        // [D_MODEL]
    lnf_g: Vec<f32>,     // [D_MODEL]
    lnf_b: Vec<f32>,     // [D_MODEL]
}

/// Cached activations from one forward pass, used for exact backpropagation.
struct ForwardCache {
    t: usize,
    tokens: Vec<u16>,
    ln1_xhat: Vec<f32>,
    ln1_inv: Vec<f32>,
    ln1_out: Vec<f32>,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    attn_probs: Vec<f32>, // [N_HEADS * t * t]
    attn_ctx: Vec<f32>,   // [t * D_MODEL]
    ln2_xhat: Vec<f32>,
    ln2_inv: Vec<f32>,
    ln2_out: Vec<f32>,
    ff_pre: Vec<f32>, // [t * D_FF]
    ff_act: Vec<f32>, // [t * D_FF]
    lnf_xhat: Vec<f32>,
    lnf_inv: Vec<f32>,
    lnf_out: Vec<f32>,
    logits: Vec<f32>, // [t * VOCAB_SIZE]
}

impl CodegenTransformer {
    /// Deterministic parameter initialization from `seed`.
    #[must_use]
    pub fn new_deterministic(seed: u64) -> Self {
        let mut rng = SplitMix64::new(seed);
        let init_mat = |rng: &mut SplitMix64, len: usize, scale: f32| -> Vec<f32> {
            (0..len).map(|_| rng.next_f32_symmetric(scale)).collect()
        };
        let s_emb = 0.25_f32;
        let s_attn = 1.0_f32 / det_sqrt(D_MODEL as f32);
        let s_ff2 = 1.0_f32 / det_sqrt(D_FF as f32);
        Self {
            embed: init_mat(&mut rng, VOCAB_SIZE * D_MODEL, s_emb),
            pos_embed: init_mat(&mut rng, MAX_SEQ_LEN * D_MODEL, 0.1_f32),
            ln1_g: vec![1.0; D_MODEL],
            ln1_b: vec![0.0; D_MODEL],
            wq: init_mat(&mut rng, D_MODEL * D_MODEL, s_attn),
            wk: init_mat(&mut rng, D_MODEL * D_MODEL, s_attn),
            wv: init_mat(&mut rng, D_MODEL * D_MODEL, s_attn),
            wo: init_mat(&mut rng, D_MODEL * D_MODEL, s_attn),
            ln2_g: vec![1.0; D_MODEL],
            ln2_b: vec![0.0; D_MODEL],
            w1: init_mat(&mut rng, D_MODEL * D_FF, s_attn),
            b1: vec![0.0; D_FF],
            w2: init_mat(&mut rng, D_FF * D_MODEL, s_ff2),
            b2: vec![0.0; D_MODEL],
            lnf_g: vec![1.0; D_MODEL],
            lnf_b: vec![0.0; D_MODEL],
        }
    }

    fn zeros() -> Self {
        Self {
            embed: vec![0.0; VOCAB_SIZE * D_MODEL],
            pos_embed: vec![0.0; MAX_SEQ_LEN * D_MODEL],
            ln1_g: vec![0.0; D_MODEL],
            ln1_b: vec![0.0; D_MODEL],
            wq: vec![0.0; D_MODEL * D_MODEL],
            wk: vec![0.0; D_MODEL * D_MODEL],
            wv: vec![0.0; D_MODEL * D_MODEL],
            wo: vec![0.0; D_MODEL * D_MODEL],
            ln2_g: vec![0.0; D_MODEL],
            ln2_b: vec![0.0; D_MODEL],
            w1: vec![0.0; D_MODEL * D_FF],
            b1: vec![0.0; D_FF],
            w2: vec![0.0; D_FF * D_MODEL],
            b2: vec![0.0; D_MODEL],
            lnf_g: vec![0.0; D_MODEL],
            lnf_b: vec![0.0; D_MODEL],
        }
    }

    /// Total number of scalar `f32` weights.
    #[must_use]
    pub const fn param_count() -> usize {
        VOCAB_SIZE * D_MODEL
            + MAX_SEQ_LEN * D_MODEL
            + 6 * D_MODEL
            + 4 * D_MODEL * D_MODEL
            + D_MODEL * D_FF
            + D_FF
            + D_FF * D_MODEL
            + D_MODEL
    }

    /// Forward pass returning logits at every position (`[tokens.len() * VOCAB_SIZE]`).
    ///
    /// # Errors
    /// [`CodegenError::SequenceLength`] or [`CodegenError::InvalidToken`].
    pub fn forward_all_logits(&self, tokens: &[u16]) -> Result<Vec<f32>, CodegenError> {
        Ok(self.forward_cached(tokens)?.logits)
    }

    /// Forward pass returning logits for the final token position (`[VOCAB_SIZE]`).
    ///
    /// # Errors
    /// [`CodegenError::SequenceLength`] or [`CodegenError::InvalidToken`].
    #[contract("selfplay-codegen-v1", equation = "forward")]
    pub fn forward_last_logits(&self, tokens: &[u16]) -> Result<Vec<f32>, CodegenError> {
        let cache = self.forward_cached(tokens)?;
        let start = (cache.t - 1) * VOCAB_SIZE;
        Ok(cache.logits[start..start + VOCAB_SIZE].to_vec())
    }

    fn forward_cached(&self, tokens: &[u16]) -> Result<ForwardCache, CodegenError> {
        let t = tokens.len();
        if t == 0 || t > MAX_SEQ_LEN {
            return Err(CodegenError::SequenceLength {
                len: t,
                max: MAX_SEQ_LEN,
            });
        }
        for &tok in tokens {
            if (tok as usize) >= VOCAB_SIZE {
                return Err(CodegenError::InvalidToken(tok));
            }
        }
        let x0 = self.embed_tokens(tokens);
        let (ln1_out, ln1_xhat, ln1_inv) = apply_ln_seq(&x0, t, &self.ln1_g, &self.ln1_b);
        let q = matmul_seq(&ln1_out, t, D_MODEL, &self.wq, D_MODEL);
        let k = matmul_seq(&ln1_out, t, D_MODEL, &self.wk, D_MODEL);
        let v = matmul_seq(&ln1_out, t, D_MODEL, &self.wv, D_MODEL);
        let (attn_probs, attn_ctx) = causal_mha_fwd(t, &q, &k, &v);
        let attn_proj = matmul_seq(&attn_ctx, t, D_MODEL, &self.wo, D_MODEL);
        let x1 = add_vec(&x0, &attn_proj);

        let (ln2_out, ln2_xhat, ln2_inv) = apply_ln_seq(&x1, t, &self.ln2_g, &self.ln2_b);
        let mut ff_pre = matmul_seq(&ln2_out, t, D_MODEL, &self.w1, D_FF);
        add_bias_seq(&mut ff_pre, t, &self.b1);
        let ff_act: Vec<f32> = ff_pre
            .iter()
            .map(|&v| if v > 0.0 { v } else { 0.0 })
            .collect();
        let mut ff_out = matmul_seq(&ff_act, t, D_FF, &self.w2, D_MODEL);
        add_bias_seq(&mut ff_out, t, &self.b2);
        let x2 = add_vec(&x1, &ff_out);

        let (lnf_out, lnf_xhat, lnf_inv) = apply_ln_seq(&x2, t, &self.lnf_g, &self.lnf_b);
        let logits = project_vocab(&lnf_out, t, &self.embed);
        if !logits.iter().all(|v| v.is_finite()) {
            return Err(CodegenError::NonFiniteLogits);
        }
        Ok(ForwardCache {
            t,
            tokens: tokens.to_vec(),
            ln1_xhat,
            ln1_inv,
            ln1_out,
            q,
            k,
            v,
            attn_probs,
            attn_ctx,
            ln2_xhat,
            ln2_inv,
            ln2_out,
            ff_pre,
            ff_act,
            lnf_xhat,
            lnf_inv,
            lnf_out,
            logits,
        })
    }

    fn embed_tokens(&self, tokens: &[u16]) -> Vec<f32> {
        let t = tokens.len();
        let mut x0 = vec![0.0_f32; t * D_MODEL];
        for (pos, &tok) in tokens.iter().enumerate() {
            let e_off = (tok as usize) * D_MODEL;
            let p_off = pos * D_MODEL;
            for d in 0..D_MODEL {
                x0[p_off + d] = self.embed[e_off + d] + self.pos_embed[p_off + d];
            }
        }
        x0
    }

    /// Encode weights into a versioned SHA-256-sealed binary payload.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_BYTES + Self::param_count() * 4 + 32);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&(VOCAB_SIZE as u32).to_le_bytes());
        out.extend_from_slice(&(D_MODEL as u32).to_le_bytes());
        out.extend_from_slice(&(N_HEADS as u32).to_le_bytes());
        out.extend_from_slice(&(D_FF as u32).to_le_bytes());
        out.extend_from_slice(&(MAX_SEQ_LEN as u32).to_le_bytes());
        for slice in self.weight_slices() {
            for &w in slice {
                out.extend_from_slice(&w.to_le_bytes());
            }
        }
        let digest = Sha256::digest(&out);
        out.extend_from_slice(&digest);
        out
    }

    /// Decode and verify a SHA-256-sealed binary model payload.
    ///
    /// # Errors
    /// [`CodegenError::InvalidModel`] on bad magic, version, dimensions, checksum, or non-finite weight.
    #[contract("selfplay-codegen-v1", equation = "serialize")]
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CodegenError> {
        let expected_len = HEADER_BYTES + Self::param_count() * 4 + 32;
        if bytes.len() != expected_len {
            return Err(CodegenError::InvalidModel(format!(
                "expected {expected_len} bytes, got {}",
                bytes.len()
            )));
        }
        if &bytes[0..8] != MAGIC {
            return Err(CodegenError::InvalidModel("bad magic".to_string()));
        }
        let payload = &bytes[..expected_len - 32];
        let digest = Sha256::digest(payload);
        if digest.as_slice() != &bytes[expected_len - 32..] {
            return Err(CodegenError::InvalidModel("sha256 mismatch".to_string()));
        }
        verify_header(payload)?;
        let mut model = Self::zeros();
        let mut cursor = HEADER_BYTES;
        for slice in model.weight_slices_mut() {
            for w in slice.iter_mut() {
                let raw = [
                    payload[cursor],
                    payload[cursor + 1],
                    payload[cursor + 2],
                    payload[cursor + 3],
                ];
                let val = f32::from_le_bytes(raw);
                if !val.is_finite() {
                    return Err(CodegenError::InvalidModel("non-finite weight".to_string()));
                }
                *w = val;
                cursor += 4;
            }
        }
        Ok(model)
    }

    fn weight_slices(&self) -> [&[f32]; 16] {
        [
            &self.embed,
            &self.pos_embed,
            &self.ln1_g,
            &self.ln1_b,
            &self.wq,
            &self.wk,
            &self.wv,
            &self.wo,
            &self.ln2_g,
            &self.ln2_b,
            &self.w1,
            &self.b1,
            &self.w2,
            &self.b2,
            &self.lnf_g,
            &self.lnf_b,
        ]
    }

    fn weight_slices_mut(&mut self) -> [&mut [f32]; 16] {
        [
            &mut self.embed,
            &mut self.pos_embed,
            &mut self.ln1_g,
            &mut self.ln1_b,
            &mut self.wq,
            &mut self.wk,
            &mut self.wv,
            &mut self.wo,
            &mut self.ln2_g,
            &mut self.ln2_b,
            &mut self.w1,
            &mut self.b1,
            &mut self.w2,
            &mut self.b2,
            &mut self.lnf_g,
            &mut self.lnf_b,
        ]
    }

    fn apply_sgd_momentum(&mut self, grads: &Self, velocity: &mut Self, lr: f32) {
        let dst = self.weight_slices_mut();
        let vel = velocity.weight_slices_mut();
        let src = grads.weight_slices();
        for ((d_slice, v_slice), g_slice) in dst.into_iter().zip(vel).zip(src) {
            for ((w, v), &g) in d_slice.iter_mut().zip(v_slice.iter_mut()).zip(g_slice) {
                let gc = g.clamp(-GRAD_CLIP, GRAD_CLIP);
                *v = TRAIN_MOMENTUM * *v + gc;
                *w -= lr * *v;
            }
        }
    }
}

fn verify_header(payload: &[u8]) -> Result<(), CodegenError> {
    let read_u32 = |off: usize| -> u32 {
        u32::from_le_bytes([
            payload[off],
            payload[off + 1],
            payload[off + 2],
            payload[off + 3],
        ])
    };
    let checks = [
        (8, FORMAT_VERSION, "format version"),
        (12, VOCAB_SIZE as u32, "vocab size"),
        (16, D_MODEL as u32, "d_model"),
        (20, N_HEADS as u32, "n_heads"),
        (24, D_FF as u32, "d_ff"),
        (28, MAX_SEQ_LEN as u32, "max_seq_len"),
    ];
    for (off, expected, name) in checks {
        let got = read_u32(off);
        if got != expected {
            return Err(CodegenError::InvalidModel(format!(
                "{name} mismatch: expected {expected}, got {got}"
            )));
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------ tensor helpers

fn apply_ln_seq(
    x: &[f32],
    t: usize,
    gamma: &[f32],
    beta: &[f32],
) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let mut out = vec![0.0_f32; t * D_MODEL];
    let mut xhat = vec![0.0_f32; t * D_MODEL];
    let mut inv = vec![0.0_f32; t];
    for (p, iv_slot) in inv.iter_mut().enumerate().take(t) {
        let off = p * D_MODEL;
        let (o, xh, iv) = layer_norm_fwd(&x[off..off + D_MODEL], gamma, beta);
        out[off..off + D_MODEL].copy_from_slice(&o);
        xhat[off..off + D_MODEL].copy_from_slice(&xh);
        *iv_slot = iv;
    }
    (out, xhat, inv)
}

fn matmul_seq(x: &[f32], t: usize, in_d: usize, w: &[f32], out_d: usize) -> Vec<f32> {
    let mut out = vec![0.0_f32; t * out_d];
    for p in 0..t {
        let x_off = p * in_d;
        let o_off = p * out_d;
        for i in 0..in_d {
            let xv = x[x_off + i];
            let w_off = i * out_d;
            for j in 0..out_d {
                out[o_off + j] += xv * w[w_off + j];
            }
        }
    }
    out
}

fn matmul_bwd(
    x: &[f32],
    dout: &[f32],
    t: usize,
    in_d: usize,
    w: &[f32],
    out_d: usize,
    dw: &mut [f32],
) -> Vec<f32> {
    let mut dx = vec![0.0_f32; t * in_d];
    for p in 0..t {
        let x_off = p * in_d;
        let o_off = p * out_d;
        for i in 0..in_d {
            let xv = x[x_off + i];
            let w_off = i * out_d;
            let mut acc = 0.0_f32;
            for j in 0..out_d {
                let dy = dout[o_off + j];
                dw[w_off + j] += xv * dy;
                acc += dy * w[w_off + j];
            }
            dx[x_off + i] = acc;
        }
    }
    dx
}

fn add_bias_seq(x: &mut [f32], t: usize, bias: &[f32]) {
    let d = bias.len();
    for p in 0..t {
        let off = p * d;
        for j in 0..d {
            x[off + j] += bias[j];
        }
    }
}

fn add_vec(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(&x, &y)| x + y).collect()
}

fn project_vocab(h: &[f32], t: usize, embed: &[f32]) -> Vec<f32> {
    let mut logits = vec![0.0_f32; t * VOCAB_SIZE];
    for p in 0..t {
        let h_off = p * D_MODEL;
        let l_off = p * VOCAB_SIZE;
        for v in 0..VOCAB_SIZE {
            let e_off = v * D_MODEL;
            let mut dot = 0.0_f32;
            for d in 0..D_MODEL {
                dot += h[h_off + d] * embed[e_off + d];
            }
            logits[l_off + v] = dot;
        }
    }
    logits
}

fn causal_mha_fwd(t: usize, q: &[f32], k: &[f32], v: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let scale = 1.0_f32 / det_sqrt(HEAD_DIM as f32);
    let mut probs = vec![0.0_f32; N_HEADS * t * t];
    let mut ctx = vec![0.0_f32; t * D_MODEL];
    for h in 0..N_HEADS {
        let h_off = h * HEAD_DIM;
        for i in 0..t {
            let row_off = (h * t + i) * t;
            let mut scores = vec![0.0_f32; i + 1];
            for j in 0..=i {
                let mut dot = 0.0_f32;
                for d in 0..HEAD_DIM {
                    dot += q[i * D_MODEL + h_off + d] * k[j * D_MODEL + h_off + d];
                }
                scores[j] = dot * scale;
            }
            softmax_in_place(&mut scores);
            probs[row_off..row_off + i + 1].copy_from_slice(&scores);
            for j in 0..=i {
                let p = scores[j];
                for d in 0..HEAD_DIM {
                    ctx[i * D_MODEL + h_off + d] += p * v[j * D_MODEL + h_off + d];
                }
            }
        }
    }
    (probs, ctx)
}

fn causal_mha_bwd(cache: &ForwardCache, dctx: &[f32]) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let t = cache.t;
    let scale = 1.0_f32 / det_sqrt(HEAD_DIM as f32);
    let mut dq = vec![0.0_f32; t * D_MODEL];
    let mut dk = vec![0.0_f32; t * D_MODEL];
    let mut dv = vec![0.0_f32; t * D_MODEL];
    for h in 0..N_HEADS {
        let h_off = h * HEAD_DIM;
        for i in 0..t {
            let row_off = (h * t + i) * t;
            let mut dp = vec![0.0_f32; i + 1];
            let mut dot_p_dp = 0.0_f32;
            for j in 0..=i {
                let p = cache.attn_probs[row_off + j];
                let mut g = 0.0_f32;
                for d in 0..HEAD_DIM {
                    let dc = dctx[i * D_MODEL + h_off + d];
                    dv[j * D_MODEL + h_off + d] += p * dc;
                    g += dc * cache.v[j * D_MODEL + h_off + d];
                }
                dp[j] = g;
                dot_p_dp += p * g;
            }
            for j in 0..=i {
                let p = cache.attn_probs[row_off + j];
                let ds = p * (dp[j] - dot_p_dp) * scale;
                for d in 0..HEAD_DIM {
                    dq[i * D_MODEL + h_off + d] += ds * cache.k[j * D_MODEL + h_off + d];
                    dk[j * D_MODEL + h_off + d] += ds * cache.q[i * D_MODEL + h_off + d];
                }
            }
        }
    }
    (dq, dk, dv)
}

// ------------------------------------------------------------------------------ training

/// One supervised rewrite training pair (original dirty shell -> purified POSIX shell).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RewritePair {
    /// Original shell script.
    pub original: String,
    /// Purified POSIX rewrite.
    pub purified: String,
}

/// Pinned bashrs-generated POSIX purification training corpus, strictly disjoint from
/// `selfplay_loop::heldout_tasks()` (`contracts/selfplay-codegen-v1.yaml`: `isolation`).
#[must_use]
#[contract("selfplay-codegen-v1", equation = "isolation")]
pub fn pinned_training_corpus() -> Vec<RewritePair> {
    let raw: [(&str, &str); 12] = [
        ("cat foo.txt | wc -l\n", "wc -l < foo.txt\n"),
        ("cat bar.log | wc -l\n", "wc -l < bar.log\n"),
        ("cat data.csv | grep ok\n", "grep ok data.csv\n"),
        ("cat notes.txt | grep err\n", "grep err notes.txt\n"),
        ("mkdir out\n", "mkdir -p out\n"),
        ("mkdir build\n", "mkdir -p build\n"),
        ("rm tmp.dat\n", "rm -f tmp.dat\n"),
        ("rm cache.bin\n", "rm -f cache.bin\n"),
        ("echo $x\n", "printf '%s\\n' \"$x\"\n"),
        ("echo $name\n", "printf '%s\\n' \"$name\"\n"),
        ("function greet() { echo hi; }\n", "greet() { echo hi; }\n"),
        ("# comment\necho ok  \n", "echo ok\n"),
    ];
    raw.into_iter()
        .map(|(original, purified)| RewritePair {
            original: original.to_string(),
            purified: purified.to_string(),
        })
        .collect()
}

fn encode_training_pair(pair: &RewritePair) -> Result<(Vec<u16>, usize), CodegenError> {
    let orig = tokenize(&pair.original);
    let pur = tokenize(&pair.purified);
    let total = 1 + orig.len() + 1 + pur.len() + 1;
    if total > MAX_SEQ_LEN {
        return Err(CodegenError::InvalidCorpus(format!(
            "pair exceeds MAX_SEQ_LEN ({total} > {MAX_SEQ_LEN})"
        )));
    }
    let sep_pos = 1 + orig.len();
    let mut seq = Vec::with_capacity(total);
    seq.push(TOK_BOS);
    seq.extend_from_slice(&orig);
    seq.push(TOK_SEP);
    seq.extend_from_slice(&pur);
    seq.push(TOK_EOS);
    Ok((seq, sep_pos))
}

/// Mean per-pair cross-entropy loss over target tokens (after `<SEP>` through `<EOS>`),
/// matching the exact objective minimized by [`train_codegen`].
///
/// # Errors
/// [`CodegenError::InvalidCorpus`] or forward-pass errors.
pub fn corpus_loss(
    model: &CodegenTransformer,
    corpus: &[RewritePair],
) -> Result<f32, CodegenError> {
    if corpus.is_empty() {
        return Err(CodegenError::InvalidCorpus("empty corpus".to_string()));
    }
    let mut sum_pair_loss = 0.0_f32;
    for pair in corpus {
        let (seq, sep_pos) = encode_training_pair(pair)?;
        let cache = model.forward_cached(&seq[..seq.len() - 1])?;
        let mut pair_loss = 0.0_f32;
        let target_count = (cache.t - sep_pos) as f32;
        for pos in sep_pos..cache.t {
            let target = seq[pos + 1] as usize;
            let off = pos * VOCAB_SIZE;
            let mut probs = cache.logits[off..off + VOCAB_SIZE].to_vec();
            softmax_in_place(&mut probs);
            pair_loss -= det_ln(probs[target]);
        }
        sum_pair_loss += pair_loss / target_count;
    }
    Ok(sum_pair_loss / (corpus.len() as f32))
}

fn lm_head_bwd(
    model: &CodegenTransformer,
    cache: &ForwardCache,
    seq: &[u16],
    sep_pos: usize,
    grads: &mut CodegenTransformer,
) -> Vec<f32> {
    let t = cache.t;
    let target_count = (t - sep_pos) as f32;
    let mut dlnf_out = vec![0.0_f32; t * D_MODEL];
    for pos in sep_pos..t {
        let target = seq[pos + 1] as usize;
        let l_off = pos * VOCAB_SIZE;
        let h_off = pos * D_MODEL;
        let mut probs = cache.logits[l_off..l_off + VOCAB_SIZE].to_vec();
        softmax_in_place(&mut probs);
        probs[target] -= 1.0_f32;
        for (v, &p) in probs.iter().enumerate() {
            let dl = p / target_count;
            if dl == 0.0 {
                continue;
            }
            let e_off = v * D_MODEL;
            for d in 0..D_MODEL {
                dlnf_out[h_off + d] += dl * model.embed[e_off + d];
                grads.embed[e_off + d] += dl * cache.lnf_out[h_off + d];
            }
        }
    }
    dlnf_out
}

fn accumulate_bias_grad(dout: &[f32], t: usize, dbias: &mut [f32]) {
    let dim = dbias.len();
    for p in 0..t {
        let off = p * dim;
        for d in 0..dim {
            dbias[d] += dout[off + d];
        }
    }
}

fn ffn_bwd(
    model: &CodegenTransformer,
    cache: &ForwardCache,
    dx2: &[f32],
    grads: &mut CodegenTransformer,
) -> Vec<f32> {
    let t = cache.t;
    accumulate_bias_grad(dx2, t, &mut grads.b2);
    let dff_act = matmul_bwd(
        &cache.ff_act,
        dx2,
        t,
        D_FF,
        &model.w2,
        D_MODEL,
        &mut grads.w2,
    );
    let dff_pre: Vec<f32> = cache
        .ff_pre
        .iter()
        .zip(&dff_act)
        .map(|(&pre, &da)| if pre > 0.0 { da } else { 0.0 })
        .collect();
    accumulate_bias_grad(&dff_pre, t, &mut grads.b1);
    let dln2_out = matmul_bwd(
        &cache.ln2_out,
        &dff_pre,
        t,
        D_MODEL,
        &model.w1,
        D_FF,
        &mut grads.w1,
    );
    let dx1_ff = ln_seq_bwd(
        &dln2_out,
        &cache.ln2_xhat,
        &cache.ln2_inv,
        &model.ln2_g,
        &mut grads.ln2_g,
        &mut grads.ln2_b,
    );
    add_vec(dx2, &dx1_ff)
}

fn backward_pair(
    model: &CodegenTransformer,
    seq: &[u16],
    sep_pos: usize,
    grads: &mut CodegenTransformer,
) -> Result<(), CodegenError> {
    let cache = model.forward_cached(&seq[..seq.len() - 1])?;
    let t = cache.t;
    let dlnf_out = lm_head_bwd(model, &cache, seq, sep_pos, grads);
    let dx2 = ln_seq_bwd(
        &dlnf_out,
        &cache.lnf_xhat,
        &cache.lnf_inv,
        &model.lnf_g,
        &mut grads.lnf_g,
        &mut grads.lnf_b,
    );
    let dx1 = ffn_bwd(model, &cache, &dx2, grads);

    // Attention backward (residual x1 = x0 + attn_proj).
    let dctx = matmul_bwd(
        &cache.attn_ctx,
        &dx1,
        t,
        D_MODEL,
        &model.wo,
        D_MODEL,
        &mut grads.wo,
    );
    let (dq, dk, dv) = causal_mha_bwd(&cache, &dctx);
    let dln1_q = matmul_bwd(
        &cache.ln1_out,
        &dq,
        t,
        D_MODEL,
        &model.wq,
        D_MODEL,
        &mut grads.wq,
    );
    let dln1_k = matmul_bwd(
        &cache.ln1_out,
        &dk,
        t,
        D_MODEL,
        &model.wk,
        D_MODEL,
        &mut grads.wk,
    );
    let dln1_v = matmul_bwd(
        &cache.ln1_out,
        &dv,
        t,
        D_MODEL,
        &model.wv,
        D_MODEL,
        &mut grads.wv,
    );
    let dln1_out: Vec<f32> = (0..t * D_MODEL)
        .map(|i| dln1_q[i] + dln1_k[i] + dln1_v[i])
        .collect();
    let dx0_attn = ln_seq_bwd(
        &dln1_out,
        &cache.ln1_xhat,
        &cache.ln1_inv,
        &model.ln1_g,
        &mut grads.ln1_g,
        &mut grads.ln1_b,
    );
    let dx0 = add_vec(&dx1, &dx0_attn);

    // Token + positional embedding backward.
    for (pos, &tok) in cache.tokens.iter().enumerate() {
        let e_off = (tok as usize) * D_MODEL;
        let p_off = pos * D_MODEL;
        for d in 0..D_MODEL {
            grads.embed[e_off + d] += dx0[p_off + d];
            grads.pos_embed[p_off + d] += dx0[p_off + d];
        }
    }
    Ok(())
}

fn ln_seq_bwd(
    dout: &[f32],
    xhat: &[f32],
    inv: &[f32],
    gamma: &[f32],
    dgamma: &mut [f32],
    dbeta: &mut [f32],
) -> Vec<f32> {
    let t = inv.len();
    let mut dx = vec![0.0_f32; t * D_MODEL];
    for (p, &iv) in inv.iter().enumerate().take(t) {
        let off = p * D_MODEL;
        let step_dx = layer_norm_bwd(
            &dout[off..off + D_MODEL],
            &xhat[off..off + D_MODEL],
            iv,
            gamma,
            dgamma,
            dbeta,
        );
        dx[off..off + D_MODEL].copy_from_slice(&step_dx);
    }
    dx
}

/// Deterministically train a [`CodegenTransformer`] from `(corpus, seed, steps)`
/// (`contracts/selfplay-codegen-v1.yaml`: `train`).
///
/// # Errors
/// [`CodegenError::InvalidCorpus`] if `corpus` is empty or any pair exceeds [`MAX_SEQ_LEN`].
#[contract("selfplay-codegen-v1", equation = "train")]
pub fn train_codegen(
    corpus: &[RewritePair],
    seed: u64,
    steps: usize,
) -> Result<CodegenTransformer, CodegenError> {
    if corpus.is_empty() {
        return Err(CodegenError::InvalidCorpus("empty corpus".to_string()));
    }
    let heldout = heldout_ids();
    for pair in corpus {
        let id = task_id_of(&pair.original);
        if heldout.contains(&id) {
            return Err(CodegenError::InvalidCorpus(format!(
                "held-out task {id} is forbidden in codegen training corpus"
            )));
        }
    }
    let encoded: Vec<(Vec<u16>, usize)> = corpus
        .iter()
        .map(encode_training_pair)
        .collect::<Result<_, _>>()?;
    let mut model = CodegenTransformer::new_deterministic(seed);
    let mut velocity = CodegenTransformer::zeros();
    let scale = 1.0_f32 / (encoded.len() as f32);
    for _ in 0..steps {
        let mut grads = CodegenTransformer::zeros();
        for (seq, sep_pos) in &encoded {
            backward_pair(&model, seq, *sep_pos, &mut grads)?;
        }
        model.apply_sgd_momentum(&grads, &mut velocity, TRAIN_LR * scale);
    }
    Ok(model)
}

// ------------------------------------------------------------------------------ inference

/// Deterministically propose a purified POSIX rewrite from `(model, script, seed)`
/// (`contracts/selfplay-codegen-v1.yaml`: `propose`).
///
/// # Errors
/// [`CodegenError::SequenceLength`] when the tokenized prompt exceeds [`MAX_PROMPT_TOKENS`],
/// [`CodegenError::NonFiniteLogits`] on overflow, [`CodegenError::UnterminatedGeneration`] when
/// `<EOS>` is not emitted within [`MAX_GEN_TOKENS`], or [`CodegenError::InvalidUtf8`] /
/// [`CodegenError::InvalidToken`] on malformed decode.
#[contract("selfplay-codegen-v1", equation = "propose")]
pub fn propose(
    model: &CodegenTransformer,
    script: &str,
    seed: u64,
) -> Result<String, CodegenError> {
    let prompt_toks = tokenize(script);
    if prompt_toks.len() + 2 > MAX_PROMPT_TOKENS {
        return Err(CodegenError::SequenceLength {
            len: prompt_toks.len() + 2,
            max: MAX_PROMPT_TOKENS,
        });
    }
    let mut seq = Vec::with_capacity(prompt_toks.len() + 2 + MAX_GEN_TOKENS);
    seq.push(TOK_BOS);
    seq.extend_from_slice(&prompt_toks);
    seq.push(TOK_SEP);
    let mut generated = Vec::with_capacity(MAX_GEN_TOKENS);
    // Mix seed into tie-breaking rotation so `propose` is a pure deterministic function of
    // (model, script, seed) while preserving greedy argmax on strictly distinct logits.
    let mut rng = SplitMix64::new(seed);
    let mut terminated = false;
    for _ in 0..MAX_GEN_TOKENS {
        if seq.len() >= MAX_SEQ_LEN {
            break;
        }
        let logits = model.forward_last_logits(&seq)?;
        let tie_start = (rng.next_u64() % (VOCAB_SIZE as u64)) as usize;
        let next_tok = argmax_with_tie_start(&logits, tie_start);
        if next_tok == TOK_EOS {
            terminated = true;
            break;
        }
        if next_tok < BYTE_OFFSET {
            return Err(CodegenError::InvalidToken(next_tok));
        }
        generated.push(next_tok);
        seq.push(next_tok);
    }
    if !terminated {
        return Err(CodegenError::UnterminatedGeneration(MAX_GEN_TOKENS));
    }
    detokenize(&generated)
}

fn argmax_with_tie_start(logits: &[f32], start: usize) -> u16 {
    let n = logits.len();
    let mut best_idx = start % n;
    let mut best_val = logits[best_idx];
    for step in 1..n {
        let idx = (start + step) % n;
        let v = logits[idx];
        if v > best_val {
            best_val = v;
            best_idx = idx;
        }
    }
    best_idx as u16
}

/// Load and verify the committed embedded codegen Transformer (`EMBEDDED_MODEL_BYTES`).
///
/// # Errors
/// [`CodegenError::InvalidModel`] if the embedded bytes fail verification.
pub fn embedded_model() -> Result<CodegenTransformer, CodegenError> {
    CodegenTransformer::from_bytes(EMBEDDED_MODEL_BYTES)
}

/// Summary of the GH-1265 held-out kill-criterion comparison between the embedded codegen model
/// and a rules-only baseline over `selfplay_loop::heldout_tasks()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldoutKillCriterion {
    /// Total number of held-out tasks evaluated (`HELDOUT_COUNT = 200`).
    pub total: usize,
    /// Number of held-out tasks where the codegen proposal passed all four oracle gates.
    pub model_verified: usize,
    /// Number of held-out tasks where the rules-only baseline passed all four oracle gates.
    pub rules_verified: usize,
}

impl HeldoutKillCriterion {
    /// True iff the codegen model's verified-rewrite count strictly exceeds the rules-only baseline
    /// (GH-1265 kill criterion).
    #[must_use]
    pub const fn beats_baseline(&self) -> bool {
        self.model_verified > self.rules_verified
    }
}

/// Evaluate the GH-1265 kill criterion over all 200 held-out tasks using the container oracle.
/// Both the rules-only baseline and the embedded codegen proposal are graded symmetrically
/// against each task's original script via `select_verified_rewrite`.
///
/// # Errors
/// [`CodegenError`] if the embedded model fails verification.
#[contract("selfplay-codegen-v1", equation = "kill_criterion")]
pub fn evaluate_heldout_kill_criterion(
    env: &crate::selfplay_loop::Environment<'_>,
    lint: crate::selfplay_loop::Lint<'_>,
    rules_only: &dyn Fn(&str) -> String,
    seed: u64,
) -> Result<HeldoutKillCriterion, CodegenError> {
    use crate::selfplay_loop::{heldout_tasks, select_verified_rewrite, LearnedDecision};
    let model = embedded_model()?;
    let tasks = heldout_tasks();
    let mut model_verified = 0_usize;
    let mut rules_verified = 0_usize;
    for task in &tasks {
        let baseline = rules_only(&task.script);
        if matches!(
            select_verified_rewrite(&task.script, &task.script, &baseline, env, lint),
            LearnedDecision::Accepted(_)
        ) {
            rules_verified += 1;
        }
        if let Ok(candidate) = propose(&model, &task.script, seed) {
            if matches!(
                select_verified_rewrite(&task.script, &task.script, &candidate, env, lint),
                LearnedDecision::Accepted(_)
            ) {
                model_verified += 1;
            }
        }
    }
    Ok(HeldoutKillCriterion {
        total: tasks.len(),
        model_verified,
        rules_verified,
    })
}

#[cfg(test)]
#[path = "selfplay_codegen_tests.rs"]
mod tests;
