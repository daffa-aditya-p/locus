//! Hardening wave 2: deterministic property / fuzz-ish tests.
//!
//! No new crates: a hand-rolled xorshift64* PRNG with fixed seeds drives
//! (a) generated valid TOML documents (serialize -> parse -> serialize ->
//! parse must be a fixed point), (b) random mutations of a seed document
//! and random garbage (parser must never panic; a successful parse must
//! round-trip), (c) random lifecycle/queue operation sequences (worker
//! cap and other invariants after every op; a rejected op must leave the
//! queue unchanged), and (d) config TOML round-trips with hostile strings.
//!
//! Iteration counts are bounded so the whole file runs in well under 10s.
//! Seeds are fixed: a failure reproduces byte-for-byte.
//!
//! Wave-2 hardening found two bugs this file originally excluded —
//! deeply nested arrays / dotted keys overflowed the parser stack, and
//! `TaskQueue::assign` could move an active coordinator task to a
//! worker while the cap was full. Both are fixed in `src/` and covered
//! by `regression_depth_caps_and_assign_cap` below; the random queue
//! sequences now include active-task assigns.

use locus_core::{
    parse_toml, Checkpoint, Config, LifecycleState, Priority, Task, TaskQueue, TomlTable, TomlValue,
};
use std::collections::BTreeSet;

// ------------------------------------------------------------------ PRNG

