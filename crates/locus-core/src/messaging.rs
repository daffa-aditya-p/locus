//! In-memory message bus with coordinator-full visibility.
//!
//! Every message is appended to one log — including direct worker-to-worker
//! messages, which are allowed but never private from the coordinator.
//! Visibility: the coordinator sees everything; a worker sees messages it
//! sent, messages addressed to it, and shared messages ([`SHARED`]).
//! A per-task cap guards against runaway agent chatter loops.

use std::fmt;

/// Recipient name for messages visible to every agent.
pub const SHARED: &str = "shared";

/// Hard cap on one message body. The per-task cap bounds message
/// count, but task-less messages are uncapped and a single unbounded
/// body (a runaway agent pasting a whole file/log) would otherwise be
/// stored verbatim in the in-memory log.
pub const MAX_MESSAGE_BODY_BYTES: usize = 64 * 1024;

/// One logged message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Bus-assigned id, `"msg-<seq>"`.
    pub id: String,
    /// Sender agent id.
    pub from: String,
    /// Recipient agent id, or [`SHARED`].
    pub to: String,
    pub task_id: Option<String>,
    pub body: String,
    /// Monotonic sequence number, starting at 1.
    pub seq: u64,
}

impl Message {
    pub fn is_shared(&self) -> bool {
        self.to == SHARED
    }
}

/// Why a message was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageError {
    InvalidMessage(String),
    /// Per-task runaway cap reached.
    RateLimit { task_id: String, max: usize },
}

impl fmt::Display for MessageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MessageError::InvalidMessage(m) => write!(f, "invalid message: {m}"),
            MessageError::RateLimit { task_id, max } => write!(
                f,
                "message limit reached for task {task_id:?}: max {max} messages per task"
            ),
        }
    }
}

impl std::error::Error for MessageError {}

/// Append-only in-memory message log.
#[derive(Debug, Clone)]
pub struct MessageBus {
    messages: Vec<Message>,
    /// Per-task message counts, so the runaway cap check is O(1)
    /// instead of rescanning the whole log on every send.
    task_counts: std::collections::HashMap<String, usize>,
    coordinator_id: String,
    max_messages_per_task: usize,
    next_seq: u64,
}

impl MessageBus {
    /// Bus with a coordinator (sees all) and a per-task message cap.
    /// A cap of 0 rejects every task-scoped message.
    pub fn new(coordinator_id: impl Into<String>, max_messages_per_task: usize) -> Self {
        MessageBus {
            messages: Vec::new(),
            task_counts: std::collections::HashMap::new(),
            coordinator_id: coordinator_id.into(),
            max_messages_per_task,
            next_seq: 1,
        }
    }

    /// Bus wired from config: the coordinator-role agent's stable id
    /// (falls back to the neutral `"coordinator"` address, which no
    /// worker owns, if the roster has none) and the per-task cap.
    pub fn from_config(config: &crate::config::Config) -> Self {
        let coordinator = config
            .coordinator()
            .map(|c| c.id.clone())
            .unwrap_or_else(|| "coordinator".to_string());
        MessageBus::new(coordinator, config.max_messages_per_task)
    }

    pub fn coordinator_id(&self) -> &str {
        &self.coordinator_id
    }

    pub fn max_messages_per_task(&self) -> usize {
        self.max_messages_per_task
    }

