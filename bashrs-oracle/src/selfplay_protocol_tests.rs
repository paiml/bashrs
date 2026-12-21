#![allow(
    non_snake_case,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::float_cmp
)]

use super::*;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use std::io::BufReader;
use std::os::unix::net::UnixStream;

/// 64 characters: `ab` written 32 times.
const H_AB: &str = "abababababababababababababababababababababababababababababababab";
const Z: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn runner() -> TestRunner {
    TestRunner::new(Config::with_cases(256))
}

fn h(text: &str) -> Hash32 {
    Hash32::from_hex(text).unwrap()
}

fn hello(contract: &str, hash: &str) -> Hello {
    Hello {
        protocol: 1,
        contract: contract.to_string(),
        model_hash: h(hash),
    }
}

fn task(round: u32, id: &str, origin: &str, script: &str) -> Task {
    Task {
        round,
        task_id: id.to_string(),
        step_seed: step_seed(42, round),
        origin: origin.to_string(),
        script: script.to_string(),
    }
}

fn proposal(round: u32, id: &str, candidate: &str) -> Proposal {
    Proposal {
        round,
        task_id: id.to_string(),
        candidate_script: candidate.to_string(),
        receipt: h(Z),
    }
}

fn run_of(rounds: Vec<RoundRecord>) -> RecordedRun {
    RecordedRun {
        teacher: hello("1.0.0", H_AB),
        student: hello("1.0.0", H_AB),
        rounds,
    }
}

fn round(task: Task, proposal: Proposal, reward: f64) -> RoundRecord {
    RoundRecord {
        task,
        proposal,
        reward_bits: reward.to_bits(),
    }
}

fn final_of(run: &RecordedRun) -> [u8; 32] {
    replay(run).unwrap().last().copied().unwrap()
}

fn lp(bytes: &[u8]) -> Vec<u8> {
    let mut out = (bytes.len() as u64).to_be_bytes().to_vec();
    out.extend_from_slice(bytes);
    out
}

// ----------------------------------------------------------------- strategies

fn any_hash() -> impl Strategy<Value = Hash32> {
    any::<[u8; 32]>().prop_map(Hash32)
}

fn any_hello() -> impl Strategy<Value = Hello> {
    (any::<u32>(), any::<String>(), any_hash()).prop_map(|(protocol, contract, model_hash)| Hello {
        protocol,
        contract,
        model_hash,
    })
}

fn any_task() -> impl Strategy<Value = Task> {
    (
        any::<u32>(),
        any::<String>(),
        any::<u64>(),
        any::<String>(),
        any::<String>(),
    )
        .prop_map(|(round, task_id, step_seed, origin, script)| Task {
            round,
            task_id,
            step_seed,
            origin,
            script,
        })
}

fn any_message() -> impl Strategy<Value = Message> {
    prop_oneof![
        any_hello().prop_map(Message::Hello),
        any_task().prop_map(Message::Task),
        (any::<u32>(), any::<String>(), any::<String>(), any_hash()).prop_map(
            |(round, task_id, candidate_script, receipt)| Message::Proposal(Proposal {
                round,
                task_id,
                candidate_script,
                receipt,
            })
        ),
        (any::<u32>(), any::<u64>(), any_hash()).prop_map(|(round, reward_bits, round_hash)| {
            Message::Verdict(Verdict {
                round,
                reward_bits,
                round_hash,
            })
        }),
        any_hash().prop_map(|final_hash| Message::Bye(Bye { final_hash })),
    ]
}

/// A run of 1 to 4 rounds whose proposals answer their tasks.
fn any_run() -> impl Strategy<Value = RecordedRun> {
    let one = (
        any::<String>(),
        any::<u64>(),
        any::<String>(),
        any::<String>(),
        any::<String>(),
        any_hash(),
        any::<u64>(),
    );
    (
        any_hello(),
        any_hello(),
        proptest::collection::vec(one, 1..5),
    )
        .prop_map(|(teacher, student, rows)| {
            let rounds = rows
                .into_iter()
                .enumerate()
                .map(
                    |(i, (id, seed, origin, script, candidate, receipt, bits))| {
                        let n = u32::try_from(i + 1).unwrap();
                        RoundRecord {
                            task: Task {
                                round: n,
                                task_id: id.clone(),
                                step_seed: seed,
                                origin,
                                script,
                            },
                            proposal: Proposal {
                                round: n,
                                task_id: id,
                                candidate_script: candidate,
                                receipt,
                            },
                            reward_bits: bits,
                        }
                    },
                )
                .collect();
            RecordedRun {
                teacher,
                student,
                rounds,
            }
        })
}

fn any_field_list() -> impl Strategy<Value = Vec<Field<'static>>> {
    // Leaked on purpose: the strategies hand out `'static` borrows.
    let field = prop_oneof![
        any::<String>().prop_map(|s| Field::Str(Box::leak(s.into_boxed_str()))),
        any::<u32>().prop_map(Field::U32),
        any::<u64>().prop_map(Field::U64),
        any::<[u8; 32]>().prop_map(|b| Field::Hash(Box::leak(Box::new(b)))),
    ];
    proptest::collection::vec(field, 0..6)
}

// ------------------------------------------------------------------ mutations

const MUTATIONS: usize = 18;

fn bump(text: &mut String) {
    text.push('x');
}

fn flip(hash: &mut Hash32) {
    hash.0[0] ^= 1;
}

/// Change exactly one field (two for the coupled round and id pairs).
fn mutate(run: &RecordedRun, which: usize, index: usize) -> RecordedRun {
    let mut m = run.clone();
    let r = index % m.rounds.len();
    match which {
        0 => m.teacher.protocol = m.teacher.protocol.wrapping_add(1),
        1 => bump(&mut m.teacher.contract),
        2 => flip(&mut m.teacher.model_hash),
        3 => m.student.protocol = m.student.protocol.wrapping_add(1),
        4 => bump(&mut m.student.contract),
        5 => flip(&mut m.student.model_hash),
        6 => m.rounds[r].task.round = m.rounds[r].task.round.wrapping_add(1),
        7 => bump(&mut m.rounds[r].task.task_id),
        8 => m.rounds[r].task.step_seed ^= 1,
        9 => bump(&mut m.rounds[r].task.origin),
        10 => bump(&mut m.rounds[r].task.script),
        11 => m.rounds[r].proposal.round = m.rounds[r].proposal.round.wrapping_add(1),
        12 => bump(&mut m.rounds[r].proposal.task_id),
        13 => bump(&mut m.rounds[r].proposal.candidate_script),
        14 => flip(&mut m.rounds[r].proposal.receipt),
        15 => m.rounds[r].reward_bits ^= 1,
        16 => {
            bump(&mut m.rounds[r].task.task_id);
            bump(&mut m.rounds[r].proposal.task_id);
        }
        _ => {
            m.rounds[r].task.round = m.rounds[r].task.round.wrapping_add(1);
            m.rounds[r].proposal.round = m.rounds[r].proposal.round.wrapping_add(1);
        }
    }
    m
}

