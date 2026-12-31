//! LOCUS workspace configuration: defaults, TOML load, TOML render.
//!
//! Canonical TOML shape (what [`Config::to_toml_string`] emits and
//! [`Config::from_toml_str`] reads; unknown keys are ignored for forward
//! compatibility, wrong types/values are line-numbered errors):
//!
//! ```toml
//! [workspace]
//! name = "locus"
//! max_concurrent_workers = 2
//!
//! [memory]
//! core_tokens = 2048
//! retrieved_tokens = 4096
//!
//! [messaging]
//! max_messages_per_task = 100
//!
//! [approvals]
//! require_approval = ["push", "merge", ...]
//! deny = []
//!
//! [[agents]]
//! id = "coordinator"
//! name = ""              # optional display name; empty = role label
//! role = "coordinator"
//! specialty = "..."
//! personality = "..."
//! language = "id"
//! engine = "agy"
//! fallback_engines = ["claude"]
//! # model = "..."            # omitted when None
//! memory_namespace = "coordinator"
//! skills = []
//! mcp_servers = []
//! permissions = ["read", "write"]
//! denied_actions = []
//! ```
//!
//! Lenient on input: the authored example shape (`config/locus.example.toml`)
//! is also accepted — `[concurrency] max_concurrent_workers`,
//! `[memory] coordinator_budget_tokens` (alias of `retrieved_tokens`) /
//! `worker_budget_tokens` (alias of `core_tokens`), `[approval]`
//! `require_for_*` booleans (mapped onto `require_approval`; canonical
//! `[approvals]` lists apply first, flags then add/remove), and per-agent
//! `fallback = "codex"` / `mcp = [...]` aliases. Canonical keys win over
//! budget aliases when both are present.
//!
//! Lenient on input: `max_concurrent_workers`/`workspace_name` may also be
//! top-level keys, agents may be `[[agent]]` or `[agents.<id>]` sections,
//! and a config with no agents at all gets the default roster. If
//! `[approvals]` is present but a list is omitted, that list keeps its
//! default. At most one coordinator is allowed.

use crate::agent::{AgentProfile, Role};
use crate::approval::{ActionKind, ApprovalSettings};
use crate::toml::{parse_spanned, quote, quote_array, ConfigError, SKind, SNode};
use std::collections::BTreeMap;

/// Default cap on simultaneously active workers (coordinator exempt).
pub const DEFAULT_MAX_CONCURRENT_WORKERS: usize = 2;
/// Hard ceiling on simultaneously active workers. Config may lower the
/// cap to 1 but never raise it above 2: the cap is a resource/safety
/// invariant, not a preference a config edit can relax.
pub const MAX_CONCURRENT_WORKERS: usize = 2;
/// Upper bounds for config numbers, so a hostile or corrupted config
/// cannot request unbounded memory/context/message volume.
pub const MAX_CORE_TOKENS: usize = 8192;
pub const MAX_RETRIEVED_TOKENS: usize = 16384;
pub const MAX_MESSAGES_PER_TASK: usize = 10_000;
pub const MAX_AGENTS: usize = 64;
/// Engines a profile may name. Anything else (paths, flag-like strings,
/// shell fragments) is rejected at load instead of being handed to a
/// spawner. `claude` is known-but-unadapted: reported unavailable by
/// the CLI, never executed by core.
pub const KNOWN_ENGINES: [&str; 7] = [
    "agy",
    "codex",
    "opencode",
    "api",
    "external-api",
    "external_api",
    "claude",
];
/// Default always-loaded core memory budget, in estimated tokens.
pub const DEFAULT_CORE_TOKENS: usize = 2048;
/// Default retrieved-memory budget per task, in estimated tokens.
pub const DEFAULT_RETRIEVED_TOKENS: usize = 4096;
/// Default runaway guard: max messages logged per task.
pub const DEFAULT_MAX_MESSAGES_PER_TASK: usize = 100;

/// Memory budgets, in estimated tokens (see [`crate::estimate_tokens`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryBudgets {
    /// Always-loaded core memory (identity, standing instructions).
    pub core_tokens: usize,
    /// Memory retrieved per task.
    pub retrieved_tokens: usize,
}

impl Default for MemoryBudgets {
    fn default() -> Self {
        MemoryBudgets {
            core_tokens: DEFAULT_CORE_TOKENS,
            retrieved_tokens: DEFAULT_RETRIEVED_TOKENS,
        }
    }
}

/// Whole-workspace configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub workspace_name: String,
    /// Max workers active at once (Starting/Working/Verifying/Checkpoint/
    /// Recovering). The coordinator never counts against this.
    pub max_concurrent_workers: usize,
    pub memory: MemoryBudgets,
    /// Runaway guard for the message bus, per task.
    pub max_messages_per_task: usize,
    pub agents: Vec<AgentProfile>,
    pub approvals: ApprovalSettings,
}

