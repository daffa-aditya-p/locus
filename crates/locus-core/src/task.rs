//! Tasks, checkpoints, handoffs, and the concurrency-capped task queue.
//!
//! The queue is the single place that enforces LOCUS's core scheduling
//! rules, deterministically and in memory:
//!
//! - at most `max_concurrent_workers` workers active at once
//!   (active = Starting/Working/Verifying/Checkpoint/Recovering);
//!   the coordinator is exempt;
//! - ready tasks dispatch by priority (highest first), then FIFO;
//! - duplicate open tasks (same normalized title + assignee) are rejected;
//! - dependency cycles are rejected on insert;
//! - completion flows Working/Verifying → Checkpoint → Dormant, leaving a
//!   structured [`Checkpoint`] so the next run (any engine) can resume.

use crate::lifecycle::{LifecycleError, LifecycleState};
use std::fmt;
use std::str::FromStr;

/// Task priority. Higher dispatches first among ready tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
    Critical,
}

impl Priority {
    pub fn as_str(&self) -> &'static str {
        match self {
            Priority::Low => "low",
            Priority::Normal => "normal",
            Priority::High => "high",
            Priority::Critical => "critical",
        }
    }

    pub fn parse(s: &str) -> Option<Priority> {
        match s.trim().to_ascii_lowercase().as_str() {
            "low" => Some(Priority::Low),
            "normal" | "medium" => Some(Priority::Normal),
            "high" => Some(Priority::High),
            "critical" | "urgent" => Some(Priority::Critical),
            _ => None,
        }
    }
}

impl fmt::Display for Priority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Priority {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Priority::parse(s).ok_or_else(|| format!("unknown priority: {s:?}"))
    }
}

/// Structured resume point left when a task checkpoints/completes.
/// Engine-agnostic: any engine can pick the work up from this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    /// What was done / where things stand, in plain language.
    pub summary: String,
    pub files_changed: Vec<String>,
    pub next_steps: Vec<String>,
    /// Engine that produced this checkpoint, e.g. `"agy"`.
    pub engine: String,
    /// Optional engine-native session reference for exact resume.
    pub session_ref: Option<String>,
}

impl Checkpoint {
    pub fn new(summary: impl Into<String>, engine: impl Into<String>) -> Self {
        Checkpoint {
            summary: summary.into(),
            files_changed: Vec::new(),
            next_steps: Vec::new(),
            engine: engine.into(),
            session_ref: None,
        }
    }
}

/// Structured handoff of a task from one agent to another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handoff {
    /// Agent id handing off.
    pub from: String,
    /// Agent id receiving.
    pub to: String,
    pub task_id: String,
    pub summary: String,
    /// Files/URLs/ids the receiver needs.
    pub artifacts: Vec<String>,
    pub open_questions: Vec<String>,
}

impl Handoff {
    pub fn new(
        from: impl Into<String>,
        to: impl Into<String>,
        task_id: impl Into<String>,
        summary: impl Into<String>,
    ) -> Self {
        Handoff {
            from: from.into(),
            to: to.into(),
            task_id: task_id.into(),
            summary: summary.into(),
            artifacts: Vec::new(),
            open_questions: Vec::new(),
        }
    }

    /// Build a handoff from a task's checkpoint (empty summary/artifacts if
    /// the task has not checkpointed yet).
    pub fn from_task(task: &Task, from: impl Into<String>, to: impl Into<String>) -> Self {
        let mut h = Handoff::new(from, to, task.id.clone(), "");
        if let Some(cp) = &task.checkpoint {
            h.summary = cp.summary.clone();
            h.artifacts = cp.files_changed.clone();
            h.open_questions = cp.next_steps.clone();
        }
        h
    }
}

/// One unit of delegated work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub description: String,
    /// Agent id, or `None` if unassigned.
    pub assignee: Option<String>,
    pub priority: Priority,
    pub state: LifecycleState,
    /// Monotonic insertion sequence assigned by [`TaskQueue::insert`]
    /// (overwrites whatever was set here; 0 = not yet queued).
    pub created_seq: u64,
    /// Ids of tasks that must complete (checkpoint + dormant) first.
    pub depends_on: Vec<String>,
    pub checkpoint: Option<Checkpoint>,
    /// True only when the current run actually completed (checkpoint
    /// stored via [`TaskQueue::complete`] and then dormant). A retained
    /// checkpoint alone is resume context, NOT completion: after a
    /// requeue + cancel/fail the old checkpoint must not satisfy
    /// dependents. Restoring a persisted completed task sets this
    /// explicitly; it is never inferred from `checkpoint.is_some()`.
    pub completed: bool,
}

