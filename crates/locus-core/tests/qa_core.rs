//! QA core (concurrency + core logic): regression tests for bugs found
//! by probing task/lifecycle/messaging/tokens, plus a seeded random
//! operation-sequence property test with stronger invariants than
//! hardening_property (dependency gate on every entry to Starting,
//! no duplicate open tasks, completed only via a real completion).

use locus_core::{
    estimate_tokens, estimate_tokens_total, fits_budget, Checkpoint, LifecycleState as S,
    MessageBus, QueueError, Task, TaskQueue, MAX_MESSAGE_BODY_BYTES, SHARED,
};
use std::collections::{BTreeMap, BTreeSet};

fn q() -> TaskQueue {
    TaskQueue::with_coordinator(2, "michie")
}
fn t(id: &str, who: &str) -> Task {
    Task::new(id, format!("Task {id}")).with_assignee(who)
}
fn run_to_working(q: &mut TaskQueue, id: &str) {
    q.start(id).unwrap();
    q.transition(id, S::Working).unwrap();
}

#[test]
fn transition_cannot_bypass_dependency_gate() {
    let mut qq = q();
    qq.insert(t("base", "suro")).unwrap();
    qq.insert(t("top", "sweet").with_dependencies(vec!["base".into()]))
        .unwrap();
    assert!(matches!(
        qq.transition("top", S::Starting),
        Err(QueueError::DependenciesNotMet { .. })
    ));
    assert_eq!(qq.get("top").unwrap().state, S::Queued);
}

#[test]
fn insert_already_running_requires_met_dependencies() {
    let mut qq = q();
    qq.insert(t("base", "suro")).unwrap();
    for state in [S::Starting, S::Working, S::WaitingApproval, S::Checkpoint] {
        let mut run = t(&format!("run-{state}"), "sweet")
            .with_dependencies(vec!["base".into()]);
        run.state = state;
        assert!(
            matches!(qq.insert(run), Err(QueueError::DependenciesNotMet { .. })),
            "insert in {state} with unmet dep must be rejected"
        );
    }
    let mut fake = t("fake", "dipan");
    fake.state = S::Dormant;
    fake.checkpoint = Some(Checkpoint::new("never ran", "x"));
    qq.insert(fake).unwrap();
    assert!(!qq.get("fake").unwrap().is_completed());
}

#[test]
fn cancel_or_waiting_cannot_complete_and_unblock_dependents() {
    for via in [S::Cancelling, S::WaitingApproval, S::WaitingInput] {
        let mut qq = q();
        qq.insert(t("a", "sweet")).unwrap();
        qq.insert(t("b", "suro").with_dependencies(vec!["a".into()]))
            .unwrap();
        run_to_working(&mut qq, "a");
        qq.transition("a", via).unwrap();
        assert!(
            qq.complete_and_dormant("a", Checkpoint::new("partial", "x"))
                .is_err(),
            "complete from {via} must be rejected"
        );
        // Two-step bypass: checkpoint for context, then complete.
        qq.transition("a", S::Checkpoint).unwrap();
        assert!(
            qq.complete_and_dormant("a", Checkpoint::new("partial", "x"))
                .is_err(),
            "complete via Checkpoint from {via} must be rejected"
        );
        assert!(!qq.get("a").unwrap().is_completed());
        assert!(!qq.can_start("b"), "dependent must stay blocked ({via})");
    }
    let mut qq = q();
    qq.insert(t("a", "sweet")).unwrap();
    run_to_working(&mut qq, "a");
    qq.transition("a", S::WaitingApproval).unwrap();
    qq.transition("a", S::Working).unwrap();
    qq.complete_and_dormant("a", Checkpoint::new("done", "x")).unwrap();
    assert!(qq.get("a").unwrap().is_completed());
}

