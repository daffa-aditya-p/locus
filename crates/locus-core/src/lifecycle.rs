//! Agent/task lifecycle state machine.
//!
//! LOCUS agents are on-demand: there is no dormant *process*, only a dormant
//! *state*. An agent (or its task) moves through these states and returns to
//! [`LifecycleState::Dormant`] when done, at which point nothing is running.
//!
//! Legal transitions (`can_transition_to` enforces exactly this table;
//! self-transitions are illegal — a no-op is not a transition):
//!
//! | From | To |
//! |---|---|
//! | Dormant | Queued, Starting |
//! | Queued | Starting, Cancelling, Dormant |
//! | Starting | Working, WaitingApproval, WaitingInput, Cancelling, Failed |
//! | Working | Verifying, Checkpoint, WaitingApproval, WaitingInput, Cancelling, Failed |
//! | Verifying | Working, Checkpoint, WaitingApproval, WaitingInput, Cancelling, Failed |
//! | Checkpoint | Dormant, Queued, Working, Failed |
//! | WaitingApproval | Working, Verifying, Checkpoint, Cancelling |
//! | WaitingInput | Working, Verifying, Checkpoint, Cancelling, Failed |
//! | Cancelling | Checkpoint, Dormant, Failed |
//! | Failed | Recovering, Queued, Dormant |
//! | Recovering | Starting, Working, Checkpoint, Cancelling, Failed, Dormant |
//!
//! Terminal-ish states are `Dormant` (resting: a run has ended cleanly and
//! nothing is running) and `Failed` (a run has ended badly). Neither is
//! strictly terminal — `Dormant` can be queued again and `Failed` can enter
//! `Recovering` — but no work happens in either until an explicit transition.

use std::fmt;
use std::str::FromStr;

/// Lifecycle state of an agent run / task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LifecycleState {
    /// Not running. The resting state; zero processes, zero cost.
    Dormant,
    /// Accepted and waiting for a concurrency slot / dependencies.
    Queued,
    /// Engine process is being spawned and initialized.
    Starting,
    /// Actively working on the task.
    Working,
    /// Checking its own (or another agent's) work.
    Verifying,
    /// Writing a checkpoint/handoff before going dormant or continuing.
    Checkpoint,
    /// Blocked until the user approves a sensitive action.
    WaitingApproval,
    /// Blocked until the user (or coordinator) provides input.
    WaitingInput,
    /// Cancellation requested; shutting down cleanly.
    Cancelling,
    /// Run failed. Terminal-ish until recovery/requeue/reset.
    Failed,
    /// Restoring from a checkpoint after a failure.
    Recovering,
}

use LifecycleState::*;

impl LifecycleState {
    /// All states, in declaration order.
    pub const ALL: [LifecycleState; 11] = [
        Dormant,
        Queued,
        Starting,
        Working,
        Verifying,
        Checkpoint,
        WaitingApproval,
        WaitingInput,
        Cancelling,
        Failed,
        Recovering,
    ];

    /// Canonical snake_case name, e.g. `"waiting_approval"`.
    pub fn as_str(&self) -> &'static str {
        match self {
            Dormant => "dormant",
            Queued => "queued",
            Starting => "starting",
            Working => "working",
            Verifying => "verifying",
            Checkpoint => "checkpoint",
            WaitingApproval => "waiting_approval",
            WaitingInput => "waiting_input",
            Cancelling => "cancelling",
            Failed => "failed",
            Recovering => "recovering",
        }
    }

    /// Parse a state name (snake_case, case-insensitive; `-`/space = `_`).
    pub fn parse(s: &str) -> Option<LifecycleState> {
        let norm = s.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        LifecycleState::ALL.into_iter().find(|st| st.as_str() == norm)
    }

    /// States reachable from `self` in one legal transition.
    pub fn allowed_next(&self) -> &'static [LifecycleState] {
        match self {
            Dormant => &[Queued, Starting],
            Queued => &[Starting, Cancelling, Dormant],
            Starting => &[Working, WaitingApproval, WaitingInput, Cancelling, Failed],
            Working => &[
                Verifying,
                Checkpoint,
                WaitingApproval,
                WaitingInput,
                Cancelling,
                Failed,
            ],
            Verifying => &[
                Working,
                Checkpoint,
                WaitingApproval,
                WaitingInput,
                Cancelling,
                Failed,
            ],
            Checkpoint => &[Dormant, Queued, Working, Failed],
            WaitingApproval => &[Working, Verifying, Checkpoint, Cancelling],
            WaitingInput => &[Working, Verifying, Checkpoint, Cancelling, Failed],
            Cancelling => &[Checkpoint, Dormant, Failed],
            Failed => &[Recovering, Queued, Dormant],
            Recovering => &[Starting, Working, Checkpoint, Cancelling, Failed, Dormant],
        }
    }

    /// Whether moving `self -> next` is a legal edge (see module table).
    pub fn can_transition_to(&self, next: LifecycleState) -> bool {
        self.allowed_next().contains(&next)
    }

    /// Move to `next` if legal, else return [`LifecycleError`] unchanged.
    pub fn transition_to(&mut self, next: LifecycleState) -> Result<(), LifecycleError> {
        if self.can_transition_to(next) {
            *self = next;
            Ok(())
        } else {
            Err(LifecycleError {
                from: *self,
                to: next,
            })
        }
    }

    /// Counts toward the concurrent-worker cap: a process is (being) run.
    /// Starting, Working, Verifying, Checkpoint, and Recovering.
    /// Waiting states deliberately do *not* count — a worker blocked on the
    /// user should not starve the queue — but note the process may still
    /// exist; the cap is about concurrent *work*, per LOCUS spec.
    pub fn is_active(&self) -> bool {
        matches!(self, Starting | Working | Verifying | Checkpoint | Recovering)
    }

    /// Alias for [`LifecycleState::is_active`], named for queue accounting.
    pub fn counts_toward_concurrency(&self) -> bool {
        self.is_active()
    }

    pub fn is_dormant(&self) -> bool {
        matches!(self, Dormant)
    }

    /// Blocked on a human/coordinator decision.
    pub fn is_waiting(&self) -> bool {
        matches!(self, WaitingApproval | WaitingInput)
    }

    /// Open = a run exists or is pending: not Dormant and not Failed.
    /// Used for duplicate-task detection (an open task already covers it).
    pub fn is_open(&self) -> bool {
        !matches!(self, Dormant | Failed)
    }

    /// Terminal-ish: no work happens until an explicit transition out.
    /// `Dormant` (clean rest) and `Failed` (ended badly).
    pub fn is_terminal_ish(&self) -> bool {
        matches!(self, Dormant | Failed)
    }
}

