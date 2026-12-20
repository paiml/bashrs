#![allow(clippy::needless_range_loop)] // Linear algebra code uses indexed loops for clarity
//! Pure-Rust CodeBERT encoder for WASM inference (WASM-004).
//!
//! Implements the RoBERTa/CodeBERT transformer encoder using only f32 operations.
//! No SIMD, no rayon, no external ML libraries — compiles to wasm32-unknown-unknown.
//!
//! Architecture: token_ids → Embedding + Position → LayerNorm → 12×EncoderBlock → [CLS]
//!
//! Weight format: int8 SafeTensors with per-tensor `__scale` factors (from WASM-002).

use safetensors::SafeTensors;

// === Constants (CodeBERT/RoBERTa) ===

const HIDDEN_SIZE: usize = 768;
const NUM_HEADS: usize = 12;
const HEAD_DIM: usize = HIDDEN_SIZE / NUM_HEADS; // 64
const INTERMEDIATE_SIZE: usize = 3072;
const NUM_LAYERS: usize = 12;
const VOCAB_SIZE: usize = 50265;
const MAX_POSITION: usize = 514;
const LAYER_NORM_EPS: f32 = 1e-5;

// === Index arithmetic ===
//
// The index expressions of the forward pass are named so that the Kani harnesses at the end of this file
// prove the very functions the forward pass calls (contracts: wasm-codebert-encoder-v1,
// learned-position-embedding-v1, encoder-forward-v1, bidirectional-attention-v1).

/// RoBERTa byte tokens start at index 4 (0=<s>, 1=<pad>, 2=</s>, 3=<unk>).
const BYTE_TOKEN_BASE: u32 = 4;

/// Token id of one script byte (the byte-level fallback tokenizer).
fn byte_token(b: u8) -> u32 {
    u32::from(b) + BYTE_TOKEN_BASE
}

/// Row of the word-embedding table read for token `tok`; an id past the vocabulary reads the last row.
fn token_index(tok: u32) -> usize {
    (tok as usize).min(VOCAB_SIZE - 1)
}

/// Row of the position-embedding table read for sequence position `i`; a position past the table reads the
/// last row.
fn position_index(i: usize) -> usize {
    i.min(MAX_POSITION - 1)
}

/// Offset of element `col` of row `row` in a row-major table (or hidden-state buffer) of `HIDDEN_SIZE` columns.
fn row_offset(row: usize, col: usize) -> usize {
    row * HIDDEN_SIZE + col
}

/// Offset of element `d` of head `h` in the query, key or value vector of position `pos`.
fn head_offset(pos: usize, h: usize, d: usize) -> usize {
    row_offset(pos, h * HEAD_DIM + d)
}

/// Offset of the score of query `i` against key `j` in one head's `seq_len * seq_len` score matrix. Row `i`
/// holds one slot for every key position `j in 0..seq_len`: the future ones as well as the past ones.
fn score_index(i: usize, j: usize, seq_len: usize) -> usize {
    i * seq_len + j
}

// === Math primitives ===

/// GELU activation (tanh approximation matching PyTorch).
fn gelu(x: f32) -> f32 {
    let coeff = 0.044715_f32;
    let sqrt_2_over_pi = 0.797_884_6_f32;
    let inner = sqrt_2_over_pi * (x + coeff * x * x * x);
    0.5 * x * (1.0 + inner.tanh())
}

/// In-place softmax over a slice.
fn softmax(x: &mut [f32]) {
    let max = x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0_f32;
    for v in x.iter_mut() {
        *v = (*v - max).exp();
        sum += *v;
    }
    if sum > 0.0 {
        for v in x.iter_mut() {
            *v /= sum;
        }
    }
}