#[test]
fn stale_checkpoint_after_requeue_cancel_or_fail_is_not_completed() {
    let mut qq = q();
    qq.insert(t("a", "sweet")).unwrap();
    qq.insert(t("b", "suro").with_dependencies(vec!["a".into()]))
        .unwrap();
    run_to_working(&mut qq, "a");
    qq.complete_and_dormant("a", Checkpoint::new("v1", "x")).unwrap();
    assert!(qq.can_start("b"));
    qq.requeue("a").unwrap();
    assert!(!qq.can_start("b"));
    qq.cancel_and_dormant("a").unwrap();
    assert!(!qq.get("a").unwrap().is_completed());
    assert!(!qq.can_start("b"));
    let mut qq = q();
    qq.insert(t("a", "sweet")).unwrap();
    run_to_working(&mut qq, "a");
    qq.complete_and_dormant("a", Checkpoint::new("v1", "x")).unwrap();
    qq.requeue("a").unwrap();
    run_to_working(&mut qq, "a");
    qq.fail("a").unwrap();
    qq.cancel("a").unwrap();
    assert!(!qq.get("a").unwrap().is_completed());
    assert!(qq.get("a").unwrap().checkpoint.is_some(), "context retained");
}

#[test]
fn duplicate_open_cannot_enter_via_dormant_start_or_transition() {
    let mut qq = q();
    qq.insert(Task::new("t1", "Fix bug").with_assignee("suro")).unwrap();
    let mut d = Task::new("t2", "fix bug").with_assignee("suro");
    d.state = S::Dormant;
    qq.insert(d).unwrap();
    assert!(matches!(
        qq.start("t2"),
        Err(QueueError::DuplicateTask { .. })
    ));
    assert!(matches!(
        qq.transition("t2", S::Queued),
        Err(QueueError::DuplicateTask { .. })
    ));
    assert!(!qq.can_start("t2"));
}

#[test]
fn out_of_order_and_dependency_terminal_states() {
    let mut qq = q();
    qq.insert(t("a", "sweet")).unwrap();
    run_to_working(&mut qq, "a");
    qq.complete_and_dormant("a", Checkpoint::new("done", "x")).unwrap();
    assert!(qq.complete_and_dormant("a", Checkpoint::new("again", "x")).is_err(), "done twice");
    assert!(qq.cancel("a").is_err(), "cancel after done");
    assert!(qq.fail("a").is_err(), "fail after done");
    for kill in ["cancel", "fail"] {
        let mut qq = q();
        qq.insert(t("base", "suro")).unwrap();
        qq.insert(t("top", "sweet").with_dependencies(vec!["base".into()]))
            .unwrap();
        if kill == "cancel" {
            qq.cancel_and_dormant("base").unwrap();
        } else {
            run_to_working(&mut qq, "base");
            qq.fail("base").unwrap();
        }
        assert!(matches!(
            qq.start("top"),
            Err(QueueError::DependenciesNotMet { .. })
        ), "dep {kill}");
        assert!(qq.is_deadlocked(), "dep {kill} deadlocks dependent");
    }
    let mut qq = q();
    qq.insert(t("x", "sweet").with_dependencies(vec!["ghost".into()]))
        .unwrap();
    assert!(qq.start("x").is_err());
    assert_eq!(qq.check_deadlock().unwrap().missing_dependencies, vec!["ghost"]);
    assert!(matches!(
        qq.insert(t("y", "sweet").with_dependencies(vec![" ".into()])),
        Err(QueueError::InvalidTask(_))
    ));
    let mut qq = q();
    qq.insert(t("b", "suro")).unwrap();
    qq.insert(t("c", "sweet").with_dependencies(vec!["b".into(), "b".into()]))
        .unwrap();
    assert_eq!(qq.unmet_dependencies(qq.get("c").unwrap()), vec!["b"]);
}

