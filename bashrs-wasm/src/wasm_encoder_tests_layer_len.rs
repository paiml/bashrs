#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::*;

    /// Builds a SafeTensors blob with every tensor the loader reads, each one value long
    /// with a 4-byte `__scale`, except the five embedding tensors, which get their full
    /// size (the #979 and #985 checks run before the layers), and the tensors named in `overrides`,
    /// which get the given length in values. The loader reads embeddings before layers, so a short layer tensor
    /// is the first size mismatch it meets.
    fn blob_with_lengths(overrides: &[(&str, usize)]) -> Vec<u8> {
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

        let mut data: Vec<u8> = Vec::new();
        let mut entries: Vec<String> = Vec::new();
        for name in &names {
            let default_len = match name.as_str() {
                "embeddings.word_embeddings.weight" => VOCAB_SIZE * HIDDEN_SIZE,
                "embeddings.position_embeddings.weight" => MAX_POSITION * HIDDEN_SIZE,
                "embeddings.token_type_embeddings.weight"
                | "embeddings.LayerNorm.weight"
                | "embeddings.LayerNorm.bias" => HIDDEN_SIZE,
                _ => 1,
            };
            let len = overrides
                .iter()
                .find(|(n, _)| *n == name.as_str())
                .map_or(default_len, |(_, l)| *l);
            let start = data.len();
            data.extend_from_slice(&vec![1u8; len]);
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

    /// A short per-layer weight must be an Err at load. On main it loads and `forward` panics.
    #[test]
    fn test_per_layer_len_short_query_weight_rejected() {
        let blob = blob_with_lengths(&[("encoder.layer.0.attention.self.query.weight", 1)]);
        let err = WasmEncoder::from_safetensors_bytes(&blob)
            .err()
            .expect("short per-layer weight must be an error");
        assert!(
            err.contains("encoder.layer.0.attention.self.query.weight"),
            "got: {err}"
        );
    }

    /// #985: each embedding tensor `forward` indexes over HIDDEN_SIZE must be an Err at load
    /// when short. On main they load and `forward` panics at the token-type add or the LN.
    #[test]
    fn test_985_short_embedding_vectors_rejected() {
        for name in [
            "embeddings.token_type_embeddings.weight",
            "embeddings.LayerNorm.weight",
            "embeddings.LayerNorm.bias",
        ] {
            let blob = blob_with_lengths(&[(name, HIDDEN_SIZE - 1)]);
            let err = WasmEncoder::from_safetensors_bytes(&blob)
                .err()
                .expect("short embedding vector must be an error");
            assert!(err.contains(name), "{name}: got: {err}");
        }
    }

    /// A non-finite `__scale` turns every dequantized weight into NaN or inf. On main the
    /// NaN scale is not rejected: the load fails later, on this fixture's short layer tensors,
    /// with an error that names neither `__scale` nor `finite`. It must be rejected at the scale.
    #[test]
    fn test_scale_nonfinite_rejected_at_load() {
        let good = blob_with_lengths(&[]);
        let one = 1.0_f32.to_le_bytes();
        let nan = f32::NAN.to_le_bytes();
        // Every scale is the same 4-byte f32 (1.0); no weight byte (all 1u8) can collide with it.
        let mut blob = good.clone();
        let mut hits = 0;
        for i in 0..blob.len().saturating_sub(3) {
            if blob[i..i + 4] == one {
                blob[i..i + 4].copy_from_slice(&nan);
                hits += 1;
            }
        }
        assert!(hits > 0, "fixture must contain scale bytes");
        let err = WasmEncoder::from_safetensors_bytes(&blob)
            .err()
            .expect("NaN scale must be an error");
        assert!(err.contains("__scale"), "got: {err}");
        assert!(err.contains("finite"), "got: {err}");
    }
}