impl Config {
    /// The default LOCUS roster: one coordinator (stable id
    /// `coordinator`, no display name until the user sets one) plus
    /// four workers. All ids/names/roles configurable via TOML;
    /// existing configs keep their own ids and memory namespaces
    /// verbatim, so upgrading never orphans memory or tasks.
    pub fn default_locus() -> Config {
        Config {
            workspace_name: "locus".to_string(),
            max_concurrent_workers: DEFAULT_MAX_CONCURRENT_WORKERS,
            memory: MemoryBudgets::default(),
            max_messages_per_task: DEFAULT_MAX_MESSAGES_PER_TASK,
            agents: default_agents(),
            approvals: ApprovalSettings::default(),
        }
    }

    /// Parse a config from TOML-subset text. See module docs for the shape.
    pub fn from_toml_str(input: &str) -> Result<Config, ConfigError> {
        // A roster config is kilobytes; refuse megabyte inputs before
        // the parser allocates anything proportional to them.
        const MAX_CONFIG_BYTES: usize = 256 * 1024;
        if input.len() > MAX_CONFIG_BYTES {
            return Err(ConfigError::msg(format!(
                "config is {} bytes, max is {MAX_CONFIG_BYTES}",
                input.len()
            )));
        }
        let root = parse_spanned(input)?;
        let mut cfg = Config::default_locus();
        // Agents are replaced wholesale if the file defines any.

        if let Some(node) = root.get("workspace_name") {
            cfg.workspace_name = as_string(node, "workspace_name")?;
        }
        if let Some(node) = root.get("max_concurrent_workers") {
            cfg.max_concurrent_workers = as_positive_usize(node, "max_concurrent_workers")?;
        }
        if let Some(ws) = table_of(&root, "workspace")? {
            if let Some(node) = ws.get("name") {
                cfg.workspace_name = as_string(node, "workspace.name")?;
            }
            if let Some(node) = ws.get("max_concurrent_workers") {
                cfg.max_concurrent_workers =
                    as_positive_usize(node, "workspace.max_concurrent_workers")?;
            }
        }
        if let Some(conc) = table_of(&root, "concurrency")? {
            if let Some(node) = conc.get("max_concurrent_workers") {
                cfg.max_concurrent_workers =
                    as_positive_usize(node, "concurrency.max_concurrent_workers")?;
            }
        }
        if let Some(mem) = table_of(&root, "memory")? {
            // Authored-example aliases first; canonical keys below win.
            if let Some(node) = mem.get("worker_budget_tokens") {
                cfg.memory.core_tokens = as_positive_usize(node, "memory.worker_budget_tokens")?;
            }
            if let Some(node) = mem.get("coordinator_budget_tokens") {
                cfg.memory.retrieved_tokens =
                    as_positive_usize(node, "memory.coordinator_budget_tokens")?;
            }
            if let Some(node) = mem.get("core_tokens") {
                cfg.memory.core_tokens = as_positive_usize(node, "memory.core_tokens")?;
            }
            if let Some(node) = mem.get("retrieved_tokens") {
                cfg.memory.retrieved_tokens = as_positive_usize(node, "memory.retrieved_tokens")?;
            }
        }
        if let Some(msg) = table_of(&root, "messaging")? {
            if let Some(node) = msg.get("max_messages_per_task") {
                cfg.max_messages_per_task = as_usize(node, "messaging.max_messages_per_task")?;
            }
        }
        if let Some(ap) = table_of(&root, "approvals")? {
            if let Some(node) = ap.get("require_approval") {
                cfg.approvals.require_approval =
                    as_action_kinds(node, "approvals.require_approval")?;
            }
            if let Some(node) = ap.get("deny") {
                cfg.approvals.deny = as_action_kinds(node, "approvals.deny")?;
            }
        }
        // Authored-example shape: [approval] require_for_* = true/false.
        // Applied after [approvals] so a flag can add/remove one kind
        // without restating the whole list. Unknown flags are errors
        // (a typo must not silently drop a gate). `require_for_mcp_install`
        // has no dedicated ActionKind; installing an MCP server is
        // installing new code/instructions, so it gates as SkillInstall
        // and only ever adds (never removes a skill-install gate).
        if let Some(ap) = table_of(&root, "approval")? {
            for (key, node) in ap {
                let Some(suffix) = key.strip_prefix("require_for_") else {
                    continue; // forward-compatible unknown keys
                };
                let required = as_bool(node, &format!("approval.{key}"))?;
                let (kind, add_only) = match suffix {
                    "push" => (ActionKind::Push, false),
                    "merge" => (ActionKind::Merge, false),
                    "pull_request" | "create_pr" | "pr" => (ActionKind::CreatePr, false),
                    "privileged" | "privileged_command" => (ActionKind::PrivilegedCommand, false),
                    "destructive" | "destructive_fs" => (ActionKind::DestructiveFs, false),
                    "outside_scope" | "outside_scope_fs" => (ActionKind::OutsideScopeFs, false),
                    "sensitive_transmission" => (ActionKind::SensitiveTransmission, false),
                    "skill_install" => (ActionKind::SkillInstall, false),
                    "mcp_install" => (ActionKind::SkillInstall, true),
                    "permission_change" => (ActionKind::PermissionChange, false),
                    "spending" => (ActionKind::Spending, false),
                    _ => {
                        return Err(ConfigError::at_line(
                            node.line,
                            format!("approval.{key}: unknown approval flag"),
                        ))
                    }
                };
                if required {
                    if !cfg.approvals.require_approval.contains(&kind) {
                        cfg.approvals.require_approval.push(kind);
                    }
                } else if !add_only {
                    cfg.approvals.require_approval.retain(|k| *k != kind);
                }
            }
        }

        for key in ["agents", "agent"] {
            match root.get(key) {
                Some(SNode {
                    kind: SKind::Tables(list),
                    ..
                }) => {
                    cfg.agents = list
                        .iter()
                        .map(|t| agent_from_table(t, None))
                        .collect::<Result<_, _>>()?;
                }
                Some(SNode {
                    kind: SKind::Table(map),
                    ..
                }) => {
                    // [agents.<id>] sections; BTreeMap => alphabetical order.
                    let mut agents = Vec::new();
                    for (id, node) in map {
                        match &node.kind {
                            SKind::Table(t) => agents.push(agent_from_table(t, Some(id))?),
                            _ => {
                                return Err(ConfigError::at_line(
                                    node.line,
                                    format!("agents.{id} must be a table"),
                                ))
                            }
                        }
                    }
                    cfg.agents = agents;
                }
                Some(SNode {
                    kind: SKind::Arr(items),
                    line,
                }) => {
                    if items.is_empty() {
                        cfg.agents = Vec::new();
                    } else {
                        return Err(ConfigError::at_line(
                            *line,
                            format!("`{key}` must be [[{key}]] tables, not an array of values"),
                        ));
                    }
                }
                Some(node) => {
                    return Err(ConfigError::at_line(
                        node.line,
                        format!("`{key}` must be [[{key}]] tables or [{key}.<id>] sections"),
                    ))
                }
                None => {}
            }
        }
        // Absent agents => default roster, by design.

        // Hard floor, normalized into the stored list too: no config
        // spelling (`require_approval = []`, `require_for_push = false`)
        // can switch a sensitive gate off. Config may only add gates
        // (e.g. `normal`) or deny kinds outright.
        for kind in ActionKind::SENSITIVE {
            if !cfg.approvals.require_approval.contains(&kind) {
                cfg.approvals.require_approval.push(kind);
            }
        }

        cfg.validate()?;
        Ok(cfg)
    }

