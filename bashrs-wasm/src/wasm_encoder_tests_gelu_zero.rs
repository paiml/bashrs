#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::*; // the file is `mod tests_ext` inside wasm_encoder.rs (#233 orphan-fragment class)

    #[test]
    fn test_gelu_zero() {
        assert!((gelu(0.0) - 0.0).abs() < 1e-6);
    }

    #[test]
    fn test_gelu_positive() {
        let val = gelu(1.0);
        assert!(val > 0.8 && val < 1.0, "gelu(1.0) = {val}");
    }

    #[test]
    fn test_softmax_uniform() {
        let mut x = vec![1.0, 1.0, 1.0];
        softmax(&mut x);
        for v in &x {
            assert!((v - 1.0 / 3.0).abs() < 1e-5);
        }
    }

    #[test]
    fn test_softmax_sums_to_one() {
        let mut x = vec![1.0, 2.0, 3.0];
        softmax(&mut x);
        let sum: f32 = x.iter().sum();
        assert!((sum - 1.0).abs() < 1e-5);
    }

    /// `softmax` subtracts the row max before `exp`, so a large common offset must not overflow.
    /// Without that subtraction, exp(1000) is inf and every output is NaN.
    #[test]
    fn test_softmax_large_equal_inputs_stay_finite() {
        let mut x = vec![1000.0, 1000.0];
        softmax(&mut x);
        assert!((x[0] - 0.5).abs() < 1e-6, "got {x:?}");
        assert!((x[1] - 0.5).abs() < 1e-6, "got {x:?}");
    }

    /// Two distinct inputs get the exact ratio of e^x: softmax([0, 1]) = [1/(1+e), e/(1+e)].
    #[test]
    fn test_softmax_two_values_exact_ratio() {
        let mut x = vec![0.0, 1.0];
        softmax(&mut x);
        let e = std::f32::consts::E;
        assert!((x[0] - 1.0 / (1.0 + e)).abs() < 1e-6, "got {x:?}");
        assert!((x[1] - e / (1.0 + e)).abs() < 1e-6, "got {x:?}");
    }

    #[test]
    fn test_layer_norm() {
        let mut x = vec![1.0, 2.0, 3.0, 4.0];
        let gamma = vec![1.0; 4];
        let beta = vec![0.0; 4];
        layer_norm(&mut x, &gamma, &beta);
        // Mean should be ~0, variance ~1
        let mean: f32 = x.iter().sum::<f32>() / 4.0;
        assert!(mean.abs() < 1e-5, "mean = {mean}");
    }

    /// `layer_norm` applies gamma and beta after normalizing. For [1, 3] (mean 2, variance 1)
    /// the normalized values are -1 and +1 up to the eps term, so gamma [2, 3] and beta [1, -1]
    /// give [1 - 2, -1 + 3] = [-1, 2] within 1e-4.
    #[test]
    fn test_layer_norm_applies_gamma_and_beta() {
        let mut x = vec![1.0, 3.0];
        layer_norm(&mut x, &[2.0, 3.0], &[1.0, -1.0]);
        assert!((x[0] - (-1.0)).abs() < 1e-4, "got {x:?}");
        assert!((x[1] - 2.0).abs() < 1e-4, "got {x:?}");
    }

    #[test]
    fn test_sigmoid_bounds() {
        assert!((sigmoid(0.0) - 0.5).abs() < 1e-6);
        assert!(sigmoid(10.0) > 0.99);
        assert!(sigmoid(-10.0) < 0.01);
    }

    #[test]
    fn test_linear_forward() {
        let linear = Linear {
            weight: vec![1.0, 0.0, 0.0, 1.0], // 2x2 identity
            bias: vec![0.5, -0.5],
            out_features: 2,
            in_features: 2,
        };
        let output = linear.forward(&[3.0, 4.0]);
        assert!((output[0] - 3.5).abs() < 1e-5);
        assert!((output[1] - 3.5).abs() < 1e-5);
    }

    #[test]
    fn test_simple_tokenize() {
        let tokens = simple_tokenize("echo hi", 128);
        assert_eq!(tokens[0], 0); // BOS
        assert_eq!(*tokens.last().unwrap(), 2); // EOS
        assert_eq!(tokens.len(), 9); // BOS + 7 bytes + EOS
    }

    #[test]
    fn test_simple_tokenize_truncation() {
        let long = "x".repeat(1000);
        let tokens = simple_tokenize(&long, 128);
        assert_eq!(tokens.len(), 128); // truncated to max_len
        assert_eq!(tokens[0], 0);
        assert_eq!(*tokens.last().unwrap(), 2);
    }

    #[test]
    fn test_dequantize_i8() {
        let data: Vec<u8> = vec![127, 0, 128]; // i8: 127, 0, -128
        let result = dequantize_i8(&data, 0.01);
        assert!((result[0] - 1.27).abs() < 1e-5);
        assert!((result[1] - 0.0).abs() < 1e-5);
        assert!((result[2] - (-1.28)).abs() < 1e-5);
    }

    #[test]
    fn test_mlp_probe_classify() {
        // Tiny probe: 2-dim input → 2-dim hidden → 2-dim output
        let probe = MlpProbe {
            w1: vec![1.0, 0.0, 0.0, 1.0], // identity
            b1: vec![0.0, 0.0],
            w2: vec![1.0, 0.0, 0.0, 1.0], // identity
            b2: vec![0.0, 0.0],
            hidden: 2,
        };
        let embedding = vec![0.5, 1.5]; // class 1 logit > class 0
        let (label, confidence) = probe.classify(&embedding);
        assert_eq!(label, 1); // unsafe (logit[1] > logit[0])
        assert!(confidence > 0.5);
    }

    #[test]
    fn test_encoder_from_safetensors_invalid() {
        let result = WasmEncoder::from_safetensors_bytes(b"invalid data");
        assert!(result.is_err());
    }

    /// #977: a `__scale` tensor shorter than 4 bytes must be an Err, not a panic.
    /// Builds a minimal SafeTensors blob: an 8-byte LE header length, a JSON header,
    /// then the data. The word embedding is one i8 byte; its scale has only 2 bytes.
    #[test]
    fn test_977_short_scale_returns_err() {
        let header = r#"{"embeddings.word_embeddings.weight":{"dtype":"I8","shape":[1],"data_offsets":[0,1]},"embeddings.word_embeddings.weight.__scale":{"dtype":"U8","shape":[2],"data_offsets":[1,3]}}"#;
        let mut blob = (header.len() as u64).to_le_bytes().to_vec();
        blob.extend_from_slice(header.as_bytes());
        blob.extend_from_slice(&[0x01, 0x00, 0x00]);
        let result = WasmEncoder::from_safetensors_bytes(&blob);
        assert!(result.is_err(), "short __scale must be an error");
    }

    #[test]
    fn test_encoder_from_safetensors_real() {
        // Only runs if the int8 model exists
        let path = std::path::Path::new("/tmp/codebert-base/model_int8.safetensors");
        if !path.exists() {
            return; // Skip if model not available
        }
        let data = std::fs::read(path).unwrap();
        let encoder = WasmEncoder::from_safetensors_bytes(&data).unwrap();

        // Quick smoke test: forward pass on 4 tokens
        let tokens = vec![0, 100, 200, 2]; // BOS, two tokens, EOS
        let cls = encoder.cls_embedding(&tokens);
        assert_eq!(cls.len(), HIDDEN_SIZE);
        assert!(cls.iter().all(|v| v.is_finite()), "CLS must be finite");
    }

    #[test]
    fn test_encoder_deterministic() {
        let path = std::path::Path::new("/tmp/codebert-base/model_int8.safetensors");
        if !path.exists() {
            return;
        }
        let data = std::fs::read(path).unwrap();
        let encoder = WasmEncoder::from_safetensors_bytes(&data).unwrap();

        let tokens = vec![0, 50, 100, 2];
        let cls1 = encoder.cls_embedding(&tokens);
        let cls2 = encoder.cls_embedding(&tokens);
        assert_eq!(cls1, cls2, "CLS must be deterministic");
    }

    #[test]
    fn test_encoder_benchmark() {
        let path = std::path::Path::new("/tmp/codebert-base/model_int8.safetensors");
        if !path.exists() {
            return;
        }
        let data = std::fs::read(path).unwrap();
        let encoder = WasmEncoder::from_safetensors_bytes(&data).unwrap();

        // Benchmark: classify a short script
        let script = "#!/bin/bash\neval \"$user_input\"\n";
        let tokens = simple_tokenize(script, 128);
        let start = std::time::Instant::now();
        let _cls = encoder.cls_embedding(&tokens);
        let elapsed = start.elapsed();

        // Document the result — this informs kill criterion 5
        eprintln!(
            "WASM-004 benchmark: {} tokens, {:.1}ms native CPU",
            tokens.len(),
            elapsed.as_secs_f64() * 1000.0
        );
        // WASM is typically 3-5x slower than native
        // Kill criterion: >2000ms in browser
    }

    /// Builds a SafeTensors blob holding every tensor the loader reads, each with a
    /// 4-byte `__scale`. `word_len` and `pos_len` are the embedding table lengths in
    /// values; every other tensor is 1 value.
    fn encoder_blob(word_len: usize, pos_len: usize, token_len: usize) -> Vec<u8> {
        let mut names: Vec<String> = [
            "embeddings.word_embeddings.weight",
            "embeddings.position_embeddings.weight",
            "embeddings.token_type_embeddings.weight",
            "embeddings.LayerNorm.weight",
            "embeddings.LayerNorm.bias",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let layer_suffixes = [
            "attention.self.query.weight",
            "attention.self.query.bias",
            "attention.self.key.weight",
            "attention.self.key.bias",
            "attention.self.value.weight",
            "attention.self.value.bias",
            "attention.output.dense.weight",
            "attention.output.dense.bias",
            "attention.output.LayerNorm.weight",
            "attention.output.LayerNorm.bias",
            "intermediate.dense.weight",
            "intermediate.dense.bias",
            "output.dense.weight",
            "output.dense.bias",
            "output.LayerNorm.weight",
            "output.LayerNorm.bias",
        ];
        for i in 0..NUM_LAYERS {
            for s in layer_suffixes {
                names.push(format!("encoder.layer.{i}.{s}"));
            }
        }

        let tensors: Vec<(String, Vec<u8>)> = names
            .into_iter()
            .enumerate()
            .map(|(k, n)| {
                let len = match k {
                    0 => word_len,
                    1 => pos_len,
                    2 => token_len,
                    3..=4 => HIDDEN_SIZE,
                    _ => 1,
                };
                (n, vec![1u8; len])
            })
            .collect();

        let mut data: Vec<u8> = Vec::new();
        let mut entries: Vec<String> = Vec::new();
        for (name, bytes) in &tensors {
            let start = data.len();
            data.extend_from_slice(bytes);
            entries.push(format!(
                r#""{name}":{{"dtype":"I8","shape":[{}],"data_offsets":[{start},{}]}}"#,
                bytes.len(),
                data.len()
            ));
            let scale_start = data.len();
            data.extend_from_slice(&1.0_f32.to_le_bytes());
            entries.push(format!(
                r#""{name}.__scale":{{"dtype":"U8","shape":[4],"data_offsets":[{scale_start},{}]}}"#,
                data.len()
            ));
        }
        let header = format!("{{{}}}", entries.join(","));
        let mut blob = (header.len() as u64).to_le_bytes().to_vec();
        blob.extend_from_slice(header.as_bytes());
        blob.extend_from_slice(&data);
        blob
    }

    /// #979: a short word embedding table must be an Err at load, not a later panic in forward.
    #[test]
    fn test_979_short_word_embeddings_rejected() {
        let blob = encoder_blob(1, VOCAB_SIZE * HIDDEN_SIZE, HIDDEN_SIZE);
        let err = WasmEncoder::from_safetensors_bytes(&blob)
            .err()
            .expect("short word_embeddings must be an error");
        assert!(err.contains("word_embeddings"), "got: {err}");
    }

    /// #984: a short token_type table must be an Err at load, not a panic in forward.
    #[test]
    fn test_984_short_token_type_embeddings_rejected() {
        let blob = encoder_blob(VOCAB_SIZE * HIDDEN_SIZE, MAX_POSITION * HIDDEN_SIZE, 1);
        let err = WasmEncoder::from_safetensors_bytes(&blob)
            .err()
            .expect("short token_type_embeddings must be an error");
        assert!(err.contains("token_type_embeddings"), "got: {err}");
    }

    /// #979: full-size embedding tables pass the embedding checks. The per-layer tensors in
    /// this blob are 1 value each, so the load still fails, but only at a layer tensor (#981);
    /// full-size layers would need about 85 MB per blob.
    #[test]
    fn test_979_full_size_embeddings_accepted() {
        let blob = encoder_blob(
            VOCAB_SIZE * HIDDEN_SIZE,
            MAX_POSITION * HIDDEN_SIZE,
            HIDDEN_SIZE,
        );
        let err = WasmEncoder::from_safetensors_bytes(&blob)
            .err()
            .expect("1-value per-layer tensors must be an error (#981)");
        assert!(
            err.contains("encoder.layer.0."),
            "failure must be at a layer tensor, got: {err}"
        );
        assert!(
            !err.contains("embeddings."),
            "embedding tables must pass the #979 checks, got: {err}"
        );
    }

    /// Builds a SafeTensors blob from (name, value count) pairs, each with a 4-byte `__scale`.
    fn sized_blob(tensors: &[(String, usize)]) -> Vec<u8> {
        let mut data: Vec<u8> = Vec::new();
        let mut entries: Vec<String> = Vec::new();
        for (name, len) in tensors {
            let len = *len;
            let start = data.len();
            data.resize(start + len, 1u8);
            entries.push(format!(
                r#""{name}":{{"dtype":"I8","shape":[{len}],"data_offsets":[{start},{}]}}"#,
                data.len()
            ));
            let scale_start = data.len();
            data.extend_from_slice(&1.0_f32.to_le_bytes());
            entries.push(format!(
                r#""{name}.__scale":{{"dtype":"U8","shape":[4],"data_offsets":[{scale_start},{}]}}"#,
                data.len()
            ));
        }
        let header = format!("{{{}}}", entries.join(","));
        let mut blob = (header.len() as u64).to_le_bytes().to_vec();
        blob.extend_from_slice(header.as_bytes());
        blob.extend_from_slice(&data);
        blob
    }

    /// #982: every layer tensor is length-checked at load. The loader stops at the first wrong
    /// tensor, so for each tensor of layer 0 the blob holds full-size embeddings and every
    /// layer-0 tensor before the target at its full size, with the target one value short.
    /// The error must name the target.
    #[test]
    fn test_982_each_layer_tensor_length_checked_at_load() {
        let attn_w = HIDDEN_SIZE * HIDDEN_SIZE;
        let ffn_w = HIDDEN_SIZE * INTERMEDIATE_SIZE;
        let layer0: [(&str, usize); 16] = [
            ("attention.self.query.weight", attn_w),
            ("attention.self.query.bias", HIDDEN_SIZE),
            ("attention.self.key.weight", attn_w),
            ("attention.self.key.bias", HIDDEN_SIZE),
            ("attention.self.value.weight", attn_w),
            ("attention.self.value.bias", HIDDEN_SIZE),
            ("attention.output.dense.weight", attn_w),
            ("attention.output.dense.bias", HIDDEN_SIZE),
            ("attention.output.LayerNorm.weight", HIDDEN_SIZE),
            ("attention.output.LayerNorm.bias", HIDDEN_SIZE),
            ("intermediate.dense.weight", ffn_w),
            ("intermediate.dense.bias", INTERMEDIATE_SIZE),
            ("output.dense.weight", ffn_w),
            ("output.dense.bias", HIDDEN_SIZE),
            ("output.LayerNorm.weight", HIDDEN_SIZE),
            ("output.LayerNorm.bias", HIDDEN_SIZE),
        ];
        for (target, _) in layer0 {
            let mut tensors: Vec<(String, usize)> = vec![
                (
                    "embeddings.word_embeddings.weight".to_string(),
                    VOCAB_SIZE * HIDDEN_SIZE,
                ),
                (
                    "embeddings.position_embeddings.weight".to_string(),
                    MAX_POSITION * HIDDEN_SIZE,
                ),
                (
                    "embeddings.token_type_embeddings.weight".to_string(),
                    HIDDEN_SIZE,
                ),
                ("embeddings.LayerNorm.weight".to_string(), HIDDEN_SIZE),
                ("embeddings.LayerNorm.bias".to_string(), HIDDEN_SIZE),
            ];
            for (suffix, len) in layer0 {
                let name = format!("encoder.layer.0.{suffix}");
                if suffix == target {
                    tensors.push((name, len - 1));
                    break;
                }
                tensors.push((name, len));
            }
            let blob = sized_blob(&tensors);
            let expected_name = format!("encoder.layer.0.{target}");
            let err = WasmEncoder::from_safetensors_bytes(&blob)
                .err()
                .expect("a short layer tensor must be an error");
            assert!(
                err.contains(&expected_name),
                "short {expected_name} must be named in the error, got: {err}"
            );
        }
    }

    /// `forward_batched` maps each [in] row of the input to its own [out] row.
    #[test]
    fn test_forward_batched_two_rows_exact_output() {
        let linear = Linear {
            weight: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0], // [3, 2] row-major
            bias: vec![0.5, -1.0, 2.0],
            out_features: 3,
            in_features: 2,
        };
        let output = linear.forward_batched(&[1.0, 2.0, 3.0, -1.0], 2);
        assert_eq!(output, vec![5.5, 10.0, 19.0, 1.5, 4.0, 11.0]);
    }

    /// With a batch of one row, `forward_batched` gives the same result as `forward`.
    #[test]
    fn test_forward_batched_one_row_matches_forward() {
        let linear = Linear {
            weight: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0], // [3, 2] row-major
            bias: vec![0.5, -1.0, 2.0],
            out_features: 3,
            in_features: 2,
        };
        let input = [1.0, 2.0];
        assert_eq!(linear.forward_batched(&input, 1), linear.forward(&input));
    }
}