/// Layer normalization: x = gamma * (x - mean) / sqrt(var + eps) + beta.
fn layer_norm(x: &mut [f32], gamma: &[f32], beta: &[f32]) {
    let n = x.len();
    let mean = x.iter().sum::<f32>() / n as f32;
    let var = x.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / n as f32;
    let inv_std = 1.0 / (var + LAYER_NORM_EPS).sqrt();
    for i in 0..n {
        x[i] = gamma[i] * (x[i] - mean) * inv_std + beta[i];
    }
}

/// Dequantize int8 data with per-tensor scale: i8 * scale → f32.
fn dequantize_i8(data: &[u8], scale: f32) -> Vec<f32> {
    data.iter().map(|&b| (b as i8) as f32 * scale).collect()
}

// === Weight structures ===

struct Linear {
    weight: Vec<f32>, // [out_features, in_features] row-major
    bias: Vec<f32>,   // [out_features]
    out_features: usize,
    in_features: usize,
}

impl Linear {
    /// Forward: output[i] = bias[i] + sum_j(weight[i,j] * input[j]).
    #[allow(dead_code)] // Used in tests and as reference implementation
    fn forward(&self, input: &[f32]) -> Vec<f32> {
        let mut output = vec![0.0_f32; self.out_features];
        for i in 0..self.out_features {
            let mut sum = self.bias[i];
            let row = &self.weight[i * self.in_features..(i + 1) * self.in_features];
            for j in 0..self.in_features {
                sum += row[j] * input[j];
            }
            output[i] = sum;
        }
        output
    }

    /// Batched forward: input is [batch, in_features], output is [batch, out_features].
    fn forward_batched(&self, input: &[f32], batch: usize) -> Vec<f32> {
        let mut output = vec![0.0_f32; batch * self.out_features];
        for b in 0..batch {
            let inp = &input[b * self.in_features..(b + 1) * self.in_features];
            let out = &mut output[b * self.out_features..(b + 1) * self.out_features];
            for i in 0..self.out_features {
                let mut sum = self.bias[i];
                let row = &self.weight[i * self.in_features..(i + 1) * self.in_features];
                for j in 0..self.in_features {
                    sum += row[j] * inp[j];
                }
                out[i] = sum;
            }
        }
        output
    }
}

struct LayerNormParams {
    gamma: Vec<f32>,
    beta: Vec<f32>,
}

struct EncoderLayer {
    q_proj: Linear,
    k_proj: Linear,
    v_proj: Linear,
    o_proj: Linear,
    attn_ln: LayerNormParams,
    ffn_up: Linear,
    ffn_down: Linear,
    ffn_ln: LayerNormParams,
}

/// Scaled dot-product multi-head attention (bidirectional, no causal mask).
fn multi_head_attention(q: &[f32], k: &[f32], v: &[f32], seq_len: usize) -> Vec<f32> {
    let scale = 1.0 / (HEAD_DIM as f32).sqrt();
    let mut output = vec![0.0_f32; seq_len * HIDDEN_SIZE];

    for h in 0..NUM_HEADS {
        let mut scores = vec![0.0_f32; seq_len * seq_len];
        for i in 0..seq_len {
            for j in 0..seq_len {
                let mut dot = 0.0_f32;
                for d in 0..HEAD_DIM {
                    dot += q[head_offset(i, h, d)] * k[head_offset(j, h, d)];
                }
                scores[score_index(i, j, seq_len)] = dot * scale;
            }
        }

        for i in 0..seq_len {
            softmax(&mut scores[score_index(i, 0, seq_len)..score_index(i, seq_len, seq_len)]);
        }

        for i in 0..seq_len {
            for d in 0..HEAD_DIM {
                let mut sum = 0.0_f32;
                for j in 0..seq_len {
                    sum += scores[score_index(i, j, seq_len)] * v[head_offset(j, h, d)];
                }
                output[head_offset(i, h, d)] = sum;
            }
        }
    }

    output
}