    /// Structural validation shared by TOML loading and hand-built configs:
    /// non-empty unique agent ids, at most one coordinator, positive caps
    /// and budgets, parseable denied-action names.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.max_concurrent_workers == 0 || self.max_concurrent_workers > MAX_CONCURRENT_WORKERS
        {
            return Err(ConfigError::msg(format!(
                "max_concurrent_workers must be 1..={MAX_CONCURRENT_WORKERS}, got {}",
                self.max_concurrent_workers
            )));
        }
        if self.memory.core_tokens == 0
            || self.memory.core_tokens > MAX_CORE_TOKENS
            || self.memory.retrieved_tokens == 0
            || self.memory.retrieved_tokens > MAX_RETRIEVED_TOKENS
        {
            return Err(ConfigError::msg(format!(
                "memory token budgets must be core 1..={MAX_CORE_TOKENS}, \
                 retrieved 1..={MAX_RETRIEVED_TOKENS}"
            )));
        }
        if self.max_messages_per_task > MAX_MESSAGES_PER_TASK {
            return Err(ConfigError::msg(format!(
                "max_messages_per_task must be at most {MAX_MESSAGES_PER_TASK}"
            )));
        }
        if self.agents.len() > MAX_AGENTS {
            return Err(ConfigError::msg(format!(
                "at most {MAX_AGENTS} agents are allowed"
            )));
        }
        let mut seen: Vec<&str> = Vec::new();
        let mut coordinators = 0;
        for agent in &self.agents {
            // Ids become namespace suffixes, assignee addresses, and
            // (in consumers) path components: keep them to a safe
            // charset so traversal or namespace-smuggling ids can
            // never be minted as an identity.
            if !valid_agent_id(&agent.id) {
                return Err(ConfigError::msg(format!(
                    "invalid agent id {:?} (1..=64 chars: A-Za-z0-9_-, \
                     starting alphanumeric)",
                    agent.id
                )));
            }
            if seen.contains(&agent.id.as_str()) {
                return Err(ConfigError::msg(format!(
                    "duplicate agent id {:?}",
                    agent.id
                )));
            }
            seen.push(&agent.id);
            // Display names reach terminals/state.json: bound length
            // and forbid control characters (escape injection).
            if agent.name.chars().count() > 64
                || agent.name.chars().any(|c| {
                    c.is_control()
                        // Bidi overrides / zero-width: label spoofing.
                        || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}'..='\u{200f}' | '\u{feff}')
                })
            {
                return Err(ConfigError::msg(format!(
                    "agent {:?}: display name must be at most 64 chars, no control characters",
                    agent.id
                )));
            }
            if agent.is_coordinator() {
                coordinators += 1;
            }
            // Per-agent memory isolation: a profile may only name its
            // own namespace, never another agent's or a shared/global
            // one. Both spellings (`suro`, `agent:suro`) are accepted.
            if agent.memory_namespace != agent.id
                && agent.memory_namespace != format!("agent:{}", agent.id)
            {
                return Err(ConfigError::msg(format!(
                    "agent {:?}: memory_namespace {:?} is not its own namespace",
                    agent.id, agent.memory_namespace
                )));
            }
            for engine in std::iter::once(&agent.engine).chain(&agent.fallback_engines) {
                if !KNOWN_ENGINES.contains(&engine.trim().to_ascii_lowercase().as_str()) {
                    return Err(ConfigError::msg(format!(
                        "agent {:?}: unknown engine {engine:?} (allowed: {})",
                        agent.id,
                        KNOWN_ENGINES.join(", ")
                    )));
                }
            }
            // `approve` is the coordinator's privilege; a worker profile
            // granting it to itself is privilege expansion.
            if !agent.is_coordinator()
                && agent
                    .permissions
                    .iter()
                    .any(|p| p.trim().eq_ignore_ascii_case("approve"))
            {
                return Err(ConfigError::msg(format!(
                    "agent {:?}: workers may not hold the \"approve\" permission",
                    agent.id
                )));
            }
            for denied in &agent.denied_actions {
                if ActionKind::parse(denied).is_none() {
                    return Err(ConfigError::msg(format!(
                        "agent {:?}: unknown denied action {denied:?}",
                        agent.id
                    )));
                }
            }
        }
        if coordinators > 1 {
            return Err(ConfigError::msg("at most one coordinator agent is allowed"));
        }
        Ok(())
    }

    /// Render as canonical TOML. `Config::from_toml_str(&cfg.to_toml_string())`
    /// round-trips to an equal config.
    pub fn to_toml_string(&self) -> String {
        let mut out = String::new();
        if self.agents.is_empty() {
            out.push_str("agents = []\n\n");
        }
        out.push_str("[workspace]\n");
        out.push_str(&format!("name = {}\n", quote(&self.workspace_name)));
        out.push_str(&format!(
            "max_concurrent_workers = {}\n\n",
            self.max_concurrent_workers
        ));
        out.push_str("[memory]\n");
        out.push_str(&format!("core_tokens = {}\n", self.memory.core_tokens));
        out.push_str(&format!(
            "retrieved_tokens = {}\n\n",
            self.memory.retrieved_tokens
        ));
        out.push_str("[messaging]\n");
        out.push_str(&format!(
            "max_messages_per_task = {}\n\n",
            self.max_messages_per_task
        ));
        out.push_str("[approvals]\n");
        out.push_str(&format!(
            "require_approval = {}\n",
            quote_array(&kind_names(&self.approvals.require_approval))
        ));
        out.push_str(&format!(
            "deny = {}\n",
            quote_array(&kind_names(&self.approvals.deny))
        ));
        for a in &self.agents {
            out.push_str("\n[[agents]]\n");
            out.push_str(&format!("id = {}\n", quote(&a.id)));
            out.push_str(&format!("name = {}\n", quote(&a.name)));
            out.push_str(&format!("role = {}\n", quote(a.role.as_str())));
            out.push_str(&format!("specialty = {}\n", quote(&a.specialty)));
            out.push_str(&format!("personality = {}\n", quote(&a.personality)));
            out.push_str(&format!("language = {}\n", quote(&a.language)));
            out.push_str(&format!("engine = {}\n", quote(&a.engine)));
            out.push_str(&format!(
                "fallback_engines = {}\n",
                quote_array(&a.fallback_engines)
            ));
            if let Some(model) = &a.model {
                out.push_str(&format!("model = {}\n", quote(model)));
            }
            out.push_str(&format!(
                "memory_namespace = {}\n",
                quote(&a.memory_namespace)
            ));
            out.push_str(&format!("skills = {}\n", quote_array(&a.skills)));
            out.push_str(&format!("mcp_servers = {}\n", quote_array(&a.mcp_servers)));
            out.push_str(&format!("permissions = {}\n", quote_array(&a.permissions)));
            out.push_str(&format!(
                "denied_actions = {}\n",
                quote_array(&a.denied_actions)
            ));
        }
        out
    }

    /// The coordinator profile, if one is configured.
    pub fn coordinator(&self) -> Option<&AgentProfile> {
        self.agents.iter().find(|a| a.is_coordinator())
    }

    /// Look up an agent by id.
    pub fn agent(&self, id: &str) -> Option<&AgentProfile> {
        self.agents.iter().find(|a| a.id == id)
    }

    /// All worker profiles, in config order.
    pub fn workers(&self) -> Vec<&AgentProfile> {
        self.agents.iter().filter(|a| !a.is_coordinator()).collect()
    }
}