impl Default for LifecycleState {
    fn default() -> Self {
        Dormant
    }
}

impl fmt::Display for LifecycleState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LifecycleState {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        LifecycleState::parse(s).ok_or_else(|| format!("unknown lifecycle state: {s:?}"))
    }
}

/// An illegal lifecycle transition was attempted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LifecycleError {
    pub from: LifecycleState,
    pub to: LifecycleState,
}

impl fmt::Display for LifecycleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "illegal lifecycle transition: {} -> {}", self.from, self.to)
    }
}

impl std::error::Error for LifecycleError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn happy_path_is_legal() {
        let mut s = Dormant;
        for next in [Queued, Starting, Working, Verifying, Checkpoint, Dormant] {
            s.transition_to(next).unwrap();
        }
        assert!(s.is_dormant());
    }

    #[test]
    fn illegal_transitions_rejected() {
        assert!(!Dormant.can_transition_to(Working));
        assert!(!Dormant.can_transition_to(Dormant)); // no self-transition
        assert!(!Queued.can_transition_to(Working)); // must pass Starting
        assert!(!Working.can_transition_to(Dormant)); // must checkpoint/cancel
        assert!(!Working.can_transition_to(Queued));
        assert!(!Failed.can_transition_to(Working)); // must recover first
        let mut s = Working;
        assert_eq!(
            s.transition_to(Dormant),
            Err(LifecycleError {
                from: Working,
                to: Dormant
            })
        );
        assert_eq!(s, Working, "failed transition leaves state unchanged");
    }

    #[test]
    fn approval_and_recovery_paths() {
        assert!(Working.can_transition_to(WaitingApproval));
        assert!(WaitingApproval.can_transition_to(Working));
        assert!(WaitingApproval.can_transition_to(Checkpoint)); // denied: wrap up
        assert!(Failed.can_transition_to(Recovering));
        assert!(Recovering.can_transition_to(Working));
        assert!(Cancelling.can_transition_to(Checkpoint));
        assert!(Checkpoint.can_transition_to(Queued)); // next task, same agent
    }

    #[test]
    fn active_set_matches_spec() {
        let active: Vec<_> = LifecycleState::ALL
            .into_iter()
            .filter(|s| s.is_active())
            .collect();
        assert_eq!(
            active,
            vec![Starting, Working, Verifying, Checkpoint, Recovering]
        );
        assert!(!WaitingApproval.is_active());
        assert!(!Queued.is_active());
        assert!(Dormant.is_terminal_ish() && Failed.is_terminal_ish());
        assert!(!Working.is_terminal_ish());
        assert!(Queued.is_open() && !Dormant.is_open() && !Failed.is_open());
    }

    #[test]
    fn parse_roundtrip() {
        for s in LifecycleState::ALL {
            assert_eq!(LifecycleState::parse(s.as_str()), Some(s));
        }
        assert_eq!(
            LifecycleState::parse("Waiting-Approval"),
            Some(WaitingApproval)
        );
        assert_eq!(LifecycleState::parse("nope"), None);
    }
}