/// Add residual connection and apply LayerNorm per position.
fn residual_and_layer_norm(
    x: &[f32],
    residual: &[f32],
    ln: &LayerNormParams,
    seq_len: usize,
) -> Vec<f32> {
    let mut output = vec![0.0_f32; seq_len * HIDDEN_SIZE];
    for i in 0..seq_len {
        let offset = i * HIDDEN_SIZE;
        for j in 0..HIDDEN_SIZE {
            output[offset + j] = x[offset + j] + residual[offset + j];
        }
        layer_norm(
            &mut output[offset..offset + HIDDEN_SIZE],
            &ln.gamma,
            &ln.beta,
        );
    }
    output
}

impl EncoderLayer {
    /// Forward pass (post-norm RoBERTa architecture).
    ///
    /// h = LayerNorm(x + Attention(x))
    /// out = LayerNorm(h + FFN(h))
    fn forward(&self, x: &[f32], seq_len: usize) -> Vec<f32> {
        // Self-attention
        let q = self.q_proj.forward_batched(x, seq_len);
        let k = self.k_proj.forward_batched(x, seq_len);
        let v = self.v_proj.forward_batched(x, seq_len);
        let attn_output = multi_head_attention(&q, &k, &v, seq_len);
        let projected = self.o_proj.forward_batched(&attn_output, seq_len);
        let hidden = residual_and_layer_norm(x, &projected, &self.attn_ln, seq_len);

        // Feed-forward network
        let up = self.ffn_up.forward_batched(&hidden, seq_len);
        let activated: Vec<f32> = up.iter().map(|&x| gelu(x)).collect();
        let down = self.ffn_down.forward_batched(&activated, seq_len);
        residual_and_layer_norm(&hidden, &down, &self.ffn_ln, seq_len)
    }
}

/// Complete CodeBERT encoder for WASM inference.
pub struct WasmEncoder {
    word_embeddings: Vec<f32>,       // [VOCAB_SIZE, HIDDEN_SIZE]
    position_embeddings: Vec<f32>,   // [MAX_POSITION, HIDDEN_SIZE]
    token_type_embeddings: Vec<f32>, // [1, HIDDEN_SIZE]
    embed_ln: LayerNormParams,
    layers: Vec<EncoderLayer>,
}