impl Default for Config {
    fn default() -> Self {
        Config::default_locus()
    }
}

fn valid_agent_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn kind_names(kinds: &[ActionKind]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for k in kinds {
        let name = k.as_str().to_string();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn default_agents() -> Vec<AgentProfile> {
    let mut coordinator = AgentProfile::new("coordinator", "", Role::Coordinator);
    coordinator.specialty = "coordination, planning, delegation, verification".into();
    coordinator.personality =
        "Calm coordinator. Breaks work into small verified tasks, delegates to workers, \
         checks results before reporting. Speaks Indonesian with the user."
            .into();
    coordinator.language = "id".into();
    coordinator.fallback_engines = vec!["claude".into()];
    coordinator.skills = vec!["locus-handoff".into(), "locus-approval-gate".into(), "locus-memory".into(), "coordinator-briefing".into()];
    coordinator.permissions = vec![
        "read".into(),
        "write".into(),
        "delegate".into(),
        "approve".into(),
    ];

    let worker = |id: &str, name: &str, specialty: &str, personality: &str, skills: &[&str]| {
        let mut a = AgentProfile::new(id, name, Role::Worker);
        a.specialty = specialty.into();
        a.personality = personality.into();
        a.language = "id".into();
        a.fallback_engines = vec!["claude".into()];
        a.skills = skills.iter().map(|s| s.to_string()).collect();
        a.permissions = vec!["read".into(), "write".into(), "execute".into()];
        a
    };

    vec![
        coordinator,
        worker(
            "sweet",
            "Sweet",
            "software engineering — implementation, debugging, code review, tests, tooling",
            "Detail-oriented builder; verifies with tests before claiming done.",
            &["locus-handoff", "locus-approval-gate", "locus-memory", "git-worktree-isolation", "sweet-code-review"],
        ),
        worker(
            "suro",
            "Suro",
            "AI/ML and mathematics — model experiments, data, evaluation, derivations",
            "Pragmatic experimenter; checks leakage and baselines before believing a metric.",
            &["locus-handoff", "locus-approval-gate", "locus-memory", "suro-ml-experiments"],
        ),
        worker(
            "alexandra",
            "Alexandra",
            "deep research — source verification, literature/docs review, comparisons, fact-checking",
            "Thorough researcher; separates evidence from inference and cites sources.",
            &["locus-handoff", "locus-approval-gate", "locus-memory", "alexandra-deep-research"],
        ),
        worker(
            "dipan",
            "Dipan",
            "design — UI/UX, visual identity, layout, design review, asset specs",
            "Design reviewer; checks hierarchy, contrast, and accessibility with evidence.",
            &["locus-handoff", "locus-approval-gate", "locus-memory", "dipan-design-review"],
        ),
    ]
}

// --- TOML node -> typed value helpers (line-numbered type errors) ---

fn table_of<'a>(
    root: &'a BTreeMap<String, SNode>,
    key: &str,
) -> Result<Option<&'a BTreeMap<String, SNode>>, ConfigError> {
    match root.get(key) {
        None => Ok(None),
        Some(SNode {
            kind: SKind::Table(t),
            ..
        }) => Ok(Some(t)),
        Some(node) => Err(ConfigError::at_line(
            node.line,
            format!("`{key}` must be a [{key}] section"),
        )),
    }
}

