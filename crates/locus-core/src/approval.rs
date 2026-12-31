//! Deterministic approval policy for sensitive actions.
//!
//! The decision is a pure function of (action kind, agent profile, policy
//! lists) — no prompt text, model output, or heuristics are involved, so a
//! worker cannot talk its way past a gate. Every sensitive kind requires
//! user approval as a hard floor: configuration may add gates or deny a
//! kind outright, but it can never downgrade a sensitive kind to
//! [`Decision::Allow`] (a worker that can edit config must not be able to
//! switch its own gates off). [`ActionKind::Normal`] is allowed unless
//! gated/denied, and a per-agent deny list (or a policy-wide deny list)
//! wins over everything.

use crate::agent::AgentProfile;
use std::fmt;
use std::str::FromStr;

/// Kind of action an agent wants to perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionKind {
    /// `git push` (any remote/branch).
    Push,
    /// Merge a branch/PR.
    Merge,
    /// Create a pull request.
    CreatePr,
    /// Privileged command (sudo, admin, system changes).
    PrivilegedCommand,
    /// Destructive filesystem op (delete, overwrite, move over).
    DestructiveFs,
    /// Filesystem access outside the agent's workspace scope.
    OutsideScopeFs,
    /// Sending sensitive data to an external party/service.
    SensitiveTransmission,
    /// Installing a skill (new code/instructions into the harness).
    SkillInstall,
    /// Changing permissions, approval policy, or access grants.
    PermissionChange,
    /// Anything that spends money / incurs cost.
    Spending,
    /// Ordinary in-scope work: read, write in workspace, run tests, etc.
    Normal,
}

use ActionKind::*;

impl ActionKind {
    pub const ALL: [ActionKind; 11] = [
        Push,
        Merge,
        CreatePr,
        PrivilegedCommand,
        DestructiveFs,
        OutsideScopeFs,
        SensitiveTransmission,
        SkillInstall,
        PermissionChange,
        Spending,
        Normal,
    ];

    /// The sensitive kinds that require approval by default (all but Normal).
    pub const SENSITIVE: [ActionKind; 10] = [
        Push,
        Merge,
        CreatePr,
        PrivilegedCommand,
        DestructiveFs,
        OutsideScopeFs,
        SensitiveTransmission,
        SkillInstall,
        PermissionChange,
        Spending,
    ];

    /// Canonical snake_case name, as used in TOML deny/require lists.
    pub fn as_str(&self) -> &'static str {
        match self {
            Push => "push",
            Merge => "merge",
            CreatePr => "create_pr",
            PrivilegedCommand => "privileged_command",
            DestructiveFs => "destructive_fs",
            OutsideScopeFs => "outside_scope_fs",
            SensitiveTransmission => "sensitive_transmission",
            SkillInstall => "skill_install",
            PermissionChange => "permission_change",
            Spending => "spending",
            Normal => "normal",
        }
    }

    /// Parse a kind name (case-insensitive; `-`/space treated as `_`).
    pub fn parse(s: &str) -> Option<ActionKind> {
        let norm = s.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        ActionKind::ALL.into_iter().find(|k| k.as_str() == norm)
    }

    pub fn is_sensitive(&self) -> bool {
        !matches!(self, Normal)
    }
}

impl fmt::Display for ActionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ActionKind {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        ActionKind::parse(s).ok_or_else(|| format!("unknown action kind: {s:?}"))
    }
}

/// What the policy says about an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Decision {
    /// Proceed without asking.
    Allow,
    /// Stop and ask the user; proceed only on explicit approval.
    RequireApproval,
    /// Never proceed for this agent/policy, even with approval.
    Deny,
}

impl Decision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Decision::Allow => "allow",
            Decision::RequireApproval => "require_approval",
            Decision::Deny => "deny",
        }
    }
}

impl fmt::Display for Decision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Approval lists as stored in [`crate::Config`] (`[approvals]` in TOML).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalSettings {
    /// Kinds that need user approval. Default: all sensitive kinds.
    pub require_approval: Vec<ActionKind>,
    /// Kinds denied for every agent. Default: empty.
    pub deny: Vec<ActionKind>,
}

impl Default for ApprovalSettings {
    fn default() -> Self {
        ApprovalSettings {
            require_approval: ActionKind::SENSITIVE.to_vec(),
            deny: Vec::new(),
        }
    }
}

/// Runtime approval policy. Build with [`ApprovalPolicy::default_policy`],
/// [`ApprovalPolicy::from_settings`], or [`ApprovalPolicy::from_config`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalPolicy {
    pub require_approval: Vec<ActionKind>,
    pub deny: Vec<ActionKind>,
}

impl ApprovalPolicy {
    /// LOCUS defaults: sensitive kinds require approval, Normal allowed,
    /// nothing denied policy-wide.
    pub fn default_policy() -> Self {
        ApprovalPolicy::from_settings(&ApprovalSettings::default())
    }

    pub fn from_settings(settings: &ApprovalSettings) -> Self {
        ApprovalPolicy {
            require_approval: settings.require_approval.clone(),
            deny: settings.deny.clone(),
        }
    }

    pub fn from_config(config: &crate::config::Config) -> Self {
        ApprovalPolicy::from_settings(&config.approvals)
    }

    pub fn to_settings(&self) -> ApprovalSettings {
        ApprovalSettings {
            require_approval: self.require_approval.clone(),
            deny: self.deny.clone(),
        }
    }