impl Task {
    /// A queued, unassigned, normal-priority task.
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Task {
            id: id.into(),
            title: title.into(),
            description: String::new(),
            assignee: None,
            priority: Priority::Normal,
            state: LifecycleState::Queued,
            created_seq: 0,
            depends_on: Vec::new(),
            checkpoint: None,
            completed: false,
        }
    }

    pub fn with_assignee(mut self, assignee: impl Into<String>) -> Self {
        self.assignee = Some(assignee.into());
        self
    }

    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    pub fn with_priority(mut self, priority: Priority) -> Self {
        self.priority = priority;
        self
    }

    pub fn with_dependencies(mut self, depends_on: Vec<String>) -> Self {
        self.depends_on = depends_on;
        self
    }

    /// Completed = went through checkpoint and is dormant again, with the
    /// checkpoint retained. This is what satisfies a dependency.
    pub fn is_completed(&self) -> bool {
        self.completed && self.state.is_dormant() && self.checkpoint.is_some()
    }
}

/// Normalize a title for duplicate detection: lowercase, collapse
/// whitespace, drop surrounding punctuation.
pub fn normalize_title(title: &str) -> String {
    let lowered = title.trim().to_lowercase();
    let collapsed = lowered.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .trim_matches(|c: char| c.is_ascii_punctuation())
        .trim()
        .to_string()
}

fn normalize_assignee(assignee: &Option<String>) -> String {
    assignee
        .as_deref()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

/// Why a queue operation was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueueError {
    /// Empty id/title or otherwise malformed task.
    InvalidTask(String),
    DuplicateId(String),
    /// Same normalized title + assignee as an already-open task.
    DuplicateTask { existing_id: String },
    /// Inserting would create a dependency cycle (ids along the cycle).
    CycleDetected(Vec<String>),
    /// Starting would exceed the concurrent-worker cap.
    ConcurrencyLimit { max: usize, active: usize },
    NotFound(String),
    InvalidTransition { from: LifecycleState, to: LifecycleState },
    /// Dependencies not yet completed (missing, open, failed, or cancelled).
    DependenciesNotMet { task_id: String, unmet: Vec<String> },
}

impl fmt::Display for QueueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QueueError::InvalidTask(m) => write!(f, "invalid task: {m}"),
            QueueError::DuplicateId(id) => write!(f, "duplicate task id {id:?}"),
            QueueError::DuplicateTask { existing_id } => write!(
                f,
                "duplicate of open task {existing_id:?} (same title and assignee)"
            ),
            QueueError::CycleDetected(ids) => {
                write!(f, "dependency cycle: {}", ids.join(" -> "))
            }
            QueueError::ConcurrencyLimit { max, active } => write!(
                f,
                "concurrency limit reached: {active} workers active, max {max}"
            ),
            QueueError::NotFound(id) => write!(f, "task not found: {id:?}"),
            QueueError::InvalidTransition { from, to } => {
                write!(f, "illegal lifecycle transition: {from} -> {to}")
            }
            QueueError::DependenciesNotMet { task_id, unmet } => write!(
                f,
                "task {task_id:?} has unmet dependencies: {}",
                unmet.join(", ")
            ),
        }
    }
}

impl std::error::Error for QueueError {}

impl From<LifecycleError> for QueueError {
    fn from(e: LifecycleError) -> Self {
        QueueError::InvalidTransition {
            from: e.from,
            to: e.to,
        }
    }
}

/// Result of [`TaskQueue::check_deadlock`]: queued work that can never run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadlockReport {
    /// Queued tasks blocked with no way forward.
    pub blocked_task_ids: Vec<String>,
    /// Dependency ids that do not exist in the queue.
    pub missing_dependencies: Vec<String>,
    /// Task ids forming a dependency cycle (defensive: insert rejects
    /// cycles, so this is normally empty).
    pub cycle_task_ids: Vec<String>,
}

/// In-memory task queue enforcing the concurrent-worker cap.
#[derive(Debug, Clone)]
pub struct TaskQueue {
    tasks: Vec<Task>,
    /// id -> position in `tasks` (kept in sync on insert/remove).
    /// Without it every lookup is a linear scan and building a
    /// 2000-task queue took ~14s in a debug build.
    index: std::collections::HashMap<String, usize>,
    /// (normalized title, normalized assignee) per task, parallel to
    /// `tasks`, so duplicate checks never re-normalize existing titles.
    dup_keys: Vec<(String, String)>,
    /// How many queued tasks depend on each id. A cycle through a new
    /// task is impossible unless some queued task already depends on
    /// its id, so insert can skip the DFS in the common case.
    dep_refs: std::collections::HashMap<String, usize>,
    max_concurrent_workers: usize,
    coordinator_id: Option<String>,
    next_seq: u64,
}

impl TaskQueue {
    /// Queue with a worker cap and no known coordinator (nobody exempt).
    pub fn new(max_concurrent_workers: usize) -> Self {
        TaskQueue {
            tasks: Vec::new(),
            index: std::collections::HashMap::new(),
            dup_keys: Vec::new(),
            dep_refs: std::collections::HashMap::new(),
            max_concurrent_workers,
            coordinator_id: None,
            next_seq: 1,
        }
    }

    /// Queue with a worker cap and a coordinator exempt from it.
    pub fn with_coordinator(
        max_concurrent_workers: usize,
        coordinator_id: impl Into<String>,
    ) -> Self {
        TaskQueue {
            coordinator_id: Some(coordinator_id.into()),
            ..TaskQueue::new(max_concurrent_workers)
        }
    }