impl WasmEncoder {
    /// Load encoder from int8 SafeTensors bytes.
    ///
    /// Dequantizes all weights to f32 during loading.
    pub fn from_safetensors_bytes(data: &[u8]) -> Result<Self, String> {
        let tensors =
            SafeTensors::deserialize(data).map_err(|e| format!("SafeTensors parse error: {e}"))?;

        let load = |name: &str| -> Result<Vec<f32>, String> {
            let tensor = tensors
                .tensor(name)
                .map_err(|e| format!("Missing tensor {name}: {e}"))?;
            let scale_name = format!("{name}.__scale");
            let scale_tensor = tensors
                .tensor(&scale_name)
                .map_err(|e| format!("Missing scale {scale_name}: {e}"))?;
            let scale_bytes: [u8; 4] = scale_tensor.data().try_into().map_err(|_| {
                format!(
                    "Scale {scale_name} must be 4 bytes (f32), got {}",
                    scale_tensor.data().len()
                )
            })?;
            let scale = f32::from_le_bytes(scale_bytes);
            if !scale.is_finite() {
                return Err(format!("Scale {scale_name} must be finite, got {scale}"));
            }
            Ok(dequantize_i8(tensor.data(), scale))
        };
        // A tensor whose length is not the shape its layer uses would be indexed past its
        // end by `forward`, so it is rejected here, at load (#979 pattern, per-layer tensors).
        let load_sized = |name: &str, expected: usize| -> Result<Vec<f32>, String> {
            let values = load(name)?;
            if values.len() != expected {
                return Err(format!(
                    "{name} has {} values, expected {expected}",
                    values.len()
                ));
            }
            Ok(values)
        };

        let word_embeddings = load("embeddings.word_embeddings.weight")?;
        if word_embeddings.len() != VOCAB_SIZE * HIDDEN_SIZE {
            return Err(format!(
                "embeddings.word_embeddings.weight has {} values, expected {}",
                word_embeddings.len(),
                VOCAB_SIZE * HIDDEN_SIZE
            ));
        }
        let position_embeddings = load("embeddings.position_embeddings.weight")?;
        if position_embeddings.len() != MAX_POSITION * HIDDEN_SIZE {
            return Err(format!(
                "embeddings.position_embeddings.weight has {} values, expected {}",
                position_embeddings.len(),
                MAX_POSITION * HIDDEN_SIZE
            ));
        }
        // `forward` adds token_type row 0 and applies the embedding LN over HIDDEN_SIZE (#985).
        let token_type_embeddings =
            load_sized("embeddings.token_type_embeddings.weight", HIDDEN_SIZE)?;
        let embed_ln = LayerNormParams {
            gamma: load_sized("embeddings.LayerNorm.weight", HIDDEN_SIZE)?,
            beta: load_sized("embeddings.LayerNorm.bias", HIDDEN_SIZE)?,
        };

        let mut layers = Vec::with_capacity(NUM_LAYERS);
        for i in 0..NUM_LAYERS {
            let p = format!("encoder.layer.{i}");
            let attn_w = HIDDEN_SIZE * HIDDEN_SIZE;
            let ffn_w = INTERMEDIATE_SIZE * HIDDEN_SIZE;
            let layer = EncoderLayer {
                q_proj: Linear {
                    weight: load_sized(&format!("{p}.attention.self.query.weight"), attn_w)?,
                    bias: load_sized(&format!("{p}.attention.self.query.bias"), HIDDEN_SIZE)?,
                    out_features: HIDDEN_SIZE,
                    in_features: HIDDEN_SIZE,
                },
                k_proj: Linear {
                    weight: load_sized(&format!("{p}.attention.self.key.weight"), attn_w)?,
                    bias: load_sized(&format!("{p}.attention.self.key.bias"), HIDDEN_SIZE)?,
                    out_features: HIDDEN_SIZE,
                    in_features: HIDDEN_SIZE,
                },
                v_proj: Linear {
                    weight: load_sized(&format!("{p}.attention.self.value.weight"), attn_w)?,
                    bias: load_sized(&format!("{p}.attention.self.value.bias"), HIDDEN_SIZE)?,
                    out_features: HIDDEN_SIZE,
                    in_features: HIDDEN_SIZE,
                },
                o_proj: Linear {
                    weight: load_sized(&format!("{p}.attention.output.dense.weight"), attn_w)?,
                    bias: load_sized(&format!("{p}.attention.output.dense.bias"), HIDDEN_SIZE)?,
                    out_features: HIDDEN_SIZE,
                    in_features: HIDDEN_SIZE,
                },
                attn_ln: LayerNormParams {
                    gamma: load_sized(
                        &format!("{p}.attention.output.LayerNorm.weight"),
                        HIDDEN_SIZE,
                    )?,
                    beta: load_sized(&format!("{p}.attention.output.LayerNorm.bias"), HIDDEN_SIZE)?,
                },
                ffn_up: Linear {
                    weight: load_sized(&format!("{p}.intermediate.dense.weight"), ffn_w)?,
                    bias: load_sized(&format!("{p}.intermediate.dense.bias"), INTERMEDIATE_SIZE)?,
                    out_features: INTERMEDIATE_SIZE,
                    in_features: HIDDEN_SIZE,
                },
                ffn_down: Linear {
                    weight: load_sized(&format!("{p}.output.dense.weight"), ffn_w)?,
                    bias: load_sized(&format!("{p}.output.dense.bias"), HIDDEN_SIZE)?,
                    out_features: HIDDEN_SIZE,
                    in_features: INTERMEDIATE_SIZE,
                },
                ffn_ln: LayerNormParams {
                    gamma: load_sized(&format!("{p}.output.LayerNorm.weight"), HIDDEN_SIZE)?,
                    beta: load_sized(&format!("{p}.output.LayerNorm.bias"), HIDDEN_SIZE)?,
                },
            };
            layers.push(layer);
        }

        Ok(Self {
            word_embeddings,
            position_embeddings,
            token_type_embeddings,
            embed_ln,
            layers,
        })
    }