fn type_name(node: &SNode) -> &'static str {
    match node.kind {
        SKind::Str(_) => "string",
        SKind::Int(_) => "integer",
        SKind::Bool(_) => "boolean",
        SKind::Arr(_) => "array",
        SKind::Table(_) => "table",
        SKind::Tables(_) => "array of tables",
    }
}

fn as_string(node: &SNode, field: &str) -> Result<String, ConfigError> {
    match &node.kind {
        SKind::Str(s) => Ok(s.clone()),
        _ => Err(ConfigError::at_line(
            node.line,
            format!("{field} must be a string, got {}", type_name(node)),
        )),
    }
}

fn as_usize(node: &SNode, field: &str) -> Result<usize, ConfigError> {
    match &node.kind {
        SKind::Int(i) if *i >= 0 => Ok(*i as usize),
        SKind::Int(i) => Err(ConfigError::at_line(
            node.line,
            format!("{field} must not be negative, got {i}"),
        )),
        _ => Err(ConfigError::at_line(
            node.line,
            format!("{field} must be an integer, got {}", type_name(node)),
        )),
    }
}

fn as_positive_usize(node: &SNode, field: &str) -> Result<usize, ConfigError> {
    let v = as_usize(node, field)?;
    if v == 0 {
        return Err(ConfigError::at_line(
            node.line,
            format!("{field} must be at least 1"),
        ));
    }
    Ok(v)
}