    /// Decide whether `agent` may perform `kind`.
    ///
    /// Order: policy deny list or the agent's own `denied_actions`
    /// → [`Decision::Deny`]; else sensitive kind, or kind in
    /// `require_approval` → [`Decision::RequireApproval`]; else
    /// [`Decision::Allow`]. The sensitive-kind floor is not configurable:
    /// removing e.g. `push` from `require_approval` does not allow it.
    /// Unparseable entries in `denied_actions` are ignored here (config
    /// loading validates them, so this only matters for hand-built profiles).
    pub fn decide(&self, kind: ActionKind, agent: &AgentProfile) -> Decision {
        if self.deny.contains(&kind)
            || agent
                .denied_actions
                .iter()
                .any(|d| ActionKind::parse(d) == Some(kind))
        {
            return Decision::Deny;
        }
        if kind.is_sensitive() || self.require_approval.contains(&kind) {
            return Decision::RequireApproval;
        }
        Decision::Allow
    }
}

impl Default for ApprovalPolicy {
    fn default() -> Self {
        ApprovalPolicy::default_policy()
    }
}

/// Why an [`ApprovalGrant`] could not be consumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrantError {
    /// Already consumed (replay) or revoked/cancelled.
    AlreadyUsed,
    /// `now_unix` is past the grant's expiry.
    Expired,
    /// Action kind, agent, or target differs from what was approved.
    WrongTarget,
}

/// One explicit user approval, bound to exactly one action: a kind, an
/// agent, and a caller-defined target string (e.g. `repo:branch` for a
/// push, a path for a destructive op). Single-use and expiring, so an
/// approval cannot be replayed, retargeted, or held indefinitely.
/// There is deliberately no deserialization: a grant is minted in
/// process from a live user decision, never read back from a state
/// file an agent could edit. Time is caller-supplied (unix seconds)
/// so the check stays deterministic and testable.
// Not Clone: a cloned grant would replay a single-use approval.
#[derive(Debug, PartialEq, Eq)]
pub struct ApprovalGrant {
    kind: ActionKind,
    agent_id: String,
    target: String,
    expires_at_unix: i64,
    used: bool,
}

impl ApprovalGrant {
    pub fn new(
        kind: ActionKind,
        agent_id: impl Into<String>,
        target: impl Into<String>,
        expires_at_unix: i64,
    ) -> Self {
        ApprovalGrant {
            kind,
            agent_id: agent_id.into(),
            target: target.into(),
            expires_at_unix,
            used: false,
        }
    }

    pub fn kind(&self) -> ActionKind {
        self.kind
    }
    pub fn agent_id(&self) -> &str {
        &self.agent_id
    }
    pub fn target(&self) -> &str {
        &self.target
    }
    pub fn is_used(&self) -> bool {
        self.used
    }

    /// Cancel the grant (e.g. the task was cancelled after approval).
    /// A cancelled grant can never be consumed afterwards.
    pub fn revoke(&mut self) {
        self.used = true;
    }

    /// Consume the grant for exactly the approved action. On success
    /// the grant is spent; on any mismatch it is also spent, so a
    /// wrong-target attempt cannot be retried against other targets.
    pub fn consume(
        &mut self,
        kind: ActionKind,
        agent_id: &str,
        target: &str,
        now_unix: i64,
    ) -> Result<(), GrantError> {
        if self.used {
            return Err(GrantError::AlreadyUsed);
        }
        self.used = true;
        if now_unix > self.expires_at_unix {
            return Err(GrantError::Expired);
        }
        if kind != self.kind || agent_id != self.agent_id || target != self.target {
            return Err(GrantError::WrongTarget);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::Role;

    fn worker() -> AgentProfile {
        AgentProfile::new("suro", "Suro", Role::Worker)
    }

    #[test]
    fn defaults_sensitive_require_approval_normal_allows() {
        let policy = ApprovalPolicy::default_policy();
        let agent = worker();
        for kind in ActionKind::SENSITIVE {
            assert_eq!(
                policy.decide(kind, &agent),
                Decision::RequireApproval,
                "{kind}"
            );
        }
        assert_eq!(policy.decide(Normal, &agent), Decision::Allow);
    }

    #[test]
    fn per_agent_deny_wins() {
        let policy = ApprovalPolicy::default_policy();
        let mut agent = worker();
        agent.denied_actions = vec!["push".into(), "spending".into()];
        assert_eq!(policy.decide(Push, &agent), Decision::Deny);
        assert_eq!(policy.decide(Spending, &agent), Decision::Deny);
        assert_eq!(policy.decide(Merge, &agent), Decision::RequireApproval);
        // Another agent is unaffected.
        assert_eq!(policy.decide(Push, &worker()), Decision::RequireApproval);
    }

    #[test]
    fn policy_deny_and_custom_require_list() {
        let mut policy = ApprovalPolicy::default_policy();
        policy.deny = vec![SkillInstall];
        policy.require_approval.retain(|k| *k != CreatePr);
        let agent = worker();
        assert_eq!(policy.decide(SkillInstall, &agent), Decision::Deny);
        // Removed from require list by config => still gated (hard floor).
        assert_eq!(policy.decide(CreatePr, &agent), Decision::RequireApproval);
        // Even Normal can be denied per-agent.
        let mut locked = worker();
        locked.denied_actions = vec!["normal".into()];
        assert_eq!(policy.decide(Normal, &locked), Decision::Deny);
    }

    #[test]
    fn kind_parse_roundtrip() {
        for k in ActionKind::ALL {
            assert_eq!(ActionKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(ActionKind::parse("Create-PR"), Some(CreatePr));
        assert_eq!(ActionKind::parse("yolo"), None);
        assert!(Push.is_sensitive() && !Normal.is_sensitive());
    }
}