#[test]
fn cycles_self_long_chain_and_closing_the_loop() {
    let mut qq = q();
    qq.insert(t("a", "sweet").with_dependencies(vec!["b".into()])).unwrap();
    assert!(matches!(
        qq.insert(t("b", "suro").with_dependencies(vec!["a".into()])),
        Err(QueueError::CycleDetected(_))
    ));
    assert!(matches!(
        qq.insert(t("s", "suro").with_dependencies(vec!["s".into()])),
        Err(QueueError::CycleDetected(_))
    ));
    let mut qq = q();
    let n = 5000;
    for i in (1..n).rev() {
        qq.insert(t(&format!("c{i}"), "sweet").with_dependencies(vec![format!("c{}", i + 1)]))
            .unwrap();
    }
    assert!(qq
        .insert(t(&format!("c{n}"), "suro").with_dependencies(vec!["c1".into()]))
        .is_err());
    qq.insert(t(&format!("c{n}"), "suro")).unwrap();
    assert_eq!(qq.len(), n);
}

#[test]
fn coordinator_id_matching_is_normalized() {
    let mut qq = q();
    for (id, who) in [("w1", "sweet"), ("w2", "suro"), ("c1", "Michie"), ("c2", " michie ")] {
        qq.insert(t(id, who)).unwrap();
    }
    qq.start("w1").unwrap();
    qq.start("w2").unwrap();
    qq.start("c1").unwrap();
    qq.start("c2").unwrap();
    assert_eq!(qq.active_worker_count(), 2);
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

type Snap = Vec<(String, S, Option<String>, bool, bool)>;
fn snap(qq: &TaskQueue) -> Snap {
    qq.tasks()
        .iter()
        .map(|x| (x.id.clone(), x.state, x.assignee.clone(), x.checkpoint.is_some(), x.completed))
        .collect()
}

#[test]
fn random_operation_sequences_hold_core_invariants() {
    let assignees: [Option<&str>; 5] =
        [Some("michie"), Some("Michie"), Some("sweet"), Some("suro"), None];
    let titles = ["Fix bug", "fix  bug", "Build UI", "Write docs", "Fix bug!"];
    let mut total_ops = 0usize;
    for seed in [0xC0FF_EE01u64, 0xC0FF_EE02, 0xC0FF_EE03] {
        let mut rng = Rng(seed);
        let mut qq = q();
        let mut next_id = 0usize;
        let mut inserted = 0usize;
        let mut removed = 0usize;
        for step in 0..4000 {
            total_ops += 1;
            let before = snap(&qq);
            let prev_states: BTreeMap<String, S> =
                qq.tasks().iter().map(|x| (x.id.clone(), x.state)).collect();
            let existing: Vec<String> = qq.tasks().iter().map(|x| x.id.clone()).collect();
            let pick = |rng: &mut Rng| existing[rng.below(existing.len())].clone();
            let succeeded = match rng.below(11) {
                0..=2 => {
                    next_id += 1;
                    let mut task = Task::new(
                        format!("t{next_id}"),
                        titles[rng.below(titles.len())],
                    );
                    if let Some(a) = assignees[rng.below(assignees.len())] {
                        task = task.with_assignee(a);
                    }
                    if !existing.is_empty() && rng.below(3) == 0 {
                        let dep = pick(&mut rng);
                        task = task.with_dependencies(vec![dep]);
                    }
                    if rng.below(4) == 0 {
                        task.state = S::ALL[rng.below(S::ALL.len())];
                    }
                    let ok = qq.insert(task).is_ok();
                    if ok {
                        inserted += 1;
                    }
                    ok
                }
                3 if !existing.is_empty() => {
                    let id = pick(&mut rng);
                    let deps_ok = qq
                        .get(&id)
                        .map(|x| qq.unmet_dependencies(x).is_empty())
                        .unwrap_or(false);
                    let ok = qq.start(&id).is_ok();
                    if ok {
                        assert!(deps_ok, "seed {seed} step {step}: {id} started with unmet deps");
                    }
                    ok
                }
                4 if !existing.is_empty() => {
                    let id = pick(&mut rng);
                    let to = S::ALL[rng.below(S::ALL.len())];
                    let from = qq.get(&id).unwrap().state;
                    let deps_ok = qq.unmet_dependencies(qq.get(&id).unwrap()).is_empty();
                    let ok = qq.transition(&id, to).is_ok();
                    if ok {
                        assert_eq!(qq.get(&id).unwrap().state, to, "transition must be one step");
                    }
                    if ok && to == S::Starting && matches!(from, S::Queued | S::Dormant) {
                        assert!(deps_ok, "seed {seed} step {step}: transition bypassed deps");
                    }
                    ok
                }
                5 if !existing.is_empty() => {
                    let id = pick(&mut rng);
                    let from = qq.get(&id).unwrap().state;
                    let ok = qq
                        .complete_and_dormant(&id, Checkpoint::new("done", "test"))
                        .is_ok();
                    if ok {
                        assert!(
                            matches!(from, S::Working | S::Verifying | S::Checkpoint),
                            "seed {seed} step {step}: completed from {from}"
                        );
                    }
                    ok
                }
                6 if !existing.is_empty() => {
                    let id = pick(&mut rng);
                    match rng.below(4) {
                        0 => qq.cancel_and_dormant(&id).is_ok(),
                        1 => qq.fail(&id).is_ok(),
                        2 => qq.recover(&id).is_ok(),
                        _ => qq.requeue(&id).is_ok(),
                    }
                }
                7 => qq.start_next().map(|_| true).unwrap_or(false),
                8 if !existing.is_empty() => {
                    let id = pick(&mut rng);
                    let target = assignees[rng.below(assignees.len())];
                    qq.assign(&id, target.map(str::to_string)).is_ok()
                }
                9 if !existing.is_empty() => {
                    let id = pick(&mut rng);
                    let ok = qq.remove(&id).is_some();
                    if ok {
                        removed += 1;
                    }
                    ok
                }
                10 if !existing.is_empty() => {
                    let id = pick(&mut rng);
                    qq.cancel(&id).is_ok()
                }
                _ => true,
            };
            if !succeeded {
                assert_eq!(snap(&qq), before, "seed {seed} step {step}: rejected op mutated queue");
            }
            assert!(qq.active_worker_count() <= 2, "cap violated seed {seed} step {step}");
            assert_eq!(qq.len(), inserted - removed, "task lost/duplicated");
            let mut ids = BTreeSet::new();
            let mut seqs = BTreeSet::new();
            let mut open_keys = BTreeSet::new();
            for task in qq.tasks() {
                assert!(ids.insert(task.id.clone()), "duplicate id");
                assert!(seqs.insert(task.created_seq), "duplicate seq");
                if task.state.is_open() {
                    let key = (
                        locus_core::normalize_title(&task.title),
                        task.assignee.clone().unwrap_or_default().trim().to_ascii_lowercase(),
                    );
                    assert!(open_keys.insert(key), "duplicate open task {}", task.id);
                }
                if task.is_completed() {
                    assert!(task.state.is_dormant() && task.checkpoint.is_some());
                }
                if let Some(&prev) = prev_states.get(&task.id) {
                    if prev != task.state {
                        // Composite ops (cancel_and_dormant,
                        // complete_and_dormant) are two legal steps;
                        // single-step ops assert exactness above.
                        let legal = prev.can_transition_to(task.state)
                            || S::ALL.iter().any(|mid| {
                                prev.can_transition_to(*mid) && mid.can_transition_to(task.state)
                            });
                        assert!(
                            legal,
                            "illegal transition {prev} -> {} for {}",
                            task.state,
                            task.id
                        );
                    }
                }
            }
        }
    }
    assert_eq!(total_ops, 12_000);
}

#[test]
fn messaging_flood_order_unicode_and_caps() {
    let mut bus = MessageBus::new("michie", 100);
    // No roster in the bus: unknown/dormant recipients are accepted and
    // logged (delivery is the caller's problem) — pinned behavior.
    bus.send("sweet", "ghost-agent", None, "hi").unwrap();
    bus.send(" sweet ", " suro ", None, "halo 🎉 é漢字").unwrap();
    assert_eq!(bus.visible_to("suro").len(), 1);
    assert_eq!(bus.visible_to("michie").len(), 2);
    for i in 0..10_000 {
        bus.send("sweet", SHARED, None, format!("flood {i}")).unwrap();
    }
    assert_eq!(bus.len(), 10_002);
    assert!(bus.messages().windows(2).all(|w| w[1].seq == w[0].seq + 1));
    assert_eq!(bus.messages().last().unwrap().body, "flood 9999");
    let before = bus.len();
    bus.send("sweet", "suro", None, "x".repeat(MAX_MESSAGE_BODY_BYTES)).unwrap();
    assert!(bus.send("sweet", "suro", None, "x".repeat(MAX_MESSAGE_BODY_BYTES + 1)).is_err());
    assert_eq!(bus.len(), before + 1);
    for i in 0..100 {
        bus.send("sweet", "suro", Some("t1"), format!("m{i}")).unwrap();
    }
    assert!(bus.send("sweet", "suro", Some("t1"), "one too many").is_err());
    assert_eq!(bus.count_for_task("t1"), 100);
}

#[test]
fn lifecycle_spawn_stop_cycles_and_restart_recovery() {
    let mut qq = q();
    qq.insert(t("a", "sweet")).unwrap();
    for i in 0..1000 {
        run_to_working(&mut qq, "a");
        assert_eq!(qq.active_worker_count(), 1);
        qq.complete_and_dormant("a", Checkpoint::new(format!("cycle {i}"), "test"))
            .unwrap();
        assert_eq!(qq.active_worker_count(), 0, "dormant must hold no worker slot");
        assert!(qq.get("a").unwrap().is_completed());
        if i < 999 {
            qq.requeue("a").unwrap();
        }
    }
    let mut qq = q();
    qq.insert(t("done1", "sweet")).unwrap();
    qq.insert(t("run1", "suro")).unwrap();
    qq.insert(t("wait1", "dipan").with_dependencies(vec!["done1".into()]))
        .unwrap();
    run_to_working(&mut qq, "done1");
    qq.complete_and_dormant("done1", Checkpoint::new("done", "x")).unwrap();
    run_to_working(&mut qq, "run1");
    let persisted: Vec<Task> = qq.tasks().to_vec();
    let mut restored = q();
    for task in persisted {
        restored.insert(task).unwrap();
    }
    assert!(restored.get("done1").unwrap().is_completed());
    assert_eq!(restored.active_worker_count(), 1);
    assert!(restored.can_start("wait1"));
    // Crash before checkpoint: inconsistent persisted state is rejected
    // loudly on restore instead of silently resuming.
    let mut bad = t("bad", "sweet").with_dependencies(vec!["never-done".into()]);
    bad.state = S::Working;
    assert!(restored.insert(bad).is_err());
    let mut partial = t("partial", "suro");
    partial.state = S::Checkpoint;
    partial.checkpoint = Some(Checkpoint::new("half", "x"));
    let mut qq2 = q();
    qq2.insert(partial).unwrap();
    qq2.finish_checkpoint("partial").unwrap();
    assert!(!qq2.get("partial").unwrap().is_completed());
}

#[test]
fn token_budget_edges() {
    assert_eq!(estimate_tokens(""), 0);
    assert!(fits_budget("", 0));
    assert!(!fits_budget("a", 0));
    assert_eq!(estimate_tokens("🎉🎉🎉🎉"), 4); // 16 UTF-8 bytes / 4
    assert_eq!(estimate_tokens("e\u{301}e\u{301}e\u{301}e\u{301}"), 3); // 12 bytes / 4
    assert_eq!(estimate_tokens(&"x".repeat(1_000_000)), 250_000);
    assert_eq!(estimate_tokens_total(["abcd", "", "🎉🎉🎉🎉🎉"]), 6); // 1 + 0 + 20/4
    assert!(fits_budget(&"x".repeat(8192), 2048));
    assert!(!fits_budget(&"x".repeat(8193), 2048));
}