    /// Forward pass: token_ids → hidden states [seq_len, HIDDEN_SIZE].
    pub fn forward(&self, token_ids: &[u32]) -> Vec<f32> {
        let seq_len = token_ids.len();
        let mut hidden = vec![0.0_f32; seq_len * HIDDEN_SIZE];

        // Combine embeddings: word + position + token_type
        for (i, &tok) in token_ids.iter().enumerate() {
            let tok_idx = token_index(tok);
            let pos_idx = position_index(i);
            let offset = row_offset(i, 0);
            for j in 0..HIDDEN_SIZE {
                hidden[offset + j] = self.word_embeddings[row_offset(tok_idx, j)]
                    + self.position_embeddings[row_offset(pos_idx, j)]
                    + self.token_type_embeddings[j]; // type 0 for all tokens
            }
        }

        // Embedding LayerNorm
        for i in 0..seq_len {
            let offset = i * HIDDEN_SIZE;
            layer_norm(
                &mut hidden[offset..offset + HIDDEN_SIZE],
                &self.embed_ln.gamma,
                &self.embed_ln.beta,
            );
        }

        // Encoder layers
        for layer in &self.layers {
            hidden = layer.forward(&hidden, seq_len);
        }

        hidden
    }

    /// Extract [CLS] embedding (position 0), the summary representation for classification.
    pub fn cls_embedding(&self, token_ids: &[u32]) -> Vec<f32> {
        let hidden = self.forward(token_ids);
        hidden[..HIDDEN_SIZE].to_vec()
    }
}

/// MLP probe weights for binary classification (safe/unsafe).
pub struct MlpProbe {
    w1: Vec<f32>, // [hidden, HIDDEN_SIZE]
    b1: Vec<f32>, // [hidden]
    w2: Vec<f32>, // [2, hidden]
    b2: Vec<f32>, // [2]
    hidden: usize,
}

impl MlpProbe {
    /// Load MLP probe from JSON bytes.
    ///
    /// Expected format: `{"w1": [...], "b1": [...], "w2": [...], "b2": [...], "hidden_size": 768, "mlp_hidden": 32, "num_classes": 2}`
    pub fn from_json(data: &[u8]) -> Result<Self, String> {
        let v: serde_json::Value =
            serde_json::from_slice(data).map_err(|e| format!("Probe JSON parse: {e}"))?;

        let hidden = v["mlp_hidden"].as_u64().ok_or("missing mlp_hidden")? as usize;

        let w1: Vec<f32> = v["w1"]
            .as_array()
            .ok_or("missing w1")?
            .iter()
            .filter_map(|x| x.as_f64().map(|f| f as f32))
            .collect();
        let b1: Vec<f32> = v["b1"]
            .as_array()
            .ok_or("missing b1")?
            .iter()
            .filter_map(|x| x.as_f64().map(|f| f as f32))
            .collect();
        let w2: Vec<f32> = v["w2"]
            .as_array()
            .ok_or("missing w2")?
            .iter()
            .filter_map(|x| x.as_f64().map(|f| f as f32))
            .collect();
        let b2: Vec<f32> = v["b2"]
            .as_array()
            .ok_or("missing b2")?
            .iter()
            .filter_map(|x| x.as_f64().map(|f| f as f32))
            .collect();

        Ok(Self {
            w1,
            b1,
            w2,
            b2,
            hidden,
        })
    }