/// The run as the lines both sides wrote.
fn transcript(run: &RecordedRun) -> Vec<u8> {
    let heads = replay(run).unwrap();
    let mut out = Vec::new();
    write_message(&mut out, &Message::Hello(run.teacher.clone())).unwrap();
    write_message(&mut out, &Message::Hello(run.student.clone())).unwrap();
    for (i, r) in run.rounds.iter().enumerate() {
        write_message(&mut out, &Message::Task(r.task.clone())).unwrap();
        write_message(&mut out, &Message::Proposal(r.proposal.clone())).unwrap();
        let verdict = Verdict {
            round: r.task.round,
            reward_bits: r.reward_bits,
            round_hash: Hash32(heads[i + 1]),
        };
        write_message(&mut out, &Message::Verdict(verdict)).unwrap();
    }
    let bye = Bye {
        final_hash: Hash32(*heads.last().unwrap()),
    };
    write_message(&mut out, &Message::Bye(bye)).unwrap();
    out
}

fn parse_transcript(bytes: &[u8]) -> RecordedRun {
    let mut input = BufReader::new(bytes);
    let mut next = || read_message(&mut input).unwrap().unwrap();
    let (Message::Hello(teacher), Message::Hello(student)) = (next(), next()) else {
        panic!("two hellos first");
    };
    let mut rounds = Vec::new();
    loop {
        match next() {
            Message::Task(task) => {
                let Message::Proposal(proposal) = next() else {
                    panic!("proposal after task");
                };
                let Message::Verdict(verdict) = next() else {
                    panic!("verdict after proposal");
                };
                rounds.push(RoundRecord {
                    task,
                    proposal,
                    reward_bits: verdict.reward_bits,
                });
            }
            Message::Bye(_) => break,
            other => panic!("unexpected {other:?}"),
        }
    }
    RecordedRun {
        teacher,
        student,
        rounds,
    }
}

// ============================================================ F-SPT-001 decode

