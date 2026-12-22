#![allow(non_snake_case)]

use super::*;
use crate::selfplay_loop::{heldout_ids, task_id_of};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};

fn runner() -> TestRunner {
    TestRunner::new_with_rng(
        Config {
            cases: 128,
            ..Config::default()
        },
        TestRng::from_seed(RngAlgorithm::ChaCha, &[0x5c; 32]),
    )
}

// ----------------------------------------------------------------- F-SPC-001

#[test]
fn test_SPC_001_tokenizer_is_lossless_and_refuses_invalid_tokens() {
    let samples = [
        "",
        "#!/bin/sh\necho hi\n",
        "#!/bin/bash\n[[ $x == 1 ]] && cat foo.txt | wc -l\n",
        "mkdir -p out && rm -f tmp.dat\n",
        "printf '%s\\n' \"$name\"\n",
        "echo 'utf8: café λ 🚀'\n",
    ];
    for s in samples {
        let toks = tokenize(s);
        assert!(toks.iter().all(|&id| (id as usize) < VOCAB_SIZE));
        assert_eq!(detokenize(&toks).unwrap(), s);
    }
    runner()
        .run(&".{0,96}", |s| {
            let toks = tokenize(&s);
            prop_assert!(toks.iter().all(|&id| (id as usize) < VOCAB_SIZE));
            prop_assert_eq!(detokenize(&toks).unwrap(), s);
            Ok(())
        })
        .unwrap();
    // Exercise multi-byte SHELL_TOKENS + newlines + raw bytes with 128+ random combinations.
    let shell_piece = prop_oneof![
        (0..SHELL_TOKENS.len()).prop_map(|i| SHELL_TOKENS[i].to_string()),
        "[a-zA-Z0-9_./ $-]{1,8}",
    ];
    runner()
        .run(&prop::collection::vec(shell_piece, 1..12), |pieces| {
            let s = pieces.concat();
            let toks = tokenize(&s);
            prop_assert!(toks.iter().all(|&id| (id as usize) < VOCAB_SIZE));
            prop_assert!(toks.len() <= s.len());
            prop_assert_eq!(detokenize(&toks).unwrap(), s);
            Ok(())
        })
        .unwrap();

    // Special tokens and out-of-range IDs are refused on detokenize.
    assert_eq!(
        detokenize(&[TOK_BOS]),
        Err(CodegenError::InvalidToken(TOK_BOS))
    );
    assert_eq!(
        detokenize(&[TOK_EOS]),
        Err(CodegenError::InvalidToken(TOK_EOS))
    );
    assert_eq!(
        detokenize(&[VOCAB_SIZE as u16]),
        Err(CodegenError::InvalidToken(VOCAB_SIZE as u16))
    );
    // Lone invalid UTF-8 byte (0xFF) is refused.
    assert_eq!(
        detokenize(&[BYTE_OFFSET + 0xFF]),
        Err(CodegenError::InvalidUtf8)
    );
}

// ----------------------------------------------------------------- F-SPC-002

#[test]
fn test_SPC_002_forward_is_causal_finite_and_deterministic() {
    let model = CodegenTransformer::new_deterministic(7);
    let prefix = [TOK_BOS, 260, 264, 50, 51];
    let mut seq_a = prefix.to_vec();
    seq_a.extend_from_slice(&[TOK_SEP, 60, 61, 62]);
    let mut seq_b = prefix.to_vec();
    seq_b.extend_from_slice(&[TOK_SEP, 99, 100, 101]);

    let logits_a = model.forward_all_logits(&seq_a).unwrap();
    let logits_b = model.forward_all_logits(&seq_b).unwrap();
    assert!(logits_a.iter().all(|v| v.is_finite()));
    assert!(logits_b.iter().all(|v| v.is_finite()));

    // Strict causality: logits at every prefix position are bit-identical despite differing suffixes.
    for pos in 0..prefix.len() {
        let off = pos * VOCAB_SIZE;
        let bits_a: Vec<u32> = logits_a[off..off + VOCAB_SIZE]
            .iter()
            .map(|v| v.to_bits())
            .collect();
        let bits_b: Vec<u32> = logits_b[off..off + VOCAB_SIZE]
            .iter()
            .map(|v| v.to_bits())
            .collect();
        assert_eq!(bits_a, bits_b, "causality violated at position {pos}");
    }

    // Determinism of forward_last_logits.
    let last1 = model.forward_last_logits(&seq_a).unwrap();
    let last2 = model.forward_last_logits(&seq_a).unwrap();
    assert_eq!(
        last1.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
        last2.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );

    // Bounds checks: empty, oversized, and invalid token IDs are refused.
    assert!(matches!(
        model.forward_last_logits(&[]),
        Err(CodegenError::SequenceLength { len: 0, .. })
    ));
    let too_long = vec![TOK_BOS; MAX_SEQ_LEN + 1];
    assert!(matches!(
        model.forward_last_logits(&too_long),
        Err(CodegenError::SequenceLength { .. })
    ));
    assert_eq!(
        model.forward_last_logits(&[VOCAB_SIZE as u16]),
        Err(CodegenError::InvalidToken(VOCAB_SIZE as u16))
    );
    // Large finite weights that overflow during forward are refused as NonFiniteLogits.
    let mut huge_weights = CodegenTransformer::new_deterministic(9);
    huge_weights.embed.fill(1e30_f32);
    assert_eq!(
        huge_weights.forward_last_logits(&[TOK_BOS, 260]),
        Err(CodegenError::NonFiniteLogits)
    );
    // det_ln refuses non-finite inputs cleanly (NaN/Inf -> NaN).
    assert!(math::det_ln(f32::NAN).is_nan());
    assert!(math::det_ln(f32::INFINITY).is_nan());
}

