//! locus-core — the deterministic heart of LOCUS, a lightweight personal
//! AI agent harness.
//!
//! LOCUS has one coordinator-role agent (display name configurable,
//! empty by default) and a small roster of workers, all configurable. Agents are
//! on-demand: dormant agents have no process and cost nothing, at most
//! `max_concurrent_workers` (default 2, coordinator exempt) run at once,
//! and sensitive actions require user approval by deterministic policy,
//! not by prompt.
//!
//! This crate is pure logic with **zero external dependencies**: config
//! (hand-rolled TOML subset), agent profiles, the lifecycle state machine,
//! the concurrency-capped task queue, approval policy, the message bus,
//! and a token estimator. Engine/process/memory concerns live in sibling
//! crates; the CLI wires them together through the types re-exported here.
//!
//! # Quick start
//!
//! ```
//! use locus_core::{Config, Task, TaskQueue, Checkpoint, LifecycleState};
//!
//! let config = Config::default_locus();
//! assert_eq!(config.coordinator().unwrap().id, "coordinator");
//!
//! let mut queue = TaskQueue::from_config(&config);
//! queue.insert(Task::new("t1", "Build the login page").with_assignee("sweet")).unwrap();
//! assert_eq!(queue.start_next().unwrap().as_deref(), Some("t1"));
//! queue.transition("t1", LifecycleState::Working).unwrap();
//! queue.complete_and_dormant("t1", Checkpoint::new("done", "agy")).unwrap();
//! assert!(queue.get("t1").unwrap().is_completed());
//! ```

pub mod agent;
pub mod approval;
pub mod config;
pub mod lifecycle;
pub mod messaging;
pub mod task;
pub mod tokens;
pub mod toml;

pub use agent::{AgentProfile, Role};
pub use approval::{
    ActionKind, ApprovalGrant, ApprovalPolicy, ApprovalSettings, Decision, GrantError,
};
pub use config::{
    Config, MemoryBudgets, DEFAULT_CORE_TOKENS, DEFAULT_MAX_CONCURRENT_WORKERS,
    DEFAULT_MAX_MESSAGES_PER_TASK, DEFAULT_RETRIEVED_TOKENS,
};
pub use lifecycle::{LifecycleError, LifecycleState};
pub use messaging::{Message, MessageBus, MessageError, MAX_MESSAGE_BODY_BYTES, SHARED};
pub use task::{
    normalize_title, Checkpoint, DeadlockReport, Handoff, Priority, QueueError, Task, TaskQueue,
};
pub use tokens::{estimate_tokens, estimate_tokens_total, fits_budget};
pub use toml::{parse_toml, ConfigError, TomlTable, TomlValue};