#[test]
fn test_SPP_001_roundtrip_and_strict_decoding() {
    runner()
        .run(&any_message(), |m| {
            let line = encode(&m);
            prop_assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
            prop_assert_eq!(decode(&line), Ok(m.clone()));
            prop_assert_eq!(decode(line.trim_end_matches('\n')), Ok(m.clone()));
            prop_assert_eq!(encode(&m), line.clone());
            // an added field, a removed field, a doubled newline
            let value: serde_json::Value = serde_json::from_str(line.trim_end()).unwrap();
            let mut added = value.clone();
            added["extra"] = serde_json::json!(1);
            prop_assert!(decode(&added.to_string()).is_err());
            let mut removed = value.clone();
            let first = removed
                .as_object()
                .unwrap()
                .keys()
                .find(|k| *k != "kind")
                .unwrap()
                .clone();
            removed.as_object_mut().unwrap().remove(&first);
            prop_assert!(decode(&removed.to_string()).is_err());
            prop_assert!(decode(&(line.clone() + "\n")).is_err());
            Ok(())
        })
        .unwrap();

    // unknown kind, no kind, duplicate keys, wrong types
    for bad in [
        r#"{"kind":"nope","final_hash":"Z"}"#.replace('Z', Z),
        format!(r#"{{"final_hash":"{Z}"}}"#),
        format!(r#"{{"kind":"bye","final_hash":"{Z}","final_hash":"{Z}"}}"#),
        format!(r#"{{"kind":"bye","kind":"bye","final_hash":"{Z}"}}"#),
        format!(r#"{{"kind":"verdict","round":-1,"reward_bits":1,"round_hash":"{Z}"}}"#),
        format!(r#"{{"kind":"verdict","round":1.0,"reward_bits":1,"round_hash":"{Z}"}}"#),
        format!(r#"{{"kind":"verdict","round":4294967296,"reward_bits":1,"round_hash":"{Z}"}}"#),
        String::new(),
        "not json".to_string(),
    ] {
        assert!(decode(&bad).is_err(), "{bad}");
    }
    // keys in any order are accepted
    let shuffled = format!(r#"{{"round_hash":"{Z}","reward_bits":7,"round":2,"kind":"verdict"}}"#);
    assert_eq!(
        decode(&shuffled),
        Ok(Message::Verdict(Verdict {
            round: 2,
            reward_bits: 7,
            round_hash: h(Z)
        }))
    );
    test_SPP_001_hash_fields_need_64_lowercase_hex();
}

#[test]
fn test_SPP_001_hash_fields_need_64_lowercase_hex() {
    let h63 = &H_AB[..63];
    let h65 = format!("{H_AB}a");
    let upper = format!("AB{}", &H_AB[2..]);
    let non_hex = format!("{}g", &H_AB[..63]);
    let bad = [
        h63.to_string(),
        h65,
        upper,
        non_hex,
        "ab".into(),
        String::new(),
    ];
    assert!(decode(&hello_line(H_AB)).is_ok());
    for value in &bad {
        assert!(decode(&hello_line(value)).is_err(), "hello {value:?}");
    }
    for value in bad.iter().take(4) {
        let proposal = format!(
            r#"{{"kind":"proposal","round":2,"task_id":"t7","candidate_script":"echo a","receipt":"{value}"}}"#
        );
        let verdict =
            format!(r#"{{"kind":"verdict","round":2,"reward_bits":1,"round_hash":"{value}"}}"#);
        let bye = format!(r#"{{"kind":"bye","final_hash":"{value}"}}"#);
        for line in [proposal, verdict, bye] {
            assert!(decode(&line).is_err(), "{line}");
        }
    }
    assert!(Hash32::from_hex(H_AB).is_ok());
    assert_eq!(Hash32::from_hex(H_AB).unwrap().to_hex(), H_AB);
}

fn hello_line(hash: &str) -> String {
    format!(r#"{{"kind":"hello","protocol":1,"contract":"1.0.0","model_hash":"{hash}"}}"#)
}

// ================================================================ F-SPT-011 bytes

#[test]
fn test_SPP_011_encode_writes_the_pinned_bytes() {
    let cases = [
        (
            Message::Hello(hello("1.0.0", H_AB)),
            format!("{}\n", hello_line(H_AB)),
        ),
        (
            Message::Task(Task {
                round: 2,
                task_id: "t7".into(),
                step_seed: 7,
                origin: "bashrs-generated".into(),
                script: "echo  a".into(),
            }),
            r#"{"kind":"task","round":2,"task_id":"t7","step_seed":7,"origin":"bashrs-generated","script":"echo  a"}"#
                .to_string()
                + "\n",
        ),
        (
            Message::Proposal(proposal(2, "t7", "echo a")),
            format!(
                "{{\"kind\":\"proposal\",\"round\":2,\"task_id\":\"t7\",\"candidate_script\":\"echo a\",\"receipt\":\"{Z}\"}}\n"
            ),
        ),
        (
            Message::Verdict(Verdict {
                round: 2,
                reward_bits: 0.75_f64.to_bits(),
                round_hash: h(Z),
            }),
            format!(
                "{{\"kind\":\"verdict\",\"round\":2,\"reward_bits\":4604930618986332160,\"round_hash\":\"{Z}\"}}\n"
            ),
        ),
        (
            Message::Bye(Bye { final_hash: h(Z) }),
            format!("{{\"kind\":\"bye\",\"final_hash\":\"{Z}\"}}\n"),
        ),
    ];
    for (message, line) in cases {
        assert_eq!(encode(&message), line);
        assert_eq!(encode(&message), line, "a second encode differs");
        assert_eq!(decode(&line), Ok(message));
    }
    assert_eq!(0.75_f64.to_bits(), 4_604_930_618_986_332_160);
}

#[test]
fn test_SPP_011_read_and_write_go_through_streams() {
    let mut out = Vec::new();
    let m = Message::Hello(hello("1.0.0", H_AB));
    write_message(&mut out, &m).unwrap();
    write_message(&mut out, &Message::Bye(Bye { final_hash: h(Z) })).unwrap();
    let mut input = BufReader::new(out.as_slice());
    assert_eq!(read_message(&mut input), Ok(Some(m.clone())));
    assert!(matches!(
        read_message(&mut input),
        Ok(Some(Message::Bye(_)))
    ));
    assert_eq!(read_message(&mut input), Ok(None));

    let mut cut = BufReader::new(&b"{\"kind\":\"bye\""[..]);
    assert!(matches!(read_message(&mut cut), Err(ProtocolError::Eof(_))));
    let mut endless = BufReader::new(std::io::repeat(b'a').take(MAX_LINE as u64 + 10));
    assert_eq!(read_message(&mut endless), Err(ProtocolError::LineTooLong));
    let mut bad = BufReader::new(&b"\xff\xfe\n"[..]);
    assert!(matches!(read_message(&mut bad), Err(ProtocolError::Io(_))));
    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("closed"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    assert!(matches!(
        write_message(&mut Broken, &m),
        Err(ProtocolError::Io(_))
    ));
}

// ============================================================ F-SPT-002 handshake

#[test]
fn test_SPP_002_student_refuses_a_different_teacher() {
    let student = hello("1.0.0", H_AB);
    let other_hash = format!("{}cd", &H_AB[..62]);
    let teachers = [
        (
            Hello {
                protocol: 2,
                ..hello("1.0.0", H_AB)
            },
            "protocol",
        ),
        (hello("1.0.1", H_AB), "contract"),
        (hello("1.0.0", &other_hash), "model_hash"),
    ];
    for (teacher, field) in teachers {
        let input = encode(&Message::Hello(teacher));
        let mut output = Vec::new();
        let result = run_student(
            &mut BufReader::new(input.as_bytes()),
            &mut output,
            &student,
            |_| panic!("no proposal may be made"),
        );
        assert_eq!(result, Err(ProtocolError::Mismatch(field)));
        assert!(output.is_empty(), "the student wrote {output:?}");
    }
    assert!(accept(&student, &student.clone()));
}

#[test]
fn test_SPP_002_prop_mismatch_is_always_refused() {
    runner()
        .run(&(any_hello(), any_hello(), 0_usize..3), |(a, b, which)| {
            prop_assert_eq!(accept(&a, &b), a == b);
            prop_assert_eq!(check_hello(&a, &b).is_ok(), a == b);
            prop_assert!(accept(&a, &a));
            // change exactly one of the three fields: always refused
            let mut c = a.clone();
            match which {
                0 => c.protocol = c.protocol.wrapping_add(1),
                1 => c.contract.push('x'),
                _ => c.model_hash.0[31] ^= 0x80,
            }
            prop_assert!(!accept(&a, &c));
            prop_assert!(!accept(&c, &a));
            let line = encode(&Message::Hello(a.clone()));
            let mut out = Vec::new();
            let refused = run_student(&mut BufReader::new(line.as_bytes()), &mut out, &c, |_| {
                (String::new(), h(Z))
            });
            prop_assert!(refused.is_err());
            prop_assert!(out.is_empty());
            Ok(())
        })
        .unwrap();
}

// ================================================================ F-SPT-003 chain

#[test]
fn test_SPP_003_any_change_to_a_round_changes_the_final_hash() {
    runner()
        .run(
            &(any_run(), 0..MUTATIONS, any::<usize>()),
            |(run, which, at)| {
                let original = replay(&run);
                prop_assert!(original.is_ok());
                let original = original.unwrap();
                // replaying the untouched record, and its text, reproduces every hash
                prop_assert_eq!(replay(&run).unwrap(), original.clone());
                let again = parse_transcript(&transcript(&run));
                prop_assert_eq!(&again, &run);
                prop_assert_eq!(replay(&again).unwrap(), original.clone());
                // a change gives another final hash, or no hash at all
                let changed = replay(&mutate(&run, which, at));
                prop_assert_ne!(
                    changed.map(|heads| heads.last().copied()),
                    Ok(original.last().copied())
                );
                Ok(())
            },
        )
        .unwrap();
    test_SPP_003_dropping_or_swapping_a_round_changes_the_hash();
}

#[test]
fn test_SPP_003_dropping_or_swapping_a_round_changes_the_hash() {
    let rounds = vec![
        round(
            task(1, "a", "bashrs-generated", "x"),
            proposal(1, "a", "y"),
            0.5,
        ),
        round(
            task(2, "b", "bashrs-generated", "x"),
            proposal(2, "b", "y"),
            0.5,
        ),
        round(
            task(3, "c", "bashrs-generated", "x"),
            proposal(3, "c", "y"),
            0.5,
        ),
    ];
    let whole = final_of(&run_of(rounds.clone()));
    for drop in 0..3 {
        let mut fewer = rounds.clone();
        fewer.remove(drop);
        assert_ne!(final_of(&run_of(fewer)), whole, "dropped {drop}");
    }
    for (i, j) in [(0, 1), (1, 2), (0, 2)] {
        let mut swapped = rounds.clone();
        swapped.swap(i, j);
        assert_ne!(final_of(&run_of(swapped)), whole, "swapped {i} {j}");
    }
    // heads differ from the first changed round on, not before
    let mut edited = rounds.clone();
    edited[1].reward_bits ^= 1;
    let (a, b) = (
        replay(&run_of(rounds)).unwrap(),
        replay(&run_of(edited)).unwrap(),
    );
    assert_eq!(a[..2], b[..2]);
    assert_ne!(a[2], b[2]);
    assert_ne!(a[3], b[3]);
}

// ================================================================ F-SPT-004 seeds

#[test]
fn test_SPP_004_step_seed_embeds_the_round_number() {
    runner()
        .run(&(any::<u64>(), any::<u32>()), |(s, n)| {
            let seed = step_seed(s, n);
            prop_assert_eq!(seed & 0xFFFF_FFFF, u64::from(n));
            prop_assert_eq!(seed >> 32, mix(s) >> 32);
            prop_assert_eq!(seed, step_seed(s, n));
            Ok(())
        })
        .unwrap();
    for n in [0_u32, 1, 4095, u32::MAX] {
        assert_eq!(step_seed(42, n) & 0xFFFF_FFFF, u64::from(n));
        assert_eq!(step_seed(7, n) >> 32, mix(7) >> 32);
    }
    for s in [0_u64, 42] {
        let seeds: BTreeSet<u64> = (0..=4096).map(|n| step_seed(s, n)).collect();
        assert_eq!(seeds.len(), 4097);
        assert!((0..=4096).all(|n| step_seed(s, n) == step_seed(s, n)));
    }
    assert_ne!(step_seed(42, 7), step_seed(43, 7));
    // SplitMix64 with seed 0 first outputs mix(0x9E37_79B9_7F4A_7C15)
    assert_eq!(mix(0), 0);
    assert_eq!(mix(0x9E37_79B9_7F4A_7C15), 0xE220_A839_7B1D_CDAF);
}

// ============================================================= F-SPT-005 promotion

fn cand(tag: u8, heldout: u32) -> Candidate {
    Candidate::new(Hash32([tag; 32]), heldout).unwrap()
}

#[test]
fn test_SPP_005_promotion_needs_a_strictly_higher_score() {
    assert!(!promote(&cand(1, 7), &cand(2, 7)));
    assert!(!promote(&cand(1, 6), &cand(2, 7)));
    assert!(promote(&cand(1, 8), &cand(2, 7)));
    runner()
        .run(&(0_u32..=200, 0_u32..=200), |(s, t)| {
            prop_assert_eq!(promote(&cand(1, s), &cand(2, t)), s > t);
            Ok(())
        })
        .unwrap();
    // the teacher's score never falls over a run of arbitrary students
    runner()
        .run(
            &(0_u32..=200, proptest::collection::vec(0_u32..=200, 1..30)),
            |(first, students)| {
                let mut teacher = cand(0, first);
                for (g, score) in students.into_iter().enumerate() {
                    let next = next_teacher(cand(u8::try_from(g + 1).unwrap(), score), teacher);
                    prop_assert!(next.heldout() >= teacher.heldout());
                    teacher = next;
                }
                Ok(())
            },
        )
        .unwrap();
}

#[test]
fn test_SPP_005_a_held_out_score_above_the_count_cannot_be_built_or_promoted() {
    let model = Hash32([9; 32]);
    assert!(Candidate::new(model, 0).is_ok());
    let top = Candidate::new(model, 200).unwrap();
    assert_eq!((top.heldout(), top.model_hash()), (200, model));
    for bad in [201_u32, 1000, u32::MAX] {
        assert_eq!(
            Candidate::new(model, bad),
            Err(ProtocolError::HeldoutScore(bad)),
            "score {bad}"
        );
    }
    // no score above 200 builds, so none can beat a teacher at 200
    runner()
        .run(&(201_u32..=u32::MAX), |score| {
            prop_assert!(Candidate::new(model, score).is_err());
            Ok(())
        })
        .unwrap();
    assert!(!promote(&top, &top));
}

// ============================================================= F-SPT-006 leakage

/// `ids` plus enough `pad-N` ids to make exactly [`HELDOUT_COUNT`].
fn heldout_set(ids: &[&str]) -> BTreeSet<String> {
    let mut set: BTreeSet<String> = ids.iter().map(|id| (*id).to_string()).collect();
    let mut n = 0;
    while set.len() < HELDOUT_COUNT {
        set.insert(format!("pad-{n}"));
        n += 1;
    }
    set
}

#[test]
fn test_SPP_006_an_audit_refuses_a_held_out_set_of_the_wrong_size() {
    let run = run_of(vec![RoundRecord {
        task: task(1, "t1", "bashrs-generated", "x"),
        proposal: proposal(1, "t1", "y"),
        reward_bits: 0,
    }]);
    assert!(audit(&run, 42, &heldout_set(&["h1"])).is_ok());
    for size in [0_usize, 1, 199, 201] {
        let set: BTreeSet<String> = (0..size).map(|n| format!("x{n}")).collect();
        assert_eq!(
            audit(&run, 42, &set),
            Err(ProtocolError::HeldoutSet(size)),
            "size {size}"
        );
    }
    // an empty record is refused too: the set is checked before the rounds
    let empty = run_of(Vec::new());
    assert_eq!(
        audit(&empty, 42, &BTreeSet::new()),
        Err(ProtocolError::HeldoutSet(0))
    );
}

#[test]
fn test_SPP_006_held_out_ids_never_enter_training() {
    let heldout = heldout_set(&["h1", "h2"]);
    assert_eq!(
        check_training_task("h1", &heldout),
        Err(ProtocolError::HeldoutLeak("h1".into()))
    );
    assert_eq!(check_training_task("t1", &heldout), Ok(()));

    // the teacher refuses before it sends a task
    let hello = hello("1.0.0", H_AB);
    let tasks = [TaskSpec {
        task_id: "h2".into(),
        origin: "bashrs-generated".into(),
        script: "echo  a".into(),
    }];
    let plan = TeacherPlan {
        hello: hello.clone(),
        run_seed: 42,
        heldout: &heldout,
        tasks: &tasks,
    };
    let input = encode(&Message::Hello(hello.clone()));
    let mut output = Vec::new();
    let result = run_teacher(
        &mut BufReader::new(input.as_bytes()),
        &mut output,
        &plan,
        |_, _| panic!("no reward"),
    );
    assert_eq!(result, Err(ProtocolError::HeldoutLeak("h2".into())));
    let sent = String::from_utf8(output).unwrap();
    assert_eq!(sent.lines().count(), 1, "only the hello went out: {sent}");

    // a recorded run with a held-out id does not audit
    let run = run_of(vec![RoundRecord {
        task: task(1, "h1", "bashrs-generated", "x"),
        proposal: proposal(1, "h1", "y"),
        reward_bits: 0,
    }]);
    assert!(matches!(
        audit(&run, 42, &heldout),
        Err(ProtocolError::HeldoutLeak(_))
    ));
    // the same run audits when the set given does not hold its id
    assert!(audit(&run, 42, &heldout_set(&["h2"])).is_ok());
}

// ========================================================== F-SPT-007 both sides

fn spec(id: &str, origin: &str, script: &str) -> TaskSpec {
    TaskSpec {
        task_id: id.into(),
        origin: origin.into(),
        script: script.into(),
    }
}

fn propose(task: &Task) -> (String, Hash32) {
    let receipt = Sha256::digest(task.script.as_bytes());
    (format!("echo '{}'", task.task_id), Hash32(receipt.into()))
}

#[test]
fn test_SPP_007_two_sides_over_a_socket_pair_agree_on_the_final_hash() {
    let tasks = [
        spec("t1", "bashrs-generated", "echo  a"),
        spec("t2", "licensed:MIT", "ls $x"),
        spec("t3", "other", "rm -rf $d/"),
    ];
    let heldout = heldout_set(&["h1"]);
    let mine = hello("1.0.0", H_AB);
    let (teacher_end, student_end) = UnixStream::pair().unwrap();
    let plan = TeacherPlan {
        hello: mine.clone(),
        run_seed: 42,
        heldout: &heldout,
        tasks: &tasks,
    };
    let (teacher, student) = std::thread::scope(|scope| {
        let t = scope.spawn(|| {
            let mut input = BufReader::new(&teacher_end);
            let mut output = &teacher_end;
            run_teacher(&mut input, &mut output, &plan, |task, _| {
                if task.round == 2 {
                    0.75
                } else {
                    0.25
                }
            })
        });
        let s = scope.spawn(|| {
            let mut input = BufReader::new(&student_end);
            let mut output = &student_end;
            run_student(&mut input, &mut output, &mine, propose)
        });
        (t.join().unwrap().unwrap(), s.join().unwrap().unwrap())
    });
    assert_eq!(teacher.final_hash(), student.final_hash());
    assert_eq!(teacher.run, student.run);
    assert_eq!(teacher.run.rounds.len(), 3);
    // the replay of the recorded run reproduces it, seeds and rounds included
    assert_eq!(final_of(&teacher.run), teacher.final_hash());
    assert_eq!(audit(&teacher.run, 42, &heldout), Ok(teacher.final_hash()));
    assert_eq!(
        audit(&teacher.run, 43, &heldout),
        Err(ProtocolError::SeedMismatch {
            round: 1,
            expected: step_seed(43, 1),
            actual: step_seed(42, 1)
        })
    );
    assert_eq!(teacher.run.rounds[1].reward_bits, 0.75_f64.to_bits());
    // the text of the whole run replays to the same hash
    assert_eq!(
        final_of(&parse_transcript(&transcript(&teacher.run))),
        teacher.final_hash()
    );
}

#[test]
fn test_SPP_007_student_catches_a_forged_verdict_and_bye() {
    let mine = hello("1.0.0", H_AB);
    let t = task(1, "t1", "bashrs-generated", "echo  a");
    let (candidate, receipt) = propose(&t);
    let p = Proposal {
        round: 1,
        task_id: "t1".into(),
        candidate_script: candidate,
        receipt,
    };
    let root = hello_chain_root(&mine, &mine);
    let good = chain(&root, &t, &p, 7).unwrap();
    let play = |verdict: Verdict, bye: Option<Hash32>| {
        let mut input = encode(&Message::Hello(mine.clone()));
        input += &encode(&Message::Task(t.clone()));
        input += &encode(&Message::Verdict(verdict));
        if let Some(final_hash) = bye {
            input += &encode(&Message::Bye(Bye { final_hash }));
        }
        let mut out = Vec::new();
        run_student(
            &mut BufReader::new(input.as_bytes()),
            &mut out,
            &mine,
            propose,
        )
    };
    let verdict = |reward_bits, round_hash| Verdict {
        round: 1,
        reward_bits,
        round_hash: Hash32(round_hash),
    };
    assert!(play(verdict(7, good), Some(Hash32(good))).is_ok());
    // a reward changed after the hash was made
    assert_eq!(
        play(verdict(8, good), Some(Hash32(good))),
        Err(ProtocolError::ChainMismatch("verdict"))
    );
    assert_eq!(
        play(verdict(7, good), Some(Hash32(root))),
        Err(ProtocolError::ChainMismatch("bye"))
    );
    assert!(matches!(
        play(verdict(7, good), None),
        Err(ProtocolError::Eof(_))
    ));
}

#[test]
fn test_SPP_007_sessions_refuse_out_of_order_and_wrong_kind() {
    let mine = hello("1.0.0", H_AB);
    let heldout = BTreeSet::new();
    let student_input = |extra: Message| {
        let mut input = encode(&Message::Hello(mine.clone()));
        input += &encode(&extra);
        input
    };
    let tasks = [spec("t1", "bashrs-generated", "x")];
    let plan = TeacherPlan {
        hello: mine.clone(),
        run_seed: 1,
        heldout: &heldout,
        tasks: &tasks,
    };
    let teach = |input: String| {
        let mut out = Vec::new();
        run_teacher(
            &mut BufReader::new(input.as_bytes()),
            &mut out,
            &plan,
            |_, _| 1.0,
        )
    };
    assert!(matches!(
        teach(student_input(Message::Bye(Bye { final_hash: h(Z) }))),
        Err(ProtocolError::Unexpected {
            wanted: "proposal",
            got: "bye"
        })
    ));
    assert!(matches!(
        teach(String::new()),
        Err(ProtocolError::Eof("hello"))
    ));
    assert!(matches!(
        teach(encode(&Message::Bye(Bye { final_hash: h(Z) }))),
        Err(ProtocolError::Unexpected {
            wanted: "hello",
            got: "bye"
        })
    ));
    assert!(matches!(
        teach(student_input(Message::Hello(mine.clone()))),
        Err(ProtocolError::Unexpected {
            wanted: "proposal",
            got: "hello"
        })
    ));
    assert!(matches!(
        teach(encode(&Message::Hello(mine.clone()))),
        Err(ProtocolError::Eof("proposal"))
    ));

    let learn = |input: String| {
        let mut out = Vec::new();
        run_student(
            &mut BufReader::new(input.as_bytes()),
            &mut out,
            &mine,
            propose,
        )
    };
    let early = student_input(Message::Task(task(2, "t", "o", "s")));
    assert!(matches!(
        learn(early),
        Err(ProtocolError::RoundOrder {
            expected: 1,
            actual: 2
        })
    ));
    assert!(matches!(
        learn(student_input(Message::Proposal(proposal(1, "t", "c")))),
        Err(ProtocolError::Unexpected {
            wanted: "task or bye",
            got: "proposal"
        })
    ));
    assert!(matches!(
        learn(encode(&Message::Hello(mine.clone()))),
        Err(ProtocolError::Eof(_))
    ));
    let no_verdict = student_input(Message::Task(task(1, "t", "o", "s")));
    assert!(matches!(
        learn(no_verdict),
        Err(ProtocolError::Eof("verdict"))
    ));
    let wrong = format!(
        "{}{}",
        student_input(Message::Task(task(1, "t", "o", "s"))),
        encode(&Message::Bye(Bye { final_hash: h(Z) }))
    );
    assert!(matches!(
        learn(wrong),
        Err(ProtocolError::Unexpected {
            wanted: "verdict",
            got: "bye"
        })
    ));
    assert_eq!(round_number(usize::MAX), Err(ProtocolError::TooManyRounds));
}

// ======================================================== F-SPT-008 boundaries

#[test]
fn test_SPP_008_field_boundaries_are_part_of_the_hash() {
    let chain_of = |t: Task, p: Proposal| chain(&[0; 32], &t, &p, 0).unwrap();
    // script `ab` + candidate `c`  against  script `a` + candidate `bc`
    assert_ne!(
        chain_of(task(1, "t", "o", "ab"), proposal(1, "t", "c")),
        chain_of(task(1, "t", "o", "a"), proposal(1, "t", "bc"))
    );
    // task id `t1` + script `x`  against  task id `t` + script `1x`
    assert_ne!(
        chain_of(task(1, "t1", "o", "x"), proposal(1, "t1", "c")),
        chain_of(task(1, "t", "o", "1x"), proposal(1, "t", "c"))
    );
    // origin `licensed:MIT` + script `x`  against  origin `licensed:MI` + script `Tx`
    assert_ne!(
        chain_of(task(1, "t", "licensed:MIT", "x"), proposal(1, "t", "c")),
        chain_of(task(1, "t", "licensed:MI", "Tx"), proposal(1, "t", "c"))
    );
    // task id and origin
    assert_ne!(
        chain_of(task(1, "ab", "c", "x"), proposal(1, "ab", "y")),
        chain_of(task(1, "a", "bc", "x"), proposal(1, "a", "y"))
    );
    assert_eq!(
        canonical(&[Field::Str("ab")])[..8],
        [0, 0, 0, 0, 0, 0, 0, 2]
    );
    assert_eq!(canonical(&[Field::Str("ab")]).len(), 10);
    assert_eq!(canonical(&[]), Vec::<u8>::new());
    test_SPP_008_prop_framing_is_injective();
    assert_eq!(
        canonical(&[Field::U32(1), Field::U64(2), Field::Hash(&[9; 32])]),
        [
            lp(&[0, 0, 0, 1]),
            lp(&[0, 0, 0, 0, 0, 0, 0, 2]),
            lp(&[9; 32])
        ]
        .concat()
    );
}

#[test]
fn test_SPP_008_prop_framing_is_injective() {
    runner()
        .run(&(any_field_list(), any_field_list()), |(f, g)| {
            let same_bytes = f.len() == g.len()
                && f.iter()
                    .zip(&g)
                    .all(|(a, b)| field_bytes(a) == field_bytes(b));
            prop_assert_eq!(canonical(&f) == canonical(&g), same_bytes);
            Ok(())
        })
        .unwrap();
    // moving one byte across a boundary always changes the encoding
    runner()
        .run(&(any::<String>(), any::<String>()), |(a, b)| {
            let Some(first) = b.chars().next() else {
                return Ok(());
            };
            let mut moved_a = a.clone();
            moved_a.push(first);
            let moved_b = b[first.len_utf8()..].to_string();
            prop_assert_ne!(
                canonical(&[Field::Str(&a), Field::Str(&b)]),
                canonical(&[Field::Str(&moved_a), Field::Str(&moved_b)])
            );
            Ok(())
        })
        .unwrap();
}

// ========================================================= F-SPT-009 chain root

#[test]
fn test_SPP_009_chain_root_covers_both_hellos() {
    let both = hello("1.0.0", H_AB);
    let mut expected = Sha256::new();
    expected.update(b"bashrs-selfplay-hello-v1");
    expected.update([0_u8]);
    for side in [&both, &both] {
        expected.update(lp(&side.protocol.to_be_bytes()));
        expected.update(lp(side.contract.as_bytes()));
        expected.update(lp(H_AB.as_bytes()));
    }
    let by_hand: [u8; 32] = expected.finalize().into();
    let root = hello_chain_root(&both, &both);
    assert_eq!(root, by_hand);

    let c = |t: &str, s: &str| hello_chain_root(&hello(t, H_AB), &hello(s, H_AB));
    assert_ne!(c("1.0.1", "1.0.0"), root);
    assert_ne!(c("1.0.0", "1.0.1"), root);
    assert_ne!(c("1.0", "1.00"), c("1.00", "1.0"));
    let last_b = H_AB.to_string();
    let last_c = format!("{}c", &H_AB[..63]);
    assert_ne!(
        hello_chain_root(&hello("1.0.0", &last_c), &hello("1.0.0", &last_b)),
        root
    );
    assert_ne!(
        hello_chain_root(&hello("1.0.0", &last_b), &hello("1.0.0", &last_c)),
        root
    );
    // teacher first: swapping the sides changes the root
    let other = Hello {
        protocol: 2,
        ..both.clone()
    };
    assert_ne!(
        hello_chain_root(&both, &other),
        hello_chain_root(&other, &both)
    );
    // the round tag differs, so a hello pair is not a round
    assert_ne!(HELLO_TAG, ROUND_TAG);
    runner()
        .run(&(any_hello(), any_hello(), 0_usize..6), |(t, s, which)| {
            let root = hello_chain_root(&t, &s);
            let (mut t2, mut s2) = (t.clone(), s.clone());
            match which {
                0 => t2.protocol = t2.protocol.wrapping_add(1),
                1 => t2.contract.push('x'),
                2 => t2.model_hash.0[5] ^= 1,
                3 => s2.protocol = s2.protocol.wrapping_add(1),
                4 => s2.contract.push('x'),
                _ => s2.model_hash.0[5] ^= 1,
            }
            prop_assert_ne!(hello_chain_root(&t2, &s2), root);
            Ok(())
        })
        .unwrap();
}

// ============================================================ F-SPT-010 answers

#[test]
fn test_SPP_010_a_proposal_must_answer_its_task() {
    let t = task(2, "t7", "bashrs-generated", "echo  a");
    let right = proposal(2, "t7", "echo a");
    let wrong_round = proposal(1, "t7", "echo a");
    let wrong_id = proposal(2, "t8", "echo a");
    assert!(answers(&t, &right));
    assert!(!answers(&t, &wrong_round));
    assert!(!answers(&t, &wrong_id));
    assert_eq!(accept_proposal(&t, &right), Ok(&right));
    for wrong in [&wrong_round, &wrong_id] {
        assert_eq!(
            accept_proposal(&t, wrong),
            Err(ProtocolError::WrongTask { round: 2 })
        );
        assert_eq!(
            chain(&[0; 32], &t, wrong, 0),
            Err(ProtocolError::WrongTask { round: 2 })
        );
    }
    assert!(chain(&[0; 32], &t, &right, 0).is_ok());

    // the teacher sends no verdict and asks for no reward
    let mine = hello("1.0.0", H_AB);
    let heldout = BTreeSet::new();
    let tasks = [spec("t7", "bashrs-generated", "echo  a")];
    let plan = TeacherPlan {
        hello: mine.clone(),
        run_seed: 42,
        heldout: &heldout,
        tasks: &tasks,
    };
    for wrong in [
        proposal(0, "t7", "echo a"),
        proposal(2, "t7", "echo a"),
        wrong_id,
    ] {
        let input = encode(&Message::Hello(mine.clone())) + &encode(&Message::Proposal(wrong));
        let mut output = Vec::new();
        let result = run_teacher(
            &mut BufReader::new(input.as_bytes()),
            &mut output,
            &plan,
            |_, _| panic!("no reward for a proposal that answers nothing"),
        );
        assert_eq!(result, Err(ProtocolError::WrongTask { round: 1 }));
        let sent = String::from_utf8(output).unwrap();
        assert!(
            !sent.contains("\"verdict\"") && !sent.contains("\"bye\""),
            "{sent}"
        );
    }

    // a run in which round 2 holds the round-1 proposal does not replay
    let run = run_of(vec![
        round(task(1, "a", "o", "x"), proposal(1, "a", "y"), 0.5),
        round(task(2, "b", "o", "x"), proposal(1, "a", "y"), 0.5),
    ]);
    assert_eq!(replay(&run), Err(ProtocolError::WrongTask { round: 2 }));
    runner()
        .run(
            &(any::<u32>(), any::<String>(), any::<u32>(), any::<String>()),
            |(r1, id1, r2, id2)| {
                let t = task(r1, &id1, "o", "s");
                let p = proposal(r2, &id2, "c");
                prop_assert_eq!(answers(&t, &p), r1 == r2 && id1 == id2);
                prop_assert_eq!(chain(&[1; 32], &t, &p, 0).is_ok(), r1 == r2 && id1 == id2);
                Ok(())
            },
        )
        .unwrap();
}

// =========================================================== F-SPT-012 teacher

#[test]
fn test_SPP_012_the_teacher_changes_only_on_promotion() {
    let (teacher, equal, lower, higher) = (cand(1, 7), cand(2, 7), cand(3, 6), cand(4, 8));
    assert_eq!(next_teacher(equal, teacher), teacher);
    assert_eq!(next_teacher(lower, teacher), teacher);
    assert_eq!(next_teacher(higher, teacher), higher);

    // 20 generations of arbitrary student scores: the hash changes exactly on promotion
    runner()
        .run(&proptest::collection::vec(0_u32..=200, 20), |scores| {
            let mut teacher = cand(0, 0);
            for (g, score) in scores.into_iter().enumerate() {
                let student = cand(u8::try_from(g + 1).unwrap(), score);
                let next = next_teacher(student, teacher);
                prop_assert_eq!(
                    next.model_hash() != teacher.model_hash(),
                    promote(&student, &teacher)
                );
                teacher = next;
            }
            Ok(())
        })
        .unwrap();

    // 3 x 0.75, 2 x 0.25, 195 gate failures with reward 0: a count of 5
    let mut rewards = vec![0.75; 3];
    rewards.extend([0.25; 2]);
    rewards.extend(vec![0.0; 195]);
    assert_eq!(heldout_score(&rewards), Ok(5));
    assert_eq!(heldout_score(&vec![1.0; HELDOUT_COUNT]), Ok(200));
    assert_eq!(heldout_score(&vec![0.0; HELDOUT_COUNT]), Ok(0));
    assert_eq!(heldout_score(&vec![f64::NAN; HELDOUT_COUNT]), Ok(0));
    assert_eq!(heldout_score(&[1.0; 3]), Err(ProtocolError::HeldoutSize(3)));
}

#[test]
fn test_SPP_012_only_finite_rewards_in_zero_exclusive_to_one_count() {
    let with = |value: f64| {
        let mut rewards = vec![0.0; HELDOUT_COUNT];
        rewards[0] = value;
        heldout_score(&rewards)
    };
    for counted in [1.0, 0.75, f64::MIN_POSITIVE, 5e-324] {
        assert_eq!(with(counted), Ok(1), "reward {counted}");
    }
    for not_counted in [
        0.0,
        -0.0,
        -0.5,
        -1.0,
        1.5,
        f64::MAX,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ] {
        assert_eq!(with(not_counted), Ok(0), "reward {not_counted}");
    }
    // 200 rewards of +inf cannot reach the top score
    assert_eq!(heldout_score(&vec![f64::INFINITY; HELDOUT_COUNT]), Ok(0));
}

// ============================================== F-SPT-007 two real OS processes
//
// The parent test is the student. It starts this very test binary again
// (`current_exe`), filtered to `helper_serve_teacher_on_stdio`, which serves the
// teacher on its stdin and stdout. libtest prints its own lines on the same
// stdout ("running 1 test", "test .. ok"), so the protocol is framed: every
// protocol line goes out as "\nSPP|<json>\n" (the leading newline puts it at the
// start of a line even after libtest's unfinished "test .. " text) and the
// student's reader drops every line that does not start with "SPP|". The
// teacher's final hash goes to stderr, which the harness leaves alone.

const SERVE_ENV: &str = "SPP_SERVE_TEACHER";
const LINE_TAG: &str = "SPP|";
const FINAL_TAG: &str = "SPP-FINAL ";
const HELPER: &str = "selfplay_protocol::tests::helper_serve_teacher_on_stdio";

/// Writes each flushed message as one tagged line in a single `write`.
struct TaggedWriter<W: Write> {
    inner: W,
    pending: Vec<u8>,
}

impl<W: Write> Write for TaggedWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.pending.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let mut framed = b"\n".to_vec();
        framed.extend_from_slice(LINE_TAG.as_bytes());
        framed.append(&mut self.pending);
        self.inner.write_all(&framed)?;
        self.inner.flush()
    }
}

/// Reads only the tagged lines of a stream, with the tag removed.
struct TaggedReader<R: BufRead> {
    inner: R,
    line: Vec<u8>,
    pos: usize,
}

impl<R: BufRead> TaggedReader<R> {
    fn new(inner: R) -> Self {
        Self {
            inner,
            line: Vec::new(),
            pos: 0,
        }
    }

    /// Read what is left, so the writer never meets a closed pipe.
    fn drain(&mut self) {
        let mut rest = Vec::new();
        self.inner.read_to_end(&mut rest).unwrap();
    }
}

impl<R: BufRead> Read for TaggedReader<R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let available = self.fill_buf()?;
        let n = available.len().min(out.len());
        out[..n].copy_from_slice(&available[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl<R: BufRead> BufRead for TaggedReader<R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        while self.pos >= self.line.len() {
            let mut raw = Vec::new();
            if self.inner.read_until(b'\n', &mut raw)? == 0 {
                return Ok(&[]);
            }
            if let Some(rest) = raw.strip_prefix(LINE_TAG.as_bytes()) {
                self.line = rest.to_vec();
                self.pos = 0;
            }
        }
        Ok(&self.line[self.pos..])
    }

    fn consume(&mut self, amt: usize) {
        self.pos = (self.pos + amt).min(self.line.len());
    }
}

fn fixed_tasks() -> [TaskSpec; 3] {
    [
        spec("t1", "bashrs-generated", "echo  a"),
        spec("t2", "licensed:MIT", "ls $x"),
        spec("t3", "other", "rm -rf $d/"),
    ]
}

fn fixed_reward(task: &Task, _: &Proposal) -> f64 {
    if task.round == 2 {
        0.75
    } else {
        0.25
    }
}

/// Not a test of its own: in the child process (`SPP_SERVE_TEACHER` set to
/// `<contract>|<model hash>`, with `|hang` added to sleep instead) it serves
/// the teacher on stdin and stdout; in a normal run the variable is absent and it returns at once.
#[test]
fn helper_serve_teacher_on_stdio() {
    let Ok(setting) = std::env::var(SERVE_ENV) else {
        return;
    };
    let mut parts = setting.splitn(3, '|');
    let (contract, model) = (parts.next().unwrap(), parts.next().unwrap());
    if parts.next() == Some("hang") {
        std::thread::sleep(std::time::Duration::from_secs(600));
        return;
    }
    let heldout: BTreeSet<String> = ["h1".to_string()].into();
    let tasks = fixed_tasks();
    let plan = TeacherPlan {
        hello: hello(contract, model),
        run_seed: 42,
        heldout: &heldout,
        tasks: &tasks,
    };
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut output = TaggedWriter {
        inner: std::io::stdout(),
        pending: Vec::new(),
    };
    match run_teacher(&mut input, &mut output, &plan, fixed_reward) {
        Ok(done) => eprintln!("{FINAL_TAG}{}", Hash32(done.final_hash()).to_hex()),
        Err(e) => eprintln!("SPP-ERR {e}"),
    }
}

struct Session {
    result: Result<Outcome, ProtocolError>,
    code_ok: bool,
    timed_out: bool,
    stderr: String,
}

/// Longest a child teacher may run before the watchdog kills it.
const CHILD_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);

/// Start a teacher process with this contract version and model hash and run
/// the student against it over the child's stdin and stdout.
fn session_with_teacher(contract: &str, model: &str) -> Session {
    run_session(&format!("{contract}|{model}"), CHILD_DEADLINE)
}

/// [`session_with_teacher`] with the helper's raw setting and a deadline: a
/// watchdog thread kills the child when `deadline` passes, which closes its
/// pipes and ends the student's read, so a hung child cannot block the test.
fn run_session(setting: &str, deadline: std::time::Duration) -> Session {
    use std::io::Read as _;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([HELPER, "--exact", "--nocapture", "--test-threads=1"])
        .env(SERVE_ENV, setting)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut to_teacher = child.stdin.take().unwrap();
    let mut from_teacher = TaggedReader::new(BufReader::new(child.stdout.take().unwrap()));
    let mut stderr_pipe = child.stderr.take().unwrap();
    let stderr_reader = std::thread::spawn(move || {
        let mut text = String::new();
        stderr_pipe.read_to_string(&mut text).unwrap();
        text
    });
    let child = Arc::new(Mutex::new(child));
    let timed_out = Arc::new(AtomicBool::new(false));
    let (finished, finished_rx) = mpsc::channel::<()>();
    let watchdog = {
        let (child, timed_out) = (Arc::clone(&child), Arc::clone(&timed_out));
        std::thread::spawn(move || {
            if finished_rx.recv_timeout(deadline) == Err(mpsc::RecvTimeoutError::Timeout) {
                timed_out.store(true, Ordering::SeqCst);
                child.lock().unwrap().kill().unwrap();
            }
        })
    };
    let result = run_student(
        &mut from_teacher,
        &mut to_teacher,
        &hello("1.0.0", H_AB),
        propose,
    );
    drop(to_teacher);
    from_teacher.drain();
    let status = loop {
        if let Some(status) = child.lock().unwrap().try_wait().unwrap() {
            break status;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    drop(finished);
    watchdog.join().unwrap();
    Session {
        result,
        code_ok: status.success(),
        timed_out: timed_out.load(Ordering::SeqCst),
        stderr: stderr_reader.join().unwrap(),
    }
}

#[test]
fn test_SPP_007_a_hung_teacher_process_is_killed_at_the_deadline() {
    let started = std::time::Instant::now();
    let session = run_session(
        &format!("1.0.0|{H_AB}|hang"),
        std::time::Duration::from_secs(2),
    );
    assert!(session.timed_out, "the watchdog did not fire");
    assert!(!session.code_ok, "a killed child is not a success");
    assert!(
        session.result.is_err(),
        "no run completes with a hung teacher"
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(30));
}

#[test]
fn test_SPP_007_two_real_processes_agree_on_the_final_hash() {
    let session = session_with_teacher("1.0.0", H_AB);
    assert!(!session.timed_out, "the teacher process hung");
    assert!(
        session.code_ok,
        "teacher process failed: {}",
        session.stderr
    );
    let student = session.result.unwrap();
    assert_eq!(student.run.rounds.len(), 3);
    let student_hex = Hash32(student.final_hash()).to_hex();
    let teacher_hex = session
        .stderr
        .lines()
        .find_map(|l| l.strip_prefix(FINAL_TAG))
        .unwrap_or_else(|| panic!("teacher printed no final hash: {}", session.stderr));
    assert_eq!(teacher_hex, student_hex, "the two processes disagree");
    // and both equal the replay of the recorded run
    assert_eq!(final_of(&student.run), student.final_hash());
    let heldout = heldout_set(&["h1"]);
    assert_eq!(audit(&student.run, 42, &heldout), Ok(student.final_hash()));
    assert_eq!(student.run.rounds[1].reward_bits, 0.75_f64.to_bits());
}

#[test]
fn test_SPP_007_a_teacher_process_with_another_model_or_contract_is_refused() {
    let other_model = "cd".repeat(32);
    for (contract, model, field) in [
        ("1.0.0", other_model.as_str(), "model_hash"),
        ("2.0.0", H_AB, "contract"),
    ] {
        let session = session_with_teacher(contract, model);
        assert!(!session.timed_out, "the teacher process hung");
        assert_eq!(
            session.result.map(|o| o.final_hash()),
            Err(ProtocolError::Mismatch(field)),
            "teacher {contract} {model}"
        );
        assert!(session.code_ok, "teacher process: {}", session.stderr);
        assert!(
            session.stderr.contains("SPP-ERR"),
            "the teacher saw the student leave: {}",
            session.stderr
        );
        assert!(!session.stderr.contains(FINAL_TAG));
    }
}

#[test]
fn test_SPP_010_observing_student_sees_each_verdict_before_the_next_task() {
    let tasks = [
        spec("t1", "bashrs-generated", "echo  a"),
        spec("t2", "licensed:MIT", "ls $x"),
        spec("t3", "other", "rm -rf $d/"),
    ];
    let heldout = heldout_set(&["h1"]);
    let mine = hello("1.0.0", H_AB);
    let (teacher_end, student_end) = UnixStream::pair().unwrap();
    let plan = TeacherPlan {
        hello: mine.clone(),
        run_seed: 42,
        heldout: &heldout,
        tasks: &tasks,
    };
    // every event of the student, in order: a proposal for round n, then the verdict of round n
    let events = std::sync::Mutex::new(Vec::<String>::new());
    let (teacher, student) = std::thread::scope(|scope| {
        let t = scope.spawn(|| {
            let mut input = BufReader::new(&teacher_end);
            let mut output = &teacher_end;
            run_teacher(&mut input, &mut output, &plan, |task, _| {
                f64::from(task.round) / 4.0
            })
        });
        let s = scope.spawn(|| {
            let mut input = BufReader::new(&student_end);
            let mut output = &student_end;
            run_student_observing(
                &mut input,
                &mut output,
                &mine,
                |task| {
                    events
                        .lock()
                        .unwrap()
                        .push(format!("propose {}", task.round));
                    propose(task)
                },
                |task, verdict| {
                    events.lock().unwrap().push(format!(
                        "learn {} {}",
                        task.round,
                        f64::from_bits(verdict.reward_bits)
                    ));
                },
            )
        });
        (t.join().unwrap().unwrap(), s.join().unwrap().unwrap())
    });
    assert_eq!(
        *events.lock().unwrap(),
        [
            "propose 1",
            "learn 1 0.25",
            "propose 2",
            "learn 2 0.5",
            "propose 3",
            "learn 3 0.75"
        ]
    );
    // the observing student is the same student: the run is the one the plain student records
    assert_eq!(teacher.run, student.run);
    assert_eq!(teacher.final_hash(), student.final_hash());
}