// ----------------------------------------------------------------- F-SPC-003

#[test]
fn test_SPC_003_propose_is_deterministic_and_bounded() {
    let model = embedded_model().expect("embedded model must load cleanly");
    let corpus = pinned_training_corpus();
    for pair in &corpus {
        let a = propose(&model, &pair.original, 42).unwrap();
        let b = propose(&model, &pair.original, 42).unwrap();
        assert_eq!(a.as_bytes(), b.as_bytes());
        assert_eq!(
            a, pair.purified,
            "trained embedded model should reproduce pinned rewrite for {:?}",
            pair.original
        );
    }
    // Oversized prompt is refused.
    let huge = "a".repeat(MAX_PROMPT_TOKENS + 10);
    assert!(matches!(
        propose(&model, &huge, 42),
        Err(CodegenError::SequenceLength { .. })
    ));
    // Unterminated generation (model never emits EOS within MAX_GEN_TOKENS) fails closed.
    let mut never_eos = CodegenTransformer::zeros();
    // Set final LN bias to +1 on dim 0 and embed['a'] dim 0 = +10 so 'a' always wins over EOS.
    never_eos.lnf_b[0] = 1.0;
    let tok_a = (BYTE_OFFSET + u16::from(b'a')) as usize;
    never_eos.embed[tok_a * D_MODEL] = 10.0;
    never_eos.embed[(TOK_EOS as usize) * D_MODEL] = -10.0;
    assert_eq!(
        propose(&never_eos, "echo hi\n", 42),
        Err(CodegenError::UnterminatedGeneration(MAX_GEN_TOKENS))
    );
}

// ----------------------------------------------------------------- F-SPC-004

#[test]
fn test_SPC_004_model_codec_roundtrips_and_rejects_corruption() {
    let model = CodegenTransformer::new_deterministic(123);
    let bytes = model.to_bytes();
    let decoded = CodegenTransformer::from_bytes(&bytes).unwrap();
    assert_eq!(decoded, model);
    assert_eq!(decoded.to_bytes(), bytes);

    // Flipping any byte in header, weights, or SHA-256 trailer is refused.
    for pos in [
        0,
        7,
        8,
        12,
        28,
        HEADER_BYTES,
        bytes.len() / 2,
        bytes.len() - 1,
    ] {
        let mut bad = bytes.clone();
        bad[pos] ^= 0x01;
        assert!(
            CodegenTransformer::from_bytes(&bad).is_err(),
            "byte flip at {pos} must be refused"
        );
    }
    // Truncation and trailing garbage are refused.
    assert!(CodegenTransformer::from_bytes(&bytes[..bytes.len() - 1]).is_err());
    let mut extended = bytes.clone();
    extended.push(0);
    assert!(CodegenTransformer::from_bytes(&extended).is_err());

    // Injecting NaN, +Inf, or -Inf weights with a recomputed valid SHA-256 is still refused.
    for bad_val in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut payload = bytes[..bytes.len() - 32].to_vec();
        payload[HEADER_BYTES..HEADER_BYTES + 4].copy_from_slice(&bad_val.to_le_bytes());
        let digest = Sha256::digest(&payload);
        payload.extend_from_slice(&digest);
        assert!(
            matches!(
                CodegenTransformer::from_bytes(&payload),
                Err(CodegenError::InvalidModel(_))
            ),
            "non-finite weight {bad_val} must be refused"
        );
    }
    // Wrong magic, format version, or dimension with a recomputed valid SHA-256 is refused
    // (kills mutants that delete magic or verify_header checks).
    for (off, bad_bytes, label) in [
        (0usize, b"BADM".as_slice(), "magic"),
        (8, &(FORMAT_VERSION + 1).to_le_bytes(), "version"),
        (12, &((VOCAB_SIZE as u32) + 1).to_le_bytes(), "vocab_size"),
        (28, &((MAX_SEQ_LEN as u32) + 1).to_le_bytes(), "max_seq_len"),
    ] {
        let mut payload = bytes[..bytes.len() - 32].to_vec();
        payload[off..off + bad_bytes.len()].copy_from_slice(bad_bytes);
        let digest = Sha256::digest(&payload);
        payload.extend_from_slice(&digest);
        assert!(
            matches!(
                CodegenTransformer::from_bytes(&payload),
                Err(CodegenError::InvalidModel(_))
            ),
            "re-signed invalid {label} must be refused"
        );
    }
}