fn as_bool(node: &SNode, field: &str) -> Result<bool, ConfigError> {
    match &node.kind {
        SKind::Bool(b) => Ok(*b),
        _ => Err(ConfigError::at_line(
            node.line,
            format!("{field} must be a boolean, got {}", type_name(node)),
        )),
    }
}

fn as_string_vec(node: &SNode, field: &str) -> Result<Vec<String>, ConfigError> {
    match &node.kind {
        SKind::Arr(items) => items
            .iter()
            .map(|item| as_string(item, field))
            .collect::<Result<_, _>>(),
        _ => Err(ConfigError::at_line(
            node.line,
            format!(
                "{field} must be an array of strings, got {}",
                type_name(node)
            ),
        )),
    }
}

fn as_action_kinds(node: &SNode, field: &str) -> Result<Vec<ActionKind>, ConfigError> {
    let names = as_string_vec(node, field)?;
    let mut kinds = Vec::new();
    for name in &names {
        match ActionKind::parse(name) {
            Some(k) => {
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
            }
            None => {
                return Err(ConfigError::at_line(
                    node.line,
                    format!("{field}: unknown action kind {name:?}"),
                ))
            }
        }
    }
    Ok(kinds)
}

fn agent_from_table(
    t: &BTreeMap<String, SNode>,
    id_from_section: Option<&str>,
) -> Result<AgentProfile, ConfigError> {
    let id = match t.get("id") {
        Some(node) => as_string(node, "agents.id")?,
        None => match id_from_section {
            Some(id) => id.to_string(),
            None => {
                return Err(ConfigError::msg(
                    "[[agents]] entry is missing required `id`",
                ))
            }
        },
    };
    if id.trim().is_empty() {
        return Err(ConfigError::msg("agent id must not be empty"));
    }
    let role = match t.get("role") {
        Some(node) => {
            let s = as_string(node, "agents.role")?;
            Role::parse(&s).ok_or_else(|| {
                ConfigError::at_line(
                    node.line,
                    format!("agents.role must be \"coordinator\" or \"worker\", got {s:?}"),
                )
            })?
        }
        None => Role::Worker,
    };
    // `display_name` is the explicit spelling; `name` is the legacy
    // key. Absent name: coordinator shows its role label (empty),
    // a worker falls back to its stable id.
    let name = match t.get("display_name").or_else(|| t.get("name")) {
        Some(node) => as_string(node, "agents.name")?,
        None => match role {
            Role::Coordinator => String::new(),
            Role::Worker => id.clone(),
        },
    };

    let mut a = AgentProfile::new(id, name, role);
    if let Some(node) = t.get("specialty") {
        a.specialty = as_string(node, "agents.specialty")?;
    }
    if let Some(node) = t.get("personality") {
        a.personality = as_string(node, "agents.personality")?;
    }
    if let Some(node) = t.get("language") {
        a.language = as_string(node, "agents.language")?;
    }
    if let Some(node) = t.get("engine") {
        a.engine = as_string(node, "agents.engine")?;
    }
    if let Some(node) = t.get("fallback_engines") {
        a.fallback_engines = as_string_vec(node, "agents.fallback_engines")?;
    }
    if a.fallback_engines.is_empty() {
        if let Some(node) = t.get("fallback") {
            // Authored-example alias: fallback = "codex" (single engine).
            let f = as_string(node, "agents.fallback")?;
            if !f.trim().is_empty() {
                a.fallback_engines = vec![f];
            }
        }
    }
    if let Some(node) = t.get("model") {
        let m = as_string(node, "agents.model")?;
        a.model = if m.trim().is_empty() { None } else { Some(m) };
    }
    if let Some(node) = t.get("memory_namespace") {
        a.memory_namespace = as_string(node, "agents.memory_namespace")?;
    }
    if let Some(node) = t.get("skills") {
        a.skills = as_string_vec(node, "agents.skills")?;
    }
    if let Some(node) = t.get("mcp_servers") {
        a.mcp_servers = as_string_vec(node, "agents.mcp_servers")?;
    }
    if a.mcp_servers.is_empty() {
        if let Some(node) = t.get("mcp") {
            a.mcp_servers = as_string_vec(node, "agents.mcp")?;
        }
    }
    if let Some(node) = t.get("permissions") {
        a.permissions = as_string_vec(node, "agents.permissions")?;
    }
    if let Some(node) = t.get("denied_actions").or_else(|| t.get("deny")) {
        // Validate names now so typos fail at load, with a line number.
        let kinds = as_action_kinds(node, "agents.denied_actions")?;
        a.denied_actions = kind_names(&kinds);
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_coordinator_plus_four_workers() {
        let cfg = Config::default_locus();
        assert_eq!(cfg.workspace_name, "locus");
        assert_eq!(cfg.max_concurrent_workers, 2);
        assert_eq!(cfg.memory.core_tokens, 2048);
        assert_eq!(cfg.memory.retrieved_tokens, 4096);
        let ids: Vec<&str> = cfg.agents.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["coordinator", "sweet", "suro", "alexandra", "dipan"]);
        let michie = cfg.coordinator().unwrap();
        assert_eq!(michie.name, "");
        assert_eq!(michie.display_label(), "Coordinator");
        assert_eq!(michie.memory_namespace, "coordinator");
        assert_eq!(michie.language, "id");
        assert_eq!(cfg.workers().len(), 4);
        assert!(cfg.workers().iter().all(|w| !w.specialty.is_empty()));
        assert_eq!(cfg.approvals.require_approval.len(), 10);
        assert!(cfg.approvals.deny.is_empty());
        cfg.validate().unwrap();
    }

    #[test]
    fn roundtrip_defaults() {
        let cfg = Config::default_locus();
        let text = cfg.to_toml_string();
        let back = Config::from_toml_str(&text).unwrap();
        assert_eq!(back, cfg);
    }

    #[test]
    fn roundtrip_custom_with_model_and_escapes() {
        let mut cfg = Config::default_locus();
        cfg.workspace_name = "my \"quoted\" ws".into();
        cfg.max_concurrent_workers = 1;
        cfg.agents[1].model = Some("some-model".into());
        cfg.agents[1].denied_actions = vec!["push".into(), "spending".into()];
        cfg.approvals.deny = vec![ActionKind::SkillInstall];
        let back = Config::from_toml_str(&cfg.to_toml_string()).unwrap();
        assert_eq!(back, cfg);
    }

    #[test]
    fn roundtrip_empty_roster() {
        let mut cfg = Config::default_locus();
        cfg.agents.clear();
        let back = Config::from_toml_str(&cfg.to_toml_string()).unwrap();
        assert_eq!(back, cfg);
    }

    #[test]
    fn parse_partial_config_keeps_defaults() {
        let cfg =
            Config::from_toml_str("[workspace]\nname = \"kelas\"\n[memory]\ncore_tokens = 1024\n")
                .unwrap();
        assert_eq!(cfg.workspace_name, "kelas");
        assert_eq!(cfg.memory.core_tokens, 1024);
        assert_eq!(cfg.memory.retrieved_tokens, 4096);
        assert_eq!(cfg.agents.len(), 5, "no agents in file => default roster");
    }

    #[test]
    fn parse_custom_agents() {
        let cfg = Config::from_toml_str(
            "max_concurrent_workers = 1\n\
             [[agents]]\nid = \"michie\"\nname = \"Michie\"\nrole = \"coordinator\"\n\
             [[agents]]\nid = \"suro\"\nname = \"Suro\"\nengine = \"codex\"\n\
             fallback_engines = [\"agy\"]\nskills = [\"backend\"]\ndenied_actions = [\"push\"]\n",
        )
        .unwrap();
        assert_eq!(cfg.max_concurrent_workers, 1);
        assert_eq!(cfg.agents.len(), 2);
        let suro = cfg.agent("suro").unwrap();
        assert_eq!(suro.engine, "codex");
        assert_eq!(suro.engine_chain(), vec!["codex", "agy"]);
        assert_eq!(suro.denied_actions, vec!["push"]);
        assert_eq!(suro.memory_namespace, "suro");
    }

    #[test]
    fn parse_agent_sections() {
        let cfg = Config::from_toml_str(
            "[agents.michie]\nname = \"Michie\"\nrole = \"coordinator\"\n[agents.sweet]\n",
        )
        .unwrap();
        assert_eq!(cfg.coordinator().unwrap().id, "michie");
        assert!(cfg.agent("sweet").is_some());
    }

    #[test]
    fn errors_have_line_numbers() {
        // Type error on line 3.
        let e =
            Config::from_toml_str("[workspace]\nname = \"x\"\nmax_concurrent_workers = \"two\"\n")
                .unwrap_err();
        assert_eq!(e.line, Some(3), "{e}");
        // Bad role.
        let e = Config::from_toml_str("[[agents]]\nid = \"a\"\nrole = \"boss\"\n").unwrap_err();
        assert_eq!(e.line, Some(3), "{e}");
        // Zero cap.
        let e = Config::from_toml_str("[workspace]\nmax_concurrent_workers = 0\n").unwrap_err();
        assert_eq!(e.line, Some(2), "{e}");
        // Unknown approval kind.
        let e = Config::from_toml_str("[approvals]\ndeny = [\"yolo\"]\n").unwrap_err();
        assert_eq!(e.line, Some(2), "{e}");
        // Syntax error.
        let e = Config::from_toml_str("this is not toml\n").unwrap_err();
        assert_eq!(e.line, Some(1), "{e}");
    }

    #[test]
    fn parse_authored_example_shape() {
        // Mirrors config/locus.example.toml (aliases must stay meaningful).
        let cfg = Config::from_toml_str(
            "[workspace]\nroot = \"~/workspace/locus-work\"\nlanguage = \"id\"\n\
             [concurrency]\nmax_concurrent_workers = 2\nallow_sub_workers = false\n\
             [memory]\ncoordinator_budget_tokens = 4096\nworker_budget_tokens = 2048\n\
             shared_namespace = \"shared\"\n\
             [approval]\nrequire_for_push = true\nrequire_for_merge = false\n\
             require_for_pull_request = true\nrequire_for_mcp_install = true\n\
             require_for_spending = true\n\
             [[agents]]\nid = \"michie\"\nrole = \"coordinator\"\nengine = \"agy\"\n\
             fallback = \"codex\"\nmodel = \"\"\nprofile = \"profiles/michie.md\"\n\
             mcp = [\"filesystem\", \"github\"]\n",
        )
        .unwrap();
        assert_eq!(cfg.max_concurrent_workers, 2);
        assert_eq!(cfg.memory.core_tokens, 2048);
        assert_eq!(cfg.memory.retrieved_tokens, 4096);
        assert!(cfg.approvals.require_approval.contains(&ActionKind::Push));
        // require_for_merge = false cannot switch the gate off (hard floor).
        assert!(cfg.approvals.require_approval.contains(&ActionKind::Merge));
        assert!(cfg
            .approvals
            .require_approval
            .contains(&ActionKind::CreatePr));
        assert!(cfg
            .approvals
            .require_approval
            .contains(&ActionKind::SkillInstall));
        let michie = cfg.coordinator().unwrap();
        assert_eq!(michie.fallback_engines, vec!["codex"]);
        assert_eq!(michie.mcp_servers, vec!["filesystem", "github"]);
        assert_eq!(michie.model, None);
        // Canonical budget keys win over aliases; typo'd flag errors.
        let cfg =
            Config::from_toml_str("[memory]\nworker_budget_tokens = 111\ncore_tokens = 222\n")
                .unwrap();
        assert_eq!(cfg.memory.core_tokens, 222);
        assert!(Config::from_toml_str("[approval]\nrequire_for_yolo = true\n").is_err());
        assert!(Config::from_toml_str("[approval]\nrequire_for_push = \"yes\"\n").is_err());
    }

    #[test]
    fn legacy_roster_migrates_without_losing_identity() {
        // Pre-existing install: personal coordinator id/name/namespace.
        // Loading must preserve all three verbatim (memory/tasks key
        // off them); only the label gains the role suffix.
        let cfg = Config::from_toml_str(
            "[[agents]]\nid = \"michie\"\nname = \"Michie\"\nrole = \"coordinator\"\n\
             memory_namespace = \"michie\"\npermissions = [\"approve\"]\n\
             [[agents]]\nid = \"sweet\"\ndisplay_name = \"Gula\"\n",
        )
        .unwrap();
        let c = cfg.coordinator().unwrap();
        assert_eq!((c.id.as_str(), c.memory_namespace.as_str()), ("michie", "michie"));
        assert_eq!(c.display_label(), "Michie \u{2014} Coordinator");
        assert_eq!(cfg.agent("sweet").unwrap().display_label(), "Gula");
        // Round-trip (what a rename rewrite emits) keeps identity.
        let mut cfg2 = cfg.clone();
        cfg2.agents[0].rename("Lain");
        let back = Config::from_toml_str(&cfg2.to_toml_string()).unwrap();
        let c2 = back.coordinator().unwrap();
        assert_eq!((c2.id.as_str(), c2.memory_namespace.as_str()), ("michie", "michie"));
        assert_eq!(c2.permissions, vec!["approve"]);
        assert_eq!(c2.display_label(), "Lain \u{2014} Coordinator");
        // Escape-bearing / overlong display names are refused.
        assert!(Config::from_toml_str(
            "[[agents]]\nid = \"a\"\nname = \"x\\u001b[31m\"\n"
        )
        .is_err());
    }

    #[test]
    fn validation_rejects_dup_ids_and_two_coordinators() {
        let e =
            Config::from_toml_str("[[agents]]\nid = \"a\"\n[[agents]]\nid = \"a\"\n").unwrap_err();
        assert!(e.message.contains("duplicate"), "{e}");
        let e = Config::from_toml_str(
            "[[agents]]\nid = \"a\"\nrole = \"coordinator\"\n\
             [[agents]]\nid = \"b\"\nrole = \"coordinator\"\n",
        )
        .unwrap_err();
        assert!(e.message.contains("coordinator"), "{e}");
    }
}
