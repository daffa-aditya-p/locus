//! Deterministic fallback state machine.
//!
//! Rule (no duplicate execution): an engine may be replaced by the next
//! one ONLY if it failed before reporting side effects. Once an executor
//! reports [`AttemptOutcome::SideEffectsStarted`], the chain stops and
//! returns [`FallbackOutcome::NeedsRecovery`] with the checkpoint — a
//! human/recovery step decides, another engine never blindly re-runs a
//! task that may already have edited files or sent messages.
//!
//! `Checkpoint` is local to this crate: at implementation time
//! `locus-core` was a placeholder with no checkpoint type to reuse.

use crate::EngineKind;

/// A checkpoint taken before an attempt. `id` is caller-supplied (e.g. a
/// git snapshot ref / worktree name); this crate does not create snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub id: String,
    /// Engine this checkpoint precedes (set by the chain before each try).
    pub engine: Option<EngineKind>,
    pub note: String,
}

impl Checkpoint {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            engine: None,
            note: String::new(),
        }
    }
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }
}

/// What one engine attempt reports back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptOutcome<T> {
    Success(T),
    /// Failed, and the executor guarantees no side effect happened yet
    /// (e.g. binary missing, auth rejected before any tool ran). Safe to
    /// try the next engine.
    FailedBeforeSideEffects { error: String },
    /// Failed after side effects may have happened. NOT safe to retry on
    /// another engine.
    SideEffectsStarted { error: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FallbackOutcome<T> {
    Success {
        engine: EngineKind,
        value: T,
        attempts: usize,
        checkpoint: Checkpoint,
    },
    /// Every engine failed before side effects; nothing was executed.
    Exhausted {
        errors: Vec<(EngineKind, String)>,
        attempts: usize,
        checkpoint: Checkpoint,
    },
    /// An engine failed after side effects started. Chain stopped;
    /// recovery from `checkpoint` is required before any re-run.
    NeedsRecovery {
        engine: EngineKind,
        error: String,
        attempts: usize,
        checkpoint: Checkpoint,
    },
    EmptyChain {
        checkpoint: Checkpoint,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FallbackChain {
    pub engines: Vec<EngineKind>,
}

impl FallbackChain {
    pub fn new(engines: Vec<EngineKind>) -> Self {
        Self { engines }
    }

    /// Try engines in order. `checkpoint` is stamped with each engine
    /// before its attempt; the checkpoint carried in the outcome is the
    /// one preceding the decisive attempt.
    pub fn run_with_fallback<T>(
        &self,
        checkpoint: Checkpoint,
        executor: impl FnMut(EngineKind, &Checkpoint) -> AttemptOutcome<T>,
    ) -> FallbackOutcome<T> {
        let mut cp = checkpoint.clone();
        self.run_inner(
            checkpoint,
            |engine| {
                cp.engine = Some(engine);
                cp.clone()
            },
            executor,
        )
    }

    /// Like [`Self::run_with_fallback`], but `make_checkpoint` is invoked
    /// before EVERY attempt (including the first), so the caller can take
    /// a fresh snapshot before handing the task to the next engine after
    /// a clean pre-side-effect failure.
    pub fn run_with_fallback_checkpointed<T>(
        &self,
        make_checkpoint: impl FnMut(EngineKind) -> Checkpoint,
        executor: impl FnMut(EngineKind, &Checkpoint) -> AttemptOutcome<T>,
    ) -> FallbackOutcome<T> {
        self.run_inner(Checkpoint::new(""), make_checkpoint, executor)
    }

    fn run_inner<T>(
        &self,
        empty_checkpoint: Checkpoint,
        mut make_checkpoint: impl FnMut(EngineKind) -> Checkpoint,
        mut executor: impl FnMut(EngineKind, &Checkpoint) -> AttemptOutcome<T>,
    ) -> FallbackOutcome<T> {
        // Config sirkular/duplikat (A->B->A, A->A) tidak boleh
        // menjalankan engine yang sama dua kali dalam satu chain:
        // itu duplikasi eksekusi yang dilarang invariant modul ini.
        // Urutan kemunculan pertama dipertahankan.
        let mut engines: Vec<EngineKind> = Vec::new();
        for &engine in &self.engines {
            if !engines.contains(&engine) {
                engines.push(engine);
            }
        }
        if engines.is_empty() {
            return FallbackOutcome::EmptyChain {
                checkpoint: empty_checkpoint,
            };
        }
        let mut errors: Vec<(EngineKind, String)> = Vec::new();
        let mut last_checkpoint: Option<Checkpoint> = None;
        for (i, &engine) in engines.iter().enumerate() {
            let mut checkpoint = make_checkpoint(engine);
            checkpoint.engine = Some(engine);
            let attempts = i + 1;
            match executor(engine, &checkpoint) {
                AttemptOutcome::Success(value) => {
                    return FallbackOutcome::Success {
                        engine,
                        value,
                        attempts,
                        checkpoint,
                    };
                }
                AttemptOutcome::FailedBeforeSideEffects { error } => {
                    errors.push((engine, error));
                    last_checkpoint = Some(checkpoint);
                    // loop: checkpoint again, then try next engine
                }
                AttemptOutcome::SideEffectsStarted { error } => {
                    return FallbackOutcome::NeedsRecovery {
                        engine,
                        error,
                        attempts,
                        checkpoint,
                    };
                }
            }
        }
        FallbackOutcome::Exhausted {
            errors,
            attempts: engines.len(),
            checkpoint: last_checkpoint.unwrap_or_else(|| Checkpoint::new("")),
        }
    }
}