/// xorshift64* — tiny, deterministic, good enough for mutation fuzzing.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        // Zero is a fixed point for xorshift; never allow it.
        Rng(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform-ish in `0..n` (modulo bias is irrelevant here).
    fn below(&mut self, n: usize) -> usize {
        assert!(n > 0);
        (self.next_u64() % n as u64) as usize
    }

    fn chance(&mut self, num: usize, den: usize) -> bool {
        self.below(den) < num
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
}

// ------------------------------------------------------- TOML serializer
// Test-local serializer for the parser's public value type, covering
// exactly what the subset parser can produce (no inline tables, so no
// Table inside an Array). Used to assert parse/serialize fixed points.

fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) == 0x7f => {
                out.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn value_str(v: &TomlValue) -> String {
    match v {
        TomlValue::String(s) => quote(s),
        TomlValue::Integer(i) => i.to_string(),
        TomlValue::Bool(b) => b.to_string(),
        TomlValue::Array(items) => {
            let inner: Vec<String> = items.iter().map(value_str).collect();
            format!("[{}]", inner.join(", "))
        }
        // The subset parser cannot produce these inside an array.
        TomlValue::Table(_) | TomlValue::ArrayOfTables(_) => {
            panic!("table nested in array value: {v:?}")
        }
    }
}

fn write_table(out: &mut String, path: &[String], table: &TomlTable) {
    if !path.is_empty() {
        out.push_str(&format!("[{}]\n", path.join(".")));
    }
    // Scalars/arrays first: after a [section] header, bare keys would
    // belong to that section instead of this table.
    for (k, v) in table {
        if !matches!(v, TomlValue::Table(_) | TomlValue::ArrayOfTables(_)) {
            out.push_str(&format!("{k} = {}\n", value_str(v)));
        }
    }
    for (k, v) in table {
        match v {
            TomlValue::Table(inner) => {
                let mut p = path.to_vec();
                p.push(k.clone());
                write_table(out, &p, inner);
            }
            TomlValue::ArrayOfTables(list) => {
                for entry in list {
                    let mut p = path.to_vec();
                    p.push(k.clone());
                    out.push_str(&format!("[[{}]]\n", p.join(".")));
                    // Entry scalars, then any nested tables as sections
                    // would be ambiguous under [[..]]; the parser cannot
                    // produce nested tables inside an array-of-tables
                    // entry except via dotted keys, which serialize back
                    // as dotted keys here.
                    write_entry(out, entry, &[]);
                }
            }
            _ => {}
        }
    }
}

fn write_entry(out: &mut String, table: &TomlTable, prefix: &[String]) {
    for (k, v) in table {
        let mut p = prefix.to_vec();
        p.push(k.clone());
        match v {
            TomlValue::Table(inner) => write_entry(out, inner, &p),
            TomlValue::ArrayOfTables(_) => {
                panic!("array of tables nested in array-of-tables entry: {v:?}")
            }
            _ => out.push_str(&format!("{} = {}\n", p.join("."), value_str(v))),
        }
    }
}

fn serialize(table: &TomlTable) -> String {
    let mut out = String::new();
    write_table(&mut out, &[], table);
    out
}

/// Parse `text`; on success the value must survive serialize -> parse
/// unchanged, and any error must carry a plausible line number.
fn assert_round_trip(text: &str) {
    match parse_toml(text) {
        Ok(table) => {
            let serialized = serialize(&table);
            let reparsed = parse_toml(&serialized).unwrap_or_else(|e| {
                panic!(
                    "reparse failed: {e}\n--- input ---\n{text}\n--- serialized ---\n{serialized}"
                )
            });
            assert_eq!(
                table, reparsed,
                "round-trip changed value\n--- input ---\n{text}\n--- serialized ---\n{serialized}"
            );
        }
        Err(e) => {
            if let Some(line) = e.line {
                let max = text.lines().count().max(1);
                assert!(
                    (1..=max).contains(&line),
                    "error line {line} out of range 1..={max} for input {text:?}: {e}"
                );
            }
        }
    }
}

// ------------------------------------------------------------- generators

const STRING_PIECES: &[&str] = &[
    "",
    "plain",
    "with \"quotes\"",
    "back\\slash",
    "hash # inside",
    "equals = inside",
    "brackets [x]",
    "new\nline",
    "tab\there",
    "carriage\rreturn",
    "unicode é漢字🎉",
    "control\u{1}\u{1f}\u{7f}",
    "'single quotes'",
    "trailing space ",
    " leading space",
    "true",
    "12345",
];

fn gen_string(rng: &mut Rng) -> String {
    let mut s = String::new();
    for _ in 0..rng.below(3) {
        s.push_str(rng.pick(STRING_PIECES));
    }
    s
}

fn gen_value(rng: &mut Rng, depth: usize) -> TomlValue {
    match rng.below(if depth >= 3 { 3 } else { 4 }) {
        0 => TomlValue::String(gen_string(rng)),
        1 => TomlValue::Integer(match rng.below(5) {
            0 => i64::MIN,
            1 => i64::MAX,
            2 => 0,
            3 => -(rng.below(1_000_000) as i64),
            _ => rng.below(1_000_000) as i64,
        }),
        2 => TomlValue::Bool(rng.chance(1, 2)),
        _ => TomlValue::Array(
            (0..rng.below(4))
                .map(|_| gen_value(rng, depth + 1))
                .collect(),
        ),
    }
}

fn gen_table(rng: &mut Rng, keys: &[&str]) -> TomlTable {
    let mut table = TomlTable::new();
    for key in keys {
        if rng.chance(3, 4) {
            table.insert(key.to_string(), gen_value(rng, 0));
        }
    }
    table
}

#[test]
fn generated_toml_documents_round_trip() {
    let mut rng = Rng::new(0x10C0_5EED_0001);
    for case in 0..600 {
        let mut root = gen_table(&mut rng, &["name", "count", "enabled", "tags"]);
        if rng.chance(3, 4) {
            root.insert(
                "workspace".to_string(),
                TomlValue::Table(gen_table(&mut rng, &["name", "limit", "flags"])),
            );
        }
        if rng.chance(1, 2) {
            let mut nested = TomlTable::new();
            nested.insert(
                "inner".to_string(),
                TomlValue::Table(gen_table(&mut rng, &["depth", "label"])),
            );
            nested.insert("own".to_string(), gen_value(&mut rng, 0));
            root.insert("outer".to_string(), TomlValue::Table(nested));
        }
        if rng.chance(3, 4) {
            // At least one entry: an empty array of tables has no TOML
            // representation in this subset (`agents = []` is an array).
            let agents = (0..1 + rng.below(3))
                .map(|_| gen_table(&mut rng, &["id", "role", "skills", "priority"]))
                .collect();
            root.insert("agents".to_string(), TomlValue::ArrayOfTables(agents));
        }
        let text = serialize(&root);
        let parsed = parse_toml(&text)
            .unwrap_or_else(|e| panic!("case {case}: generated doc rejected: {e}\n{text}"));
        assert_eq!(root, parsed, "case {case}: generated doc changed\n{text}");
        assert_round_trip(&text);
    }
}

const SEED_DOC: &str = "\
# seed comment
title = \"locus # not a comment\"
count = -1_000
enabled = true
tags = [\"a\", 'b', [1, 2], \"x\\\"y\\n\\u00e9\"]

[workspace]
name = \"home\"
max_concurrent_workers = 2
nested.deep = [true, false]

[[agents]]
id = \"michie\"
role = \"coordinator\"
skills = [\"plan\"]

[[agents]]
id = \"sweet\"
role = \"worker\"
priority = 3
";

#[test]
fn mutated_toml_never_panics_and_round_trips_when_valid() {
    let alphabet: Vec<char> = "ab =\"'[]#.,\n\t0123456789truefals_-\\u{}"
        .chars()
        .collect();
    let mut rng = Rng::new(0x10C0_5EED_0002);
    let mut ok_count = 0usize;
    for _ in 0..4_000 {
        let mut chars: Vec<char> = SEED_DOC.chars().collect();
        for _ in 0..1 + rng.below(6) {
            if chars.is_empty() {
                break;
            }
            let pos = rng.below(chars.len());
            match rng.below(4) {
                0 => {
                    chars.remove(pos);
                }
                1 => chars.insert(pos, *rng.pick(&alphabet)),
                2 => chars[pos] = *rng.pick(&alphabet),
                _ => {
                    // Duplicate a short slice (bounded growth).
                    let len = 1 + rng.below(8.min(chars.len() - pos));
                    let slice: Vec<char> = chars[pos..pos + len].to_vec();
                    for (i, c) in slice.into_iter().enumerate() {
                        chars.insert(pos + i, c);
                    }
                }
            }
        }
        let text: String = chars.into_iter().collect();
        if parse_toml(&text).is_ok() {
            ok_count += 1;
        }
        assert_round_trip(&text);
    }
    // Guard against a mutation set that never produces valid input
    // (which would make the round-trip half of this test vacuous).
    assert!(
        ok_count > 100,
        "only {ok_count}/4000 mutations parsed; round-trip coverage too thin"
    );
}

#[test]
fn garbage_toml_never_panics() {
    let alphabet: Vec<char> = "ab =\"'[]#.,\n0123456789_-\\u{}:eE+".chars().collect();
    let mut rng = Rng::new(0x10C0_5EED_0003);
    for _ in 0..4_000 {
        let len = rng.below(120);
        let text: String = (0..len).map(|_| *rng.pick(&alphabet)).collect();
        assert_round_trip(&text);
    }
}

#[test]
fn config_round_trips_with_hostile_strings() {
    let mut rng = Rng::new(0x10C0_5EED_0004);
    for case in 0..300 {
        let mut cfg = Config::default_locus();
        cfg.workspace_name = gen_string(&mut rng);
        cfg.max_concurrent_workers = 1 + rng.below(2); // cap keras 1..=2 (QA-SEC-03)
        cfg.memory.core_tokens = 1 + rng.below(8192);
        cfg.memory.retrieved_tokens = 1 + rng.below(8192);
        cfg.max_messages_per_task = rng.below(500);
        for agent in &mut cfg.agents {
            // Display names are validated (<=64 chars, no control
            // chars) at load, so generate within that contract.
            agent.name = gen_string(&mut rng)
                .chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect();
            agent.specialty = gen_string(&mut rng);
            agent.personality = gen_string(&mut rng);
            agent.skills = (0..rng.below(3)).map(|_| gen_string(&mut rng)).collect();
            agent.model = if rng.chance(1, 2) {
                Some(gen_string(&mut rng))
            } else {
                None
            };
            // Parsing normalizes an empty/whitespace model to None
            // (config.rs agent_from_table, covered by its own tests),
            // so Some("") is not a round-trip fixed point by design.
            if agent.model.as_deref().is_some_and(|m| m.trim().is_empty()) {
                agent.model = None;
            }
        }
        let text = cfg.to_toml_string();
        let parsed = Config::from_toml_str(&text)
            .unwrap_or_else(|e| panic!("case {case}: own TOML rejected: {e}\n{text}"));
        assert_eq!(
            cfg, parsed,
            "case {case}: config round-trip changed\n{text}"
        );
    }
}

// --------------------------------------------------------------- lifecycle

#[test]
fn lifecycle_random_sequences_respect_transition_table() {
    let mut rng = Rng::new(0x10C0_5EED_0005);
    for _ in 0..2_000 {
        let mut state = *rng.pick(&LifecycleState::ALL);
        for _ in 0..40 {
            // Names always round-trip, whatever state we are in.
            assert_eq!(LifecycleState::parse(state.as_str()), Some(state));
            assert!(!state.allowed_next().is_empty(), "{state} is a dead end");
            assert!(!state.can_transition_to(state), "self-transition legal");
            let next = *rng.pick(&LifecycleState::ALL);
            let before = state;
            match state.transition_to(next) {
                Ok(()) => {
                    assert!(before.can_transition_to(next));
                    assert_eq!(state, next);
                }
                Err(e) => {
                    assert!(!before.can_transition_to(next));
                    assert_eq!(state, before, "failed transition moved state");
                    assert_eq!((e.from, e.to), (before, next));
                }
            }
        }
    }
    // Every state can reach Dormant (a run can always be wound down).
    for start in LifecycleState::ALL {
        let mut seen = BTreeSet::new();
        let mut stack = vec![start];
        while let Some(s) = stack.pop() {
            if seen.insert(s.as_str()) {
                stack.extend_from_slice(s.allowed_next());
            }
        }
        assert!(seen.contains("dormant"), "{start} cannot reach dormant");
    }
}

// ------------------------------------------------------------------- queue

type Snapshot = Vec<(String, LifecycleState, Option<String>, bool)>;

fn snapshot(queue: &TaskQueue) -> Snapshot {
    queue
        .tasks()
        .iter()
        .map(|t| {
            (
                t.id.clone(),
                t.state,
                t.assignee.clone(),
                t.checkpoint.is_some(),
            )
        })
        .collect()
}

fn assert_queue_invariants(queue: &TaskQueue, cap: usize) {
    assert!(
        queue.active_worker_count() <= cap,
        "worker cap violated: {} active, cap {cap}\n{:?}",
        queue.active_worker_count(),
        snapshot(queue)
    );
    // active_worker_count agrees with a manual recount (coordinator exempt).
    let manual = queue
        .tasks()
        .iter()
        .filter(|t| t.state.is_active() && t.assignee.as_deref() != queue.coordinator_id())
        .count();
    assert_eq!(queue.active_worker_count(), manual);
    let mut ids = BTreeSet::new();
    let mut seqs = BTreeSet::new();
    for task in queue.tasks() {
        assert!(ids.insert(task.id.as_str()), "duplicate id {}", task.id);
        assert!(task.created_seq > 0, "task {} has no seq", task.id);
        assert!(
            seqs.insert(task.created_seq),
            "duplicate created_seq {}",
            task.created_seq
        );
        if task.is_completed() {
            assert!(task.state.is_dormant() && task.checkpoint.is_some());
        }
    }
}

#[test]
fn queue_random_operations_hold_invariants() {
    const CAP: usize = 2;
    let assignees: [Option<&str>; 4] = [Some("michie"), Some("sweet"), Some("suro"), None];
    let priorities = [
        Priority::Low,
        Priority::Normal,
        Priority::High,
        Priority::Critical,
    ];
    let mut rng = Rng::new(0x10C0_5EED_0006);

    for round in 0..120 {
        let mut queue = TaskQueue::with_coordinator(CAP, "michie");
        let mut next_id = 0usize;
        for step in 0..160 {
            let before = snapshot(&queue);
            let existing: Vec<String> = queue.tasks().iter().map(|t| t.id.clone()).collect();
            // Ok(true) = op succeeded, Ok(false) = op rejected (must be
            // a no-op), Err = test bug.
            let outcome: Result<bool, String> = match rng.below(10) {
                // Insert (sometimes pre-active, sometimes dependent).
                0..=2 => {
                    next_id += 1;
                    let id = format!("t{next_id}");
                    let mut task = Task::new(&id, format!("task {round}-{next_id}"))
                        .with_priority(*rng.pick(&priorities));
                    if let Some(a) = rng.pick(&assignees) {
                        task = task.with_assignee(*a);
                    }
                    if !existing.is_empty() && rng.chance(1, 3) {
                        task = task.with_dependencies(vec![rng.pick(&existing).clone()]);
                    }
                    if rng.chance(1, 4) {
                        task.state = *rng.pick(&LifecycleState::ALL);
                    }
                    Ok(queue.insert(task).is_ok())
                }
                3 if !existing.is_empty() => {
                    let id = rng.pick(&existing).clone();
                    Ok(queue.start(&id).is_ok())
                }
                4 if !existing.is_empty() => {
                    let id = rng.pick(&existing).clone();
                    let to = *rng.pick(&LifecycleState::ALL);
                    Ok(queue.transition(&id, to).is_ok())
                }
                5 if !existing.is_empty() => {
                    let id = rng.pick(&existing).clone();
                    Ok(queue
                        .complete_and_dormant(&id, Checkpoint::new("done", "test"))
                        .is_ok())
                }
                6 if !existing.is_empty() => {
                    let id = rng.pick(&existing).clone();
                    match rng.below(4) {
                        0 => Ok(queue.cancel_and_dormant(&id).is_ok()),
                        1 => Ok(queue.fail(&id).is_ok()),
                        2 => Ok(queue.recover(&id).is_ok()),
                        _ => Ok(queue.requeue(&id).is_ok()),
                    }
                }
                7 => Ok(queue.start_next().map(|_| true).unwrap_or(false)),
                8 if !existing.is_empty() => {
                    let id = rng.pick(&existing).clone();
                    let target = *rng.pick(&assignees);
                    Ok(queue.assign(&id, target.map(str::to_string)).is_ok())
                }
                9 if !existing.is_empty() => {
                    let id = rng.pick(&existing).clone();
                    Ok(queue.remove(&id).is_some())
                }
                _ => Ok(true), // no existing task to act on
            };
            let succeeded = outcome.unwrap();
            if !succeeded {
                assert_eq!(
                    snapshot(&queue),
                    before,
                    "rejected op mutated the queue (round {round} step {step})"
                );
            }
            assert_queue_invariants(&queue, CAP);
        }
    }
}

#[test]
fn regression_depth_caps_and_assign_cap() {
    // 20k nested arrays / dotted segments: ConfigError, not stack abort.
    let deep_array = format!("k = {}1{}", "[".repeat(20_000), "]".repeat(20_000));
    assert!(parse_toml(&deep_array).is_err());
    let deep_key = format!("{} = 1", vec!["a"; 20_000].join("."));
    assert!(parse_toml(&deep_key).is_err());
    // Sane nesting still parses.
    assert!(parse_toml("k = [[[[1]]]]\na.b.c = 2").is_ok());

    // Active coordinator task cannot be reassigned to a worker at cap.
    let mut q = TaskQueue::with_coordinator(2, "michie");
    for (id, who) in [("t1", "sweet"), ("t2", "suro"), ("t0", "michie")] {
        q.insert(Task::new(id, format!("Task {id}")).with_assignee(who))
            .unwrap();
        q.transition(id, LifecycleState::Starting).unwrap();
        q.transition(id, LifecycleState::Working).unwrap();
    }
    assert!(q.assign("t0", Some("dipan".to_string())).is_err());
    assert_eq!(q.active_worker_count(), 2);
}