    /// Forward pass: embedding → Linear → ReLU → Linear → sigmoid → (label, confidence).
    pub fn classify(&self, embedding: &[f32]) -> (u8, f64) {
        let input_dim = embedding.len();

        // Layer 1: hidden = ReLU(W1 @ embedding + b1)
        let mut hidden = vec![0.0_f32; self.hidden];
        for i in 0..self.hidden {
            let mut sum = self.b1[i];
            for j in 0..input_dim {
                sum += self.w1[i * input_dim + j] * embedding[j];
            }
            hidden[i] = sum.max(0.0); // ReLU
        }

        // Layer 2: logits = W2 @ hidden + b2
        let mut logits = [0.0_f32; 2];
        for i in 0..2 {
            let mut sum = self.b2[i];
            for j in 0..self.hidden {
                sum += self.w2[i * self.hidden + j] * hidden[j];
            }
            logits[i] = sum;
        }

        // Sigmoid on logit difference
        let prob_unsafe = sigmoid(logits[1] - logits[0]);
        let label = u8::from(prob_unsafe > 0.5);
        let confidence = if label == 1 {
            f64::from(prob_unsafe)
        } else {
            f64::from(1.0 - prob_unsafe)
        };
        (label, confidence)
    }
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// Simple whitespace tokenizer for WASM (no BPE vocab files needed).
///
/// Converts each byte to its token ID. This matches the fallback tokenizer
/// used in the CLI when BPE files are unavailable.
pub fn simple_tokenize(script: &str, max_len: usize) -> Vec<u32> {
    let mut tokens = Vec::with_capacity(max_len.min(512));
    tokens.push(0); // <s> BOS token

    // Byte-level tokenization (matching RoBERTa byte encoder)
    for &b in script.as_bytes() {
        if tokens.len() >= max_len - 1 {
            break;
        }
        // RoBERTa byte tokens start at index 4 (0=<s>, 1=<pad>, 2=</s>, 3=<unk>)
        tokens.push(byte_token(b));
    }

    tokens.push(2); // </s> EOS token
    tokens
}

/// Classification result from CodeBERT + MLP probe.
pub struct ClassificationResult {
    pub label: u8,       // 0=safe, 1=unsafe
    pub confidence: f64, // 0.0-1.0
}

/// Run full CodeBERT classification pipeline.
///
/// 1. Tokenize script (simple byte-level)
/// 2. Run encoder forward pass → [CLS] embedding
/// 3. Apply MLP probe → (label, confidence)
pub fn classify_with_codebert(
    encoder: &WasmEncoder,
    probe: &MlpProbe,
    script: &str,
) -> ClassificationResult {
    let tokens = simple_tokenize(script, 128);
    let cls = encoder.cls_embedding(&tokens);
    let (label, confidence) = probe.classify(&cls);
    ClassificationResult { label, confidence }
}

#[cfg(test)]
#[path = "wasm_encoder_tests_gelu_zero.rs"]
mod tests_ext;

#[cfg(test)]
#[path = "wasm_encoder_tests_layer_len.rs"]
mod tests_layer_len;

#[cfg(test)]
#[path = "wasm_encoder_tests_tokenize.rs"]
mod tests_tokenize;

#[cfg(test)]
#[path = "wasm_encoder_tests_probe_json.rs"]
mod tests_probe_json;

#[cfg(test)]
mod tests_residual_layer_norm {
    use super::*;

    fn unit_layer_norm() -> LayerNormParams {
        LayerNormParams {
            gamma: vec![1.0; HIDDEN_SIZE],
            beta: vec![0.0; HIDDEN_SIZE],
        }
    }

    /// The residual is added before normalizing. With x = 0 and residual alternating +1 and -1
    /// (mean 0, variance 1), the output is about +1 at even indices and -1 at odd ones.
    #[test]
    fn test_residual_and_layer_norm_adds_residual_before_normalizing() {
        let x = vec![0.0_f32; HIDDEN_SIZE];
        let residual: Vec<f32> = (0..HIDDEN_SIZE)
            .map(|j| if j % 2 == 0 { 1.0 } else { -1.0 })
            .collect();
        let out = residual_and_layer_norm(&x, &residual, &unit_layer_norm(), 1);
        assert_eq!(out.len(), HIDDEN_SIZE);
        assert!(out[0] > 0.99 && out[0] < 1.01, "got {}", out[0]);
        assert!(out[1] < -0.99 && out[1] > -1.01, "got {}", out[1]);
    }