    /// Queue wired from config: cap + coordinator id from the roster.
    pub fn from_config(config: &crate::config::Config) -> Self {
        let mut q = TaskQueue::new(config.max_concurrent_workers);
        q.coordinator_id = config.coordinator().map(|c| c.id.clone());
        q
    }

    pub fn max_concurrent_workers(&self) -> usize {
        self.max_concurrent_workers
    }

    pub fn coordinator_id(&self) -> Option<&str> {
        self.coordinator_id.as_deref()
    }

    pub fn len(&self) -> usize {
        self.tasks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }

    /// All tasks, in insertion order.
    pub fn tasks(&self) -> &[Task] {
        &self.tasks
    }

    pub fn get(&self, id: &str) -> Option<&Task> {
        self.index.get(id).map(|&i| &self.tasks[i])
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut Task> {
        let i = *self.index.get(id)?;
        Some(&mut self.tasks[i])
    }

    /// Remove a task entirely (e.g. after archival). Dependents will then
    /// report it as a missing dependency.
    pub fn remove(&mut self, id: &str) -> Option<Task> {
        let pos = *self.index.get(id)?;
        let removed = self.tasks.remove(pos);
        self.dup_keys.remove(pos);
        for dep in &removed.depends_on {
            if let Some(n) = self.dep_refs.get_mut(dep) {
                *n = n.saturating_sub(1);
            }
        }
        // Positions after `pos` shifted; rebuild the index.
        self.index.clear();
        for (i, t) in self.tasks.iter().enumerate() {
            self.index.insert(t.id.clone(), i);
        }
        Some(removed)
    }

    fn is_coordinator_task(&self, task: &Task) -> bool {
        // Same normalization as duplicate detection: ids are
        // case/whitespace-insensitive against the coordinator id
        // (and counts exempt), not an extra worker.
        match (&self.coordinator_id, &task.assignee) {
            (Some(coord), Some(assignee)) => {
                coord.trim().eq_ignore_ascii_case(assignee.trim())
            }
            _ => false,
        }
    }

    /// Workers currently counting against the cap. Unassigned active tasks
    /// count (conservative); coordinator tasks never do.
    pub fn active_worker_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| t.state.is_active() && !self.is_coordinator_task(t))
            .count()
    }

    /// Insert a task, assigning its `created_seq`. Returns the task id.
    ///
    /// Rejects: empty id/title, duplicate id, duplicate open task (same
    /// normalized title + assignee), dependency cycles (including
    /// self-dependency), and inserting an already-active worker task when
    /// the cap is full. Dependencies may reference tasks not yet inserted;
    /// such a task simply is not ready (see [`TaskQueue::check_deadlock`]).
    pub fn insert(&mut self, mut task: Task) -> Result<String, QueueError> {
        if task.id.trim().is_empty() {
            return Err(QueueError::InvalidTask("id must not be empty".into()));
        }
        if task.title.trim().is_empty() {
            return Err(QueueError::InvalidTask("title must not be empty".into()));
        }
        if self.get(&task.id).is_some() {
            return Err(QueueError::DuplicateId(task.id.clone()));
        }
        // Dependency ids must be real ids; duplicates collapse so unmet
        // lists and cycle checks stay exact.
        let mut deps: Vec<String> = Vec::new();
        for dep in &task.depends_on {
            if dep.trim().is_empty() {
                return Err(QueueError::InvalidTask(
                    "dependency id must not be empty".into(),
                ));
            }
            if !deps.contains(dep) {
                deps.push(dep.clone());
            }
        }
        task.depends_on = deps;
        self.check_duplicate(&task, None)?;
        if let Some(cycle) = self.find_cycle_through(&task) {
            return Err(QueueError::CycleDetected(cycle));
        }
        // A task inserted already running/waiting claims its
        // dependencies were met before it started; enforce that claim
        // instead of letting insert bypass the dependency gate.
        if task.state.is_active() || task.state.is_waiting() {
            let unmet = self.unmet_dependencies(&task);
            if !unmet.is_empty() {
                return Err(QueueError::DependenciesNotMet {
                    task_id: task.id.clone(),
                    unmet,
                });
            }
        }
        if task.state.is_active()
            && !self.is_coordinator_task(&task)
            && self.active_worker_count() >= self.max_concurrent_workers
        {
            return Err(QueueError::ConcurrencyLimit {
                max: self.max_concurrent_workers,
                active: self.active_worker_count(),
            });
        }
        task.created_seq = self.next_seq;
        self.next_seq += 1;
        let id = task.id.clone();
        self.dup_keys.push((
            normalize_title(&task.title),
            normalize_assignee(&task.assignee),
        ));
        for dep in &task.depends_on {
            *self.dep_refs.entry(dep.clone()).or_insert(0) += 1;
        }
        self.index.insert(id.clone(), self.tasks.len());
        self.tasks.push(task);
        Ok(id)
    }

    fn check_duplicate(&self, task: &Task, exclude_id: Option<&str>) -> Result<(), QueueError> {
        if !task.state.is_open() {
            return Ok(());
        }
        let title = normalize_title(&task.title);
        let assignee = normalize_assignee(&task.assignee);
        for (i, existing) in self.tasks.iter().enumerate() {
            if Some(existing.id.as_str()) == exclude_id {
                continue;
            }
            if existing.state.is_open()
                && self.dup_keys[i].0 == title
                && self.dup_keys[i].1 == assignee
            {
                return Err(QueueError::DuplicateTask {
                    existing_id: existing.id.clone(),
                });
            }
        }
        Ok(())
    }

    /// Iterative DFS from `new_task` through dependency edges; returns
    /// the cycle path if following dependencies leads back onto the
    /// current path. Uses the maintained id index and an explicit
    /// stack: a long dependency chain must neither overflow the call
    /// stack nor degrade to cubic time (the old recursive version
    /// took ~97s to build a 2000-task chain in a debug build).
    fn find_cycle_through(&self, new_task: &Task) -> Option<Vec<String>> {
        if new_task.depends_on.iter().any(|d| d == &new_task.id) {
            return Some(vec![new_task.id.clone(), new_task.id.clone()]);
        }
        // Nobody queued depends on the new id: no path back to it.
        // (Also covers check_deadlock, where the task is already
        // queued and counts its own dependents via dep_refs.)
        let refs = self.dep_refs.get(&new_task.id).copied().unwrap_or(0);
        let self_queued = self.index.contains_key(&new_task.id);
        if refs == 0 && !self_queued {
            return None;
        }
        // Node ids: 0..tasks.len() are queued tasks, tasks.len() is the
        // new task. Colors: 0 unvisited, 1 on path, 2 done.
        let new_idx = self.tasks.len();
        let deps_of = |i: usize| -> &[String] {
            if i == new_idx {
                &new_task.depends_on
            } else {
                &self.tasks[i].depends_on
            }
        };
        let id_of = |i: usize| -> &str {
            if i == new_idx {
                &new_task.id
            } else {
                &self.tasks[i].id
            }
        };
        let mut color = vec![0u8; new_idx + 1];
        let mut path: Vec<usize> = Vec::new();
        let mut stack: Vec<(usize, usize)> = Vec::new();
        color[new_idx] = 1;
        path.push(new_idx);
        stack.push((new_idx, 0));
        while let Some(&(node, idx)) = stack.last() {
            let children = deps_of(node);
            if idx >= children.len() {
                color[node] = 2;
                path.pop();
                stack.pop();
                continue;
            }
            stack.last_mut().unwrap().1 += 1;
            let dep_id = children[idx].as_str();
            let dep = if dep_id == new_task.id {
                Some(new_idx)
            } else {
                self.index.get(dep_id).copied()
            };
            let Some(dep) = dep else { continue }; // missing dep: leaf
            match color[dep] {
                1 => {
                    let pos = path.iter().position(|&p| p == dep).unwrap_or(0);
                    let mut cycle: Vec<String> =
                        path[pos..].iter().map(|&p| id_of(p).to_string()).collect();
                    cycle.push(dep_id.to_string());
                    return Some(cycle);
                }
                0 => {
                    color[dep] = 1;
                    path.push(dep);
                    stack.push((dep, 0));
                }
                _ => {}
            }
        }
        None
    }

    /// Dependency ids of `task` that are not completed (missing counts).
    pub fn unmet_dependencies(&self, task: &Task) -> Vec<String> {
        task.depends_on
            .iter()
            .filter(|dep| match self.get(dep) {
                Some(t) => !t.is_completed(),
                None => true,
            })
            .cloned()
            .collect()
    }

    fn deps_satisfied(&self, task: &Task) -> bool {
        self.unmet_dependencies(task).is_empty()
    }

    /// Queued tasks whose dependencies are satisfied, in dispatch order
    /// (priority desc, then FIFO). Ignores the concurrency cap — see
    /// [`TaskQueue::next_ready`] for the cap-aware pick.
    pub fn ready_tasks(&self) -> Vec<&Task> {
        let mut ready: Vec<&Task> = self
            .tasks
            .iter()
            .filter(|t| t.state == LifecycleState::Queued && self.deps_satisfied(t))
            .collect();
        ready.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then(a.created_seq.cmp(&b.created_seq))
        });
        ready
    }

    /// Next task that may start now: highest-priority ready task that fits
    /// the cap (coordinator tasks always fit). `None` if nothing can start.
    pub fn next_ready(&self) -> Option<&Task> {
        let active = self.active_worker_count();
        self.ready_tasks().into_iter().find(|t| {
            self.is_coordinator_task(t) || active < self.max_concurrent_workers
        })
    }

    /// Whether `id` could start now (queued/dormant, deps met, cap fits).
    pub fn can_start(&self, id: &str) -> bool {
        match self.get(id) {
            Some(t) => {
                matches!(t.state, LifecycleState::Queued | LifecycleState::Dormant)
                    && self.deps_satisfied(t)
                    && {
                        let mut probe = t.clone();
                        probe.state = LifecycleState::Starting;
                        self.check_duplicate(&probe, Some(id)).is_ok()
                    }
                    && (self.is_coordinator_task(t)
                        || self.active_worker_count() < self.max_concurrent_workers)
            }
            None => false,
        }
    }

    /// Start a specific task: Queued/Dormant → Starting, enforcing
    /// dependencies and the cap (coordinator exempt).
    pub fn start(&mut self, id: &str) -> Result<(), QueueError> {
        let task = self
            .get(id)
            .ok_or_else(|| QueueError::NotFound(id.to_string()))?;
        if !matches!(task.state, LifecycleState::Queued | LifecycleState::Dormant) {
            return Err(QueueError::InvalidTransition {
                from: task.state,
                to: LifecycleState::Starting,
            });
        }
        let unmet = self.unmet_dependencies(task);
        if !unmet.is_empty() {
            return Err(QueueError::DependenciesNotMet {
                task_id: id.to_string(),
                unmet,
            });
        }
        // Starting a dormant task opens it: same duplicate rule as
        // insert/requeue, or two identical open tasks can coexist.
        let mut probe = task.clone();
        probe.state = LifecycleState::Starting;
        self.check_duplicate(&probe, Some(id))?;
        if !self.is_coordinator_task(task)
            && self.active_worker_count() >= self.max_concurrent_workers
        {
            return Err(QueueError::ConcurrencyLimit {
                max: self.max_concurrent_workers,
                active: self.active_worker_count(),
            });
        }
        // Dormant -> Starting and Queued -> Starting are both legal edges.
        let t = self.get_mut(id).unwrap();
        t.state = LifecycleState::Starting;
        t.completed = false;
        Ok(())
    }

    /// Start the next ready task, if any. Returns its id.
    pub fn start_next(&mut self) -> Result<Option<String>, QueueError> {
        match self.next_ready().map(|t| t.id.clone()) {
            Some(id) => {
                self.start(&id)?;
                Ok(Some(id))
            }
            None => Ok(None),
        }
    }

    /// Generic lifecycle transition with cap enforcement: moving a worker
    /// task into an active state from a non-active one needs a free slot.
    pub fn transition(&mut self, id: &str, to: LifecycleState) -> Result<(), QueueError> {
        let task = self
            .get(id)
            .ok_or_else(|| QueueError::NotFound(id.to_string()))?;
        if !task.state.can_transition_to(to) {
            return Err(QueueError::InvalidTransition {
                from: task.state,
                to,
            });
        }
        // The generic transition must not bypass the gates `start`
        // enforces: entering Starting from Queued/Dormant requires met
        // dependencies, and entering an open state from Dormant/Failed
        // requires the duplicate-open check.
        if to == LifecycleState::Starting
            && matches!(task.state, LifecycleState::Queued | LifecycleState::Dormant)
        {
            let unmet = self.unmet_dependencies(task);
            if !unmet.is_empty() {
                return Err(QueueError::DependenciesNotMet {
                    task_id: id.to_string(),
                    unmet,
                });
            }
        }
        if to.is_open() && !task.state.is_open() {
            let mut probe = task.clone();
            probe.state = to;
            self.check_duplicate(&probe, Some(id))?;
        }
        if to.is_active()
            && !task.state.is_active()
            && !self.is_coordinator_task(task)
            && self.active_worker_count() >= self.max_concurrent_workers
        {
            return Err(QueueError::ConcurrencyLimit {
                max: self.max_concurrent_workers,
                active: self.active_worker_count(),
            });
        }
        let from = self.get(id).unwrap().state;
        let t = self.get_mut(id).unwrap();
        t.state = to;
        // Completion marker survives only Checkpoint -> Dormant (the
        // finish step, after `complete` stored+marked the checkpoint).
        // Every other move — cancel, fail, requeue, restart — clears
        // it, so a retained checkpoint can never re-satisfy dependents.
        if !(from == LifecycleState::Checkpoint && to == LifecycleState::Dormant) {
            t.completed = false;
        }
        Ok(())
    }

    /// Complete step 1: Working/Verifying → Checkpoint, storing the
    /// checkpoint. If already in Checkpoint, just replaces the checkpoint.
    pub fn complete(&mut self, id: &str, checkpoint: Checkpoint) -> Result<(), QueueError> {
        let task = self
            .get(id)
            .ok_or_else(|| QueueError::NotFound(id.to_string()))?;
        // Only a run that actually worked can complete. Completing
        // from Cancelling or WaitingApproval/WaitingInput would mark
        // cancelled/denied work as done and unblock dependents on
        // partial results; those paths checkpoint for context via a
        // plain transition and go dormant NOT completed. A caller
        // whose approval was granted resumes to Working first.
        // Checkpoint alone is not provenance: Cancelling/Waiting/
        // Recovering can transition into Checkpoint for context, and
        // completing from there would launder cancelled/denied work
        // into done. Only Working/Verifying, or a Checkpoint already
        // marked completed by a prior complete(), may complete.
        let may_complete = matches!(
            task.state,
            LifecycleState::Working | LifecycleState::Verifying
        ) || (task.state == LifecycleState::Checkpoint && task.completed);
        if !may_complete {
            return Err(QueueError::InvalidTransition {
                from: task.state,
                to: LifecycleState::Checkpoint,
            });
        }
        if task.state != LifecycleState::Checkpoint {
            self.transition(id, LifecycleState::Checkpoint)?;
        }
        let t = self.get_mut(id).unwrap();
        t.checkpoint = Some(checkpoint);
        t.completed = true;
        Ok(())
    }

    /// Complete step 2: Checkpoint → Dormant. The checkpoint is retained,
    /// which is what marks the task completed for dependents.
    pub fn finish_checkpoint(&mut self, id: &str) -> Result<(), QueueError> {
        self.transition(id, LifecycleState::Dormant)
    }

    /// Both completion steps at once: → Checkpoint → Dormant.
    pub fn complete_and_dormant(
        &mut self,
        id: &str,
        checkpoint: Checkpoint,
    ) -> Result<(), QueueError> {
        self.complete(id, checkpoint)?;
        self.finish_checkpoint(id)
    }

    /// Request cancellation: open task → Cancelling (Failed → Dormant reset).
    pub fn cancel(&mut self, id: &str) -> Result<(), QueueError> {
        let task = self
            .get(id)
            .ok_or_else(|| QueueError::NotFound(id.to_string()))?;
        match task.state {
            LifecycleState::Failed => self.transition(id, LifecycleState::Dormant),
            LifecycleState::Dormant => Err(QueueError::InvalidTransition {
                from: LifecycleState::Dormant,
                to: LifecycleState::Cancelling,
            }),
            LifecycleState::Cancelling => Ok(()), // already cancelling: idempotent
            _ => self.transition(id, LifecycleState::Cancelling),
        }
    }

    /// Cancelling → Dormant (after the worker has actually stopped).
    pub fn finish_cancel(&mut self, id: &str) -> Result<(), QueueError> {
        self.transition(id, LifecycleState::Dormant)
    }

    /// Cancel and go dormant in one call (for queued/not-yet-running work).
    pub fn cancel_and_dormant(&mut self, id: &str) -> Result<(), QueueError> {
        self.cancel(id)?;
        if self.get(id).map(|t| t.state) == Some(LifecycleState::Cancelling) {
            self.finish_cancel(id)?;
        }
        Ok(())
    }

    /// Mark a task failed (from Starting/Working/Verifying/Checkpoint/
    /// WaitingInput/Recovering/Cancelling, per the lifecycle table).
    pub fn fail(&mut self, id: &str) -> Result<(), QueueError> {
        self.transition(id, LifecycleState::Failed)
    }

    /// Failed → Recovering (cap-checked: recovering counts as active).
    pub fn recover(&mut self, id: &str) -> Result<(), QueueError> {
        self.transition(id, LifecycleState::Recovering)
    }

    /// Dormant/Failed → Queued for another run (duplicate-checked).
    /// A retained checkpoint is kept as resume context; note that while
    /// re-queued the task no longer counts as completed for dependents.
    pub fn requeue(&mut self, id: &str) -> Result<(), QueueError> {
        let task = self
            .get(id)
            .ok_or_else(|| QueueError::NotFound(id.to_string()))?
            .clone();
        if !task.state.can_transition_to(LifecycleState::Queued) {
            return Err(QueueError::InvalidTransition {
                from: task.state,
                to: LifecycleState::Queued,
            });
        }
        let mut probe = task.clone();
        probe.state = LifecycleState::Queued;
        self.check_duplicate(&probe, Some(id))?;
        let t = self.get_mut(id).unwrap();
        t.state = LifecycleState::Queued;
        t.completed = false;
        Ok(())
    }

    /// (Re)assign a task, duplicate-checked against open tasks.
    pub fn assign(&mut self, id: &str, assignee: Option<String>) -> Result<(), QueueError> {
        let mut probe = self
            .get(id)
            .ok_or_else(|| QueueError::NotFound(id.to_string()))?
            .clone();
        probe.assignee = assignee;
        self.check_duplicate(&probe, Some(id))?;
        // Reassigning an ACTIVE coordinator task to a worker must not
        // bypass the worker cap (wave2 hardening probe: 3 active, cap 2).
        if probe.state.is_active() && !self.is_coordinator_task(&probe) {
            let others = self
                .tasks
                .iter()
                .filter(|t| {
                    t.id != id && t.state.is_active() && !self.is_coordinator_task(t)
                })
                .count();
            if others >= self.max_concurrent_workers {
                return Err(QueueError::ConcurrencyLimit {
                    max: self.max_concurrent_workers,
                    active: others,
                });
            }
        }
        let pos = *self.index.get(id).unwrap();
        self.dup_keys[pos].1 = normalize_assignee(&probe.assignee);
        self.get_mut(id).unwrap().assignee = probe.assignee;
        Ok(())
    }

    /// Detect queued work that can never run: queued tasks exist, none is
    /// ready, and nothing is active/waiting that could unblock them — so
    /// every queued task is stuck on a missing, failed, cancelled, or
    /// cyclic dependency. Returns `None` when progress is possible.
    pub fn check_deadlock(&self) -> Option<DeadlockReport> {
        let queued: Vec<&Task> = self
            .tasks
            .iter()
            .filter(|t| t.state == LifecycleState::Queued)
            .collect();
        if queued.is_empty() {
            return None;
        }
        if !self.ready_tasks().is_empty() {
            return None;
        }
        let progress_possible = self.tasks.iter().any(|t| {
            t.state.is_active() || t.state.is_waiting() || t.state == LifecycleState::Cancelling
        });
        if progress_possible {
            return None;
        }
        let mut missing: Vec<String> = Vec::new();
        for t in &queued {
            for dep in &t.depends_on {
                if self.get(dep).is_none() && !missing.contains(dep) {
                    missing.push(dep.clone());
                }
            }
        }
        // Defensive cycle scan among queued tasks.
        let mut cycle_ids: Vec<String> = Vec::new();
        for t in &queued {
            if let Some(cycle) = self.find_cycle_through(t) {
                for id in cycle {
                    if !cycle_ids.contains(&id) {
                        cycle_ids.push(id);
                    }
                }
            }
        }
        Some(DeadlockReport {
            blocked_task_ids: queued.iter().map(|t| t.id.clone()).collect(),
            missing_dependencies: missing,
            cycle_task_ids: cycle_ids,
        })
    }

    pub fn is_deadlocked(&self) -> bool {
        self.check_deadlock().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Disambiguate struct vs LifecycleState::Checkpoint variant.
    use crate::task::Checkpoint;
    use LifecycleState::*;

    fn queue() -> TaskQueue {
        TaskQueue::with_coordinator(2, "michie")
    }

    fn task(id: &str, assignee: &str) -> Task {
        Task::new(id, format!("Task {id}")).with_assignee(assignee)
    }

    #[test]
    fn concurrency_cap_two_workers_coordinator_exempt() {
        let mut q = queue();
        for (id, who) in [
            ("t1", "sweet"),
            ("t2", "suro"),
            ("t3", "dipan"),
            ("t0", "michie"),
        ] {
            q.insert(task(id, who)).unwrap();
        }
        assert_eq!(q.start_next().unwrap().as_deref(), Some("t1"));
        assert_eq!(q.start_next().unwrap().as_deref(), Some("t2"));
        assert_eq!(q.active_worker_count(), 2);
        // Cap full: next worker cannot start, explicitly or via start_next
        // picking only the coordinator task.
        assert!(matches!(
            q.start("t3"),
            Err(QueueError::ConcurrencyLimit { max: 2, active: 2 })
        ));
        assert_eq!(q.start_next().unwrap().as_deref(), Some("t0"));
        assert_eq!(q.active_worker_count(), 2, "coordinator does not count");
        assert_eq!(q.start_next().unwrap(), None);
        // Freeing a slot lets t3 in.
        q.transition("t1", Working).unwrap();
        q.complete_and_dormant("t1", Checkpoint::new("done", "agy")).unwrap();
        assert_eq!(q.start_next().unwrap().as_deref(), Some("t3"));
    }

    #[test]
    fn priority_then_fifo_order() {
        let mut q = queue();
        q.insert(task("a", "sweet").with_priority(Priority::Low)).unwrap();
        q.insert(task("b", "suro").with_priority(Priority::High)).unwrap();
        q.insert(task("c", "dipan").with_priority(Priority::High)).unwrap();
        q.insert(task("d", "alexandra")).unwrap();
        let order: Vec<&str> = q.ready_tasks().iter().map(|t| t.id.as_str()).collect();
        assert_eq!(order, vec!["b", "c", "d", "a"]);
        assert_eq!(q.start_next().unwrap().as_deref(), Some("b"));
        assert_eq!(q.start_next().unwrap().as_deref(), Some("c"));
    }

    #[test]
    fn duplicate_open_task_rejected() {
        let mut q = queue();
        q.insert(Task::new("t1", "Fix the  Login Bug!").with_assignee("suro"))
            .unwrap();
        let err = q
            .insert(Task::new("t2", "fix the login bug").with_assignee("Suro"))
            .unwrap_err();
        assert_eq!(
            err,
            QueueError::DuplicateTask {
                existing_id: "t1".into()
            }
        );
        // Same title, different assignee: fine. Same title+assignee after
        // completion: fine (no longer open).
        q.insert(Task::new("t3", "Fix the login bug").with_assignee("sweet"))
            .unwrap();
        q.start("t1").unwrap();
        q.transition("t1", Working).unwrap();
        q.complete_and_dormant("t1", Checkpoint::new("fixed", "agy")).unwrap();
        q.insert(Task::new("t4", "Fix the login bug").with_assignee("suro"))
            .unwrap();
        // Duplicate id always rejected.
        assert!(matches!(
            q.insert(task("t1", "dipan")),
            Err(QueueError::DuplicateId(_))
        ));
    }

    #[test]
    fn cycle_and_self_dependency_rejected() {
        let mut q = queue();
        q.insert(task("a", "sweet").with_dependencies(vec!["b".into()]))
            .unwrap();
        // b depends on a, a already depends on b => cycle.
        let err = q
            .insert(task("b", "suro").with_dependencies(vec!["a".into()]))
            .unwrap_err();
        assert!(matches!(err, QueueError::CycleDetected(_)), "{err}");
        let err = q
            .insert(task("c", "suro").with_dependencies(vec!["c".into()]))
            .unwrap_err();
        assert!(matches!(err, QueueError::CycleDetected(_)), "{err}");
        // A plain chain is fine.
        q.insert(task("b", "suro")).unwrap();
        q.insert(task("d", "dipan").with_dependencies(vec!["a".into()]))
            .unwrap();
    }

    #[test]
    fn dependencies_gate_start_and_deadlock() {
        let mut q = queue();
        q.insert(task("base", "suro")).unwrap();
        q.insert(task("top", "sweet").with_dependencies(vec!["base".into()]))
            .unwrap();
        assert!(!q.can_start("top"));
        assert!(matches!(
            q.start("top"),
            Err(QueueError::DependenciesNotMet { .. })
        ));
        assert!(!q.is_deadlocked(), "base is ready");
        q.start_next().unwrap();
        q.transition("base", Working).unwrap();
        q.complete_and_dormant("base", Checkpoint::new("done", "agy"))
            .unwrap();
        assert!(q.can_start("top"));
        assert_eq!(q.start_next().unwrap().as_deref(), Some("top"));

        // Missing dependency with nothing running => deadlock.
        let mut q2 = queue();
        q2.insert(task("x", "sweet").with_dependencies(vec!["ghost".into()]))
            .unwrap();
        let report = q2.check_deadlock().unwrap();
        assert_eq!(report.blocked_task_ids, vec!["x"]);
        assert_eq!(report.missing_dependencies, vec!["ghost"]);
        // Cancelled dependency also deadlocks its dependent.
        let mut q3 = queue();
        q3.insert(task("base", "suro")).unwrap();
        q3.insert(task("top", "sweet").with_dependencies(vec!["base".into()]))
            .unwrap();
        q3.cancel_and_dormant("base").unwrap();
        assert!(q3.is_deadlocked());
    }

    #[test]
    fn complete_checkpoint_dormant_flow() {
        let mut q = queue();
        q.insert(task("t1", "sweet")).unwrap();
        q.start("t1").unwrap();
        q.transition("t1", Working).unwrap();
        q.transition("t1", WaitingApproval).unwrap();
        // Waiting does not count toward the cap.
        assert_eq!(q.active_worker_count(), 0);
        q.transition("t1", Working).unwrap();
        let mut cp = Checkpoint::new("shipped", "agy");
        cp.files_changed = vec!["src/main.rs".into()];
        cp.next_steps = vec!["write tests".into()];
        q.complete("t1", cp).unwrap();
        assert_eq!(q.get("t1").unwrap().state, LifecycleState::Checkpoint);
        assert!(!q.get("t1").unwrap().is_completed());
        q.finish_checkpoint("t1").unwrap();
        let t = q.get("t1").unwrap();
        assert_eq!(t.state, Dormant);
        assert!(t.is_completed());
        assert_eq!(t.checkpoint.as_ref().unwrap().summary, "shipped");
        // Handoff from checkpoint.
        let h = Handoff::from_task(t, "sweet", "dipan");
        assert_eq!(h.summary, "shipped");
        assert_eq!(h.artifacts, vec!["src/main.rs"]);
        assert_eq!(h.open_questions, vec!["write tests"]);
    }

    #[test]
    fn cancel_fail_recover_requeue() {
        let mut q = queue();
        q.insert(task("t1", "suro")).unwrap();
        q.start("t1").unwrap();
        q.transition("t1", Working).unwrap();
        q.fail("t1").unwrap();
        assert_eq!(q.get("t1").unwrap().state, Failed);
        q.recover("t1").unwrap();
        assert_eq!(q.active_worker_count(), 1);
        q.cancel("t1").unwrap();
        q.finish_cancel("t1").unwrap();
        assert_eq!(q.get("t1").unwrap().state, Dormant);
        q.requeue("t1").unwrap();
        assert_eq!(q.get("t1").unwrap().state, Queued);
        q.cancel_and_dormant("t1").unwrap();
        assert_eq!(q.get("t1").unwrap().state, Dormant);
        assert!(q.cancel("t1").is_err(), "already dormant");
        assert!(matches!(q.start("nope"), Err(QueueError::NotFound(_))));
    }

    #[test]
    fn waiting_worker_frees_slot_but_resume_rechecks_cap() {
        let mut q = TaskQueue::with_coordinator(1, "michie");
        q.insert(task("t1", "sweet")).unwrap();
        q.insert(task("t2", "suro")).unwrap();
        q.start("t1").unwrap();
        q.transition("t1", Working).unwrap();
        q.transition("t1", WaitingInput).unwrap();
        // Slot freed while waiting: t2 may run.
        q.start("t2").unwrap();
        // t1 resuming would exceed cap 1.
        assert!(matches!(
            q.transition("t1", Working),
            Err(QueueError::ConcurrencyLimit { .. })
        ));
    }

    #[test]
    fn from_config_wires_cap_and_coordinator() {
        let cfg = crate::config::Config::default_locus();
        let q = TaskQueue::from_config(&cfg);
        assert_eq!(q.max_concurrent_workers(), 2);
        assert_eq!(q.coordinator_id(), Some("coordinator"));
    }
}