    pub fn set_max_messages_per_task(&mut self, max: usize) {
        self.max_messages_per_task = max;
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// The full log, in sequence order. (This is the coordinator's view;
    /// use [`MessageBus::visible_to`] for a worker's view.)
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Send (log) a message. `to` is an agent id or [`SHARED`].
    /// Task-scoped messages count against the per-task cap; messages with
    /// no task are uncapped. Returns the stored message.
    pub fn send(
        &mut self,
        from: impl Into<String>,
        to: impl Into<String>,
        task_id: Option<&str>,
        body: impl Into<String>,
    ) -> Result<Message, MessageError> {
        // Addresses are stored trimmed: " sweet " must reach sweet's
        // inbox and " michie " must not dodge coordinator visibility
        // accounting by being a different string. (Example id in the
        // original note was a legacy roster id; rule is id-generic.)
        let from = from.into().trim().to_string();
        let to = to.into().trim().to_string();
        let body = body.into();
        if from.is_empty() {
            return Err(MessageError::InvalidMessage("sender must not be empty".into()));
        }
        if to.is_empty() {
            return Err(MessageError::InvalidMessage(
                "recipient must not be empty".into(),
            ));
        }
        if body.trim().is_empty() {
            return Err(MessageError::InvalidMessage("body must not be empty".into()));
        }
        if body.len() > MAX_MESSAGE_BODY_BYTES {
            return Err(MessageError::InvalidMessage(format!(
                "body too large: {} bytes, max {MAX_MESSAGE_BODY_BYTES}",
                body.len()
            )));
        }
        if let Some(task_id) = task_id {
            let count = self.task_counts.get(task_id).copied().unwrap_or(0);
            if count >= self.max_messages_per_task {
                return Err(MessageError::RateLimit {
                    task_id: task_id.to_string(),
                    max: self.max_messages_per_task,
                });
            }
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        let message = Message {
            id: format!("msg-{seq}"),
            from,
            to,
            task_id: task_id.map(|t| t.to_string()),
            body,
            seq,
        };
        if let Some(task_id) = &message.task_id {
            *self.task_counts.entry(task_id.clone()).or_insert(0) += 1;
        }
        self.messages.push(message.clone());
        Ok(message)
    }

    /// Whether `agent_id` may see `message`: coordinator sees all; others
    /// see their own sent/received plus shared.
    pub fn can_see(&self, agent_id: &str, message: &Message) -> bool {
        agent_id == self.coordinator_id
            || message.from == agent_id
            || message.to == agent_id
            || message.is_shared()
    }

    /// All messages visible to `agent_id`, in sequence order.
    pub fn visible_to(&self, agent_id: &str) -> Vec<&Message> {
        self.messages
            .iter()
            .filter(|m| self.can_see(agent_id, m))
            .collect()
    }

    /// Messages logged against one task, in sequence order.
    pub fn for_task(&self, task_id: &str) -> Vec<&Message> {
        self.messages
            .iter()
            .filter(|m| m.task_id.as_deref() == Some(task_id))
            .collect()
    }

    /// How many messages are logged against one task.
    pub fn count_for_task(&self, task_id: &str) -> usize {
        self.task_counts.get(task_id).copied().unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_coordinator_all_worker_own_plus_shared() {
        let mut bus = MessageBus::new("michie", 100);
        bus.send("michie", "sweet", Some("t1"), "please build the UI").unwrap();
        bus.send("sweet", "suro", Some("t1"), "direct worker msg").unwrap();
        bus.send("suro", SHARED, None, "announcement").unwrap();
        bus.send("dipan", "alexandra", Some("t2"), "unrelated").unwrap();

        assert_eq!(bus.visible_to("michie").len(), 4, "coordinator sees all");
        let sweet: Vec<&str> = bus
            .visible_to("sweet")
            .iter()
            .map(|m| m.body.as_str())
            .collect();
        assert_eq!(
            sweet,
            vec!["please build the UI", "direct worker msg", "announcement"],
            "own + shared, not dipan->alexandra"
        );
        // Direct worker-to-worker is logged and coordinator-visible.
        assert!(bus
            .visible_to("michie")
            .iter()
            .any(|m| m.from == "sweet" && m.to == "suro"));
        assert_eq!(bus.for_task("t1").len(), 2);
        assert_eq!(bus.messages()[0].id, "msg-1");
        assert_eq!(bus.messages()[3].seq, 4);
    }

    #[test]
    fn runaway_cap_per_task() {
        let mut bus = MessageBus::new("michie", 3);
        for i in 0..3 {
            bus.send("sweet", "suro", Some("t1"), format!("ping {i}")).unwrap();
        }
        let err = bus.send("suro", "sweet", Some("t1"), "pong").unwrap_err();
        assert_eq!(
            err,
            MessageError::RateLimit {
                task_id: "t1".into(),
                max: 3
            }
        );
        // Other tasks and task-less messages are unaffected.
        bus.send("sweet", "suro", Some("t2"), "other task").unwrap();
        bus.send("sweet", SHARED, None, "no task").unwrap();
        assert_eq!(bus.count_for_task("t1"), 3);
        // Raising the cap unblocks.
        bus.set_max_messages_per_task(10);
        bus.send("suro", "sweet", Some("t1"), "pong").unwrap();
    }

    #[test]
    fn invalid_messages_rejected() {
        let mut bus = MessageBus::new("michie", 100);
        assert!(bus.send("", "sweet", None, "hi").is_err());
        assert!(bus.send("michie", "", None, "hi").is_err());
        assert!(bus.send("michie", "sweet", None, "  ").is_err());
        assert!(bus.is_empty());
    }

    #[test]
    fn from_config_wires_coordinator_and_cap() {
        let cfg = crate::config::Config::default_locus();
        let bus = MessageBus::from_config(&cfg);
        assert_eq!(bus.coordinator_id(), "coordinator");
        assert_eq!(bus.max_messages_per_task(), 100);
    }
}