    /// Each position is normalized over its own slice. Position 1 is constant (variance 0), so
    /// it comes out as zeros, and position 0's spread must not leak into it.
    #[test]
    fn test_residual_and_layer_norm_positions_are_independent() {
        let mut x = vec![0.0_f32; 2 * HIDDEN_SIZE];
        for v in &mut x[HIDDEN_SIZE..] {
            *v = 5.0;
        }
        let mut residual = vec![0.0_f32; 2 * HIDDEN_SIZE];
        for (j, v) in residual[..HIDDEN_SIZE].iter_mut().enumerate() {
            *v = if j % 2 == 0 { 1.0 } else { -1.0 };
        }
        let out = residual_and_layer_norm(&x, &residual, &unit_layer_norm(), 2);
        assert_eq!(out.len(), 2 * HIDDEN_SIZE);
        assert!(out[0] > 0.99, "got {}", out[0]);
        assert!(
            out[HIDDEN_SIZE..].iter().all(|v| v.abs() < 1e-3),
            "constant position must normalize to zero"
        );
    }
}

#[cfg(test)]
mod tests_multi_head_attention {
    use super::*;

    /// With one position the only softmax weight is 1, so each output equals its value row.
    /// Values are j * 0.001 across all 768 dimensions.
    #[test]
    fn test_multi_head_attention_single_position_returns_value() {
        let q = vec![0.5_f32; HIDDEN_SIZE];
        let k = vec![0.5_f32; HIDDEN_SIZE];
        let v: Vec<f32> = (0..HIDDEN_SIZE).map(|j| j as f32 * 0.001).collect();
        let out = multi_head_attention(&q, &k, &v, 1);
        assert_eq!(out.len(), HIDDEN_SIZE);
        for (j, (o, e)) in out.iter().zip(&v).enumerate() {
            assert!((o - e).abs() < 1e-6, "index {j}: got {o}, want {e}");
        }
    }

    /// Zero queries give all-zero scores, so each position takes the plain mean of the two value
    /// rows. Value rows are all 1.0 and all 3.0, so every output is 2.0.
    #[test]
    fn test_multi_head_attention_zero_query_averages_values() {
        let q = vec![0.0_f32; 2 * HIDDEN_SIZE];
        let k = vec![0.7_f32; 2 * HIDDEN_SIZE];
        let mut v = vec![1.0_f32; HIDDEN_SIZE];
        v.extend(vec![3.0_f32; HIDDEN_SIZE]);
        let out = multi_head_attention(&q, &k, &v, 2);
        assert_eq!(out.len(), 2 * HIDDEN_SIZE);
        assert!(
            out.iter().all(|x| (x - 2.0).abs() < 1e-5),
            "got {:?}",
            &out[..4]
        );
    }

