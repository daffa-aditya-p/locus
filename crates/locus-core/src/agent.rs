//! Agent profiles: who the coordinator and workers are.
//!
//! A profile is pure configuration. It describes an agent that *can* be
//! started on demand; it holds no process, session, or runtime state, so a
//! dormant agent costs nothing.

use std::fmt;
use std::str::FromStr;

/// Whether an agent coordinates the others or does delegated work.
///
/// Exactly one coordinator is expected in a LOCUS workspace (Michie by
/// default). The coordinator is exempt from the concurrent-worker cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    Coordinator,
    Worker,
}

impl Role {
    /// Canonical lowercase name, as used in TOML (`"coordinator"`/`"worker"`).
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::Coordinator => "coordinator",
            Role::Worker => "worker",
        }
    }

    /// Parse a role name, case-insensitively. Returns `None` if unknown.
    pub fn parse(s: &str) -> Option<Role> {
        match s.trim().to_ascii_lowercase().as_str() {
            "coordinator" => Some(Role::Coordinator),
            "worker" => Some(Role::Worker),
            _ => None,
        }
    }

    pub fn is_coordinator(&self) -> bool {
        matches!(self, Role::Coordinator)
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Role {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Role::parse(s).ok_or_else(|| format!("unknown role: {s:?} (expected coordinator|worker)"))
    }
}

/// Static description of one agent (coordinator or worker).
///
/// All fields are public plain data so the CLI can render/edit profiles
/// without accessor boilerplate. Construct with [`AgentProfile::new`] and
/// override fields, or load from TOML via [`crate::Config`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentProfile {
    /// Stable machine id, e.g. `"michie"`. Used as assignee/message address.
    pub id: String,
    /// Display name, e.g. `"Michie"`.
    pub name: String,
    pub role: Role,
    /// What this agent is for, e.g. `"frontend, UI, design"`.
    pub specialty: String,
    /// Free-form personality/voice notes for the system prompt.
    pub personality: String,
    /// Primary language code, e.g. `"id"` (Indonesian) or `"en"`.
    pub language: String,
    /// Engine CLI that runs this agent, e.g. `"agy"`.
    pub engine: String,
    /// Engines to try, in order, if `engine` is unavailable/fails to start.
    pub fallback_engines: Vec<String>,
    /// Optional model override passed to the engine; `None` = engine default.
    pub model: Option<String>,
    /// Memory namespace isolating this agent's stored memory.
    pub memory_namespace: String,
    /// Skill names this agent may load.
    pub skills: Vec<String>,
    /// MCP server names this agent may connect to.
    pub mcp_servers: Vec<String>,
    /// Granted permission names, e.g. `["read", "write", "execute"]`.
    /// Free-form strings so new permissions need no code change; enforcement
    /// of sensitive actions lives in [`crate::ApprovalPolicy`].
    pub permissions: Vec<String>,
    /// Action-kind names this agent is never allowed to perform
    /// (see [`crate::ActionKind::as_str`]), e.g. `["push", "spending"]`.
    /// Enforced deterministically by [`crate::ApprovalPolicy::decide`].
    pub denied_actions: Vec<String>,
}

impl AgentProfile {
    /// A profile with LOCUS defaults: language `"id"`, engine `"agy"`,
    /// memory namespace = `id`, everything else empty/`None`.
    pub fn new(id: impl Into<String>, name: impl Into<String>, role: Role) -> Self {
        let id = id.into();
        AgentProfile {
            memory_namespace: id.clone(),
            id,
            name: name.into(),
            role,
            specialty: String::new(),
            personality: String::new(),
            language: "id".to_string(),
            engine: "agy".to_string(),
            fallback_engines: Vec::new(),
            model: None,
            skills: Vec::new(),
            mcp_servers: Vec::new(),
            permissions: Vec::new(),
            denied_actions: Vec::new(),
        }
    }

    pub fn is_coordinator(&self) -> bool {
        self.role.is_coordinator()
    }

    /// Engine chain to try in order: primary first, then fallbacks,
    /// de-duplicated, empties dropped.
    pub fn engine_chain(&self) -> Vec<&str> {
        let mut chain: Vec<&str> = Vec::new();
        for e in std::iter::once(&self.engine).chain(self.fallback_engines.iter()) {
            let e = e.trim();
            if !e.is_empty() && !chain.contains(&e) {
                chain.push(e);
            }
        }
        chain
    }

    /// Whether `permission` is in the granted list (exact match).
    pub fn has_permission(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_parse_and_display() {
        assert_eq!(Role::parse("Coordinator"), Some(Role::Coordinator));
        assert_eq!(Role::parse(" worker "), Some(Role::Worker));
        assert_eq!(Role::parse("boss"), None);
        assert_eq!(Role::Coordinator.to_string(), "coordinator");
        assert!(!"worker".parse::<Role>().unwrap().is_coordinator());
    }

    #[test]
    fn profile_defaults_and_engine_chain() {
        let mut a = AgentProfile::new("sweet", "Sweet", Role::Worker);
        assert_eq!(a.language, "id");
        assert_eq!(a.engine, "agy");
        assert_eq!(a.memory_namespace, "sweet");
        assert_eq!(a.model, None);
        a.fallback_engines = vec!["claude".into(), "agy".into(), "".into()];
        assert_eq!(a.engine_chain(), vec!["agy", "claude"]);
        a.permissions = vec!["read".into()];
        assert!(a.has_permission("read"));
        assert!(!a.has_permission("write"));
    }
}