// ----------------------------------------------------------------- F-SPC-005

#[test]
fn test_SPC_005_committed_model_matches_retrain_from_pinned_data_and_seed() {
    let corpus = pinned_training_corpus();
    let initial = CodegenTransformer::new_deterministic(PINNED_TRAIN_SEED);
    let loss_before = corpus_loss(&initial, &corpus).unwrap();
    let retrained = train_codegen(&corpus, PINNED_TRAIN_SEED, PINNED_TRAIN_STEPS).unwrap();
    let loss_after = corpus_loss(&retrained, &corpus).unwrap();
    assert!(
        loss_after < loss_before * 0.25,
        "training must substantially reduce loss: before={loss_before}, after={loss_after}"
    );
    let retrained_bytes = retrained.to_bytes();
    assert_eq!(
        retrained_bytes.as_slice(),
        EMBEDDED_MODEL_BYTES,
        "retrained model bytes differ from committed bashrs-oracle/models/selfplay_codegen.bin"
    );
}

// ----------------------------------------------------------------- F-SPC-006

#[test]
fn test_SPC_006_training_corpus_is_disjoint_from_heldout() {
    let heldout = heldout_ids();
    let corpus = pinned_training_corpus();
    assert!(!corpus.is_empty());
    for pair in &corpus {
        assert!(!pair.original.is_empty());
        assert!(!pair.purified.is_empty());
        assert_ne!(pair.original, pair.purified);
        let id = task_id_of(&pair.original);
        assert!(
            !heldout.contains(&id),
            "held-out task leaked into codegen training corpus: {:?}",
            pair.original
        );
    }
    // Runtime enforcement: train_codegen refuses any corpus containing a held-out task.
    let leaked = crate::selfplay_loop::heldout_tasks().remove(0);
    let bad_corpus = vec![RewritePair {
        original: leaked.script,
        purified: "true\n".to_string(),
    }];
    assert!(matches!(
        train_codegen(&bad_corpus, 1, 1),
        Err(CodegenError::InvalidCorpus(_))
    ));
}

// ----------------------------------------------------------------- F-SPC-007

#[test]
fn test_SPC_007_heldout_kill_criterion_evaluates_both_rates_symmetrically() {
    use crate::selfplay_loop::Environment;
    use crate::selfplay_oracle::OracleSpec;
    use crate::selfplay_sandbox::{Observation, Request, Runner, RuntimeLookup, SandboxError};

    struct NoRuntimeLookup;
    impl RuntimeLookup for NoRuntimeLookup {
        fn find(&self, _: &str) -> Option<String> {
            None
        }
    }
    struct NeverRunner;
    impl crate::selfplay_sandbox::sealed::Sealed for NeverRunner {}
    impl Runner for NeverRunner {
        fn execute(&self, _: &Request) -> Result<Observation, SandboxError> {
            Err(SandboxError::NoRuntime)
        }
    }

    let spec = OracleSpec {
        image: format!("ghcr.io/paiml/shells@sha256:{}", "a".repeat(64)),
        work_dir: "/tmp/sp8-kill-criterion".to_string(),
        timeout_secs: 5,
        memory_mb: 128,
        pids_limit: 32,
        include_zsh: false,
    };
    let env = Environment::new(&spec, &NoRuntimeLookup, &NeverRunner);
    let eval = evaluate_heldout_kill_criterion(&env, &|_| Vec::new(), &|s| s.to_string(), 42)
        .expect("kill criterion evaluation must succeed with embedded model");
    assert_eq!(eval.total, crate::selfplay_protocol::HELDOUT_COUNT);
    assert_eq!(eval.model_verified, 0);
    assert_eq!(eval.rules_verified, 0);
    assert!(!eval.beats_baseline());

    // Direct boundary check on HeldoutKillCriterion::beats_baseline() (strict `>`).
    assert!(HeldoutKillCriterion {
        total: 200,
        model_verified: 5,
        rules_verified: 4,
    }
    .beats_baseline());
    assert!(!HeldoutKillCriterion {
        total: 200,
        model_verified: 4,
        rules_verified: 4,
    }
    .beats_baseline());
}

/// One-shot helper (run manually with `--ignored` when updating the pinned corpus/seed) to
/// materialize `bashrs-oracle/models/selfplay_codegen.bin` deterministically.
#[test]
#[ignore = "regenerates committed model artifact bashrs-oracle/models/selfplay_codegen.bin"]
fn regenerate_committed_codegen_model() {
    let corpus = pinned_training_corpus();
    let trained = train_codegen(&corpus, PINNED_TRAIN_SEED, PINNED_TRAIN_STEPS).unwrap();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("models")
        .join("selfplay_codegen.bin");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, trained.to_bytes()).unwrap();
}