    /// Queries of all 1.0 and keys of 0.0 and 1.0 give raw dot products 0 and 64 per head.
    /// Scaled by 1/sqrt(64) = 1/8 they are 0 and 8, so row 0 puts weight e^8/(1+e^8) on the
    /// second value row, which is all 1.0. Without the scale the weight is about 1.0.
    #[test]
    fn test_multi_head_attention_scaled_dot_product_weights() {
        let q = vec![1.0_f32; 2 * HIDDEN_SIZE];
        let mut k = vec![0.0_f32; HIDDEN_SIZE];
        k.extend(vec![1.0_f32; HIDDEN_SIZE]);
        let mut v = vec![0.0_f32; HIDDEN_SIZE];
        v.extend(vec![1.0_f32; HIDDEN_SIZE]);
        let out = multi_head_attention(&q, &k, &v, 2);
        let want = 1.0 / (1.0 + (-8.0_f32).exp());
        assert!((out[0] - want).abs() < 1e-4, "got {}, want {want}", out[0]);
        assert!(
            (out[HIDDEN_SIZE - 1] - want).abs() < 1e-4,
            "last dimension of row 0: got {}, want {want}",
            out[HIDDEN_SIZE - 1]
        );
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    /// learned-position-embedding-v1, "Position in range": for every sequence position the row that
    /// `forward` reads from the position table exists, and the last element read is inside the table.
    #[kani::proof]
    fn verify_position_index_in_table() {
        let i: usize = kani::any();
        let col: usize = kani::any();
        kani::assume(col < HIDDEN_SIZE);
        let row = position_index(i);
        assert!(row < MAX_POSITION);
        assert!(row_offset(row, col) < MAX_POSITION * HIDDEN_SIZE);
        // A position inside the table reads its own row.
        if i < MAX_POSITION {
            assert!(row == i);
        }
    }

    /// wasm-codebert-encoder-v1 (input side): every byte the fallback tokenizer turns into a token id reads
    /// a word-embedding row inside the vocabulary, and an id past the vocabulary is clamped to the last row.
    #[kani::proof]
    fn verify_token_index_in_vocab() {
        let b: u8 = kani::any();
        let tok = byte_token(b);
        assert!(tok >= BYTE_TOKEN_BASE);
        assert!((tok as usize) < VOCAB_SIZE);
        assert!(token_index(tok) == tok as usize);

        let any_tok: u32 = kani::any();
        let col: usize = kani::any();
        kani::assume(col < HIDDEN_SIZE);
        let row = token_index(any_tok);
        assert!(row < VOCAB_SIZE);
        assert!(row_offset(row, col) < VOCAB_SIZE * HIDDEN_SIZE);
    }

    /// encoder-forward-v1, "Shape preservation": every hidden-state element `forward` writes and every
    /// query, key or value element attention reads sits inside a `seq_len * HIDDEN_SIZE` buffer, and the
    /// head slices tile the hidden dimension (`NUM_HEADS * HEAD_DIM == HIDDEN_SIZE`).
    #[kani::proof]
    fn verify_hidden_offsets_in_shape() {
        let seq_len: usize = kani::any();
        let pos: usize = kani::any();
        let h: usize = kani::any();
        let d: usize = kani::any();
        kani::assume(seq_len <= 1 << 20);
        kani::assume(pos < seq_len);
        kani::assume(h < NUM_HEADS);
        kani::assume(d < HEAD_DIM);
        assert!(NUM_HEADS * HEAD_DIM == HIDDEN_SIZE);
        assert!(head_offset(pos, h, d) < seq_len * HIDDEN_SIZE);
    }

    /// bidirectional-attention-v1, "Full attention density": row `i` of the score matrix has one distinct,
    /// in-range slot for every key position, future ones included, and its softmax range is exactly that row.
    #[kani::proof]
    fn verify_score_row_covers_every_key() {
        let seq_len: usize = kani::any();
        let i: usize = kani::any();
        let j: usize = kani::any();
        let j2: usize = kani::any();
        kani::assume(seq_len <= MAX_POSITION);
        kani::assume(i < seq_len && j < seq_len && j2 < seq_len);
        assert!(score_index(i, j, seq_len) < seq_len * seq_len);
        // The row slice handed to softmax starts at its first slot and ends one past its last.
        assert!(score_index(i, 0, seq_len) <= score_index(i, j, seq_len));
        assert!(score_index(i, j, seq_len) < score_index(i, seq_len, seq_len));
        assert!(score_index(i, seq_len, seq_len) == score_index(i + 1, 0, seq_len));
        // Distinct keys have distinct slots, so no key (past or future) shares or loses a slot.
        if j != j2 {
            assert!(score_index(i, j, seq_len) != score_index(i, j2, seq_len));
        }
    }
}
