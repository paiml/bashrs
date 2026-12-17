#[cfg(test)]
mod tests {
    use super::super::*;

    /// A 2-dim probe whose output bias for class 1 is 0.25: logits are [0.5, 1.75].
    const PROBE_JSON: &str =
        r#"{"w1":[1,0,0,1],"b1":[0,0],"w2":[1,0,0,1],"b2":[0,0.25],"mlp_hidden":2}"#;

    /// `from_json` reads the biases and weights, so `classify` uses b2: sigmoid(1.25) ~ 0.7773.
    #[test]
    fn test_probe_from_json_uses_output_bias() {
        let probe = MlpProbe::from_json(PROBE_JSON.as_bytes()).expect("valid probe JSON");
        let (label, confidence) = probe.classify(&[0.5, 1.5]);
        assert_eq!(label, 1);
        assert!(
            (confidence - 0.7773).abs() < 1e-3,
            "confidence = {confidence}"
        );
    }

    /// A probe JSON without `mlp_hidden` must be an Err that names the missing key.
    #[test]
    fn test_probe_from_json_missing_hidden_is_err() {
        let json = r#"{"w1":[1,0,0,1],"b1":[0,0],"w2":[1,0,0,1],"b2":[0,0]}"#;
        let err = MlpProbe::from_json(json.as_bytes())
            .err()
            .expect("missing mlp_hidden must be an error");
        assert_eq!(err, "missing mlp_hidden");
    }

    /// Bytes that are not JSON must be an Err with the parse prefix.
    #[test]
    fn test_probe_from_json_invalid_bytes_is_err() {
        let err = MlpProbe::from_json(b"not json")
            .err()
            .expect("invalid JSON must be an error");
        assert!(err.starts_with("Probe JSON parse"), "got: {err}");
    }
}
