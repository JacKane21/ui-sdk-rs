use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Placeholder used when a `secret` field, error, or change value is exposed to agents.
pub const REDACTED: &str = "[redacted]";

/// Default confirmation message when `confirm` is empty or whitespace-only.
pub const DEFAULT_CONFIRM_MESSAGE: &str = "This needs a person.";

/// Maximum number of Unicode scalar values kept in a confirmation message.
pub const CONFIRM_MAX_CHARS: usize = 200;

/// Trims `raw`, truncates to `CONFIRM_MAX_CHARS`, and falls back to `DEFAULT_CONFIRM_MESSAGE` if empty.
#[must_use]
pub fn normalize_confirm(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return DEFAULT_CONFIRM_MESSAGE.to_owned();
    }
    trimmed.chars().take(CONFIRM_MAX_CHARS).collect()
}

/// Agent visibility, privacy, and human-confirmation policy for a component, button, or container scope.
///
/// Mirrors `@ui-sdk/core`'s `data-agent-confirm`, `data-agent-secret`, and `data-agent-hidden` marks,
/// including ancestor inheritance.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPolicy {
    /// When `Some`, an agent action requires human approval (or an explicit `AllowFn` gate).
    pub confirm: Option<String>,
    /// When `true`, non-empty values, queries, errors, and non-boolean results are redacted to `"[redacted]"`.
    pub secret: bool,
    /// When `true`, the component is invisible to `snapshot`, `query`, `subscribe`/`changes`, and refused in `act`.
    pub hidden: bool,
}

impl AgentPolicy {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks this policy as requiring human confirmation, normalizing empty/long text.
    #[must_use]
    pub fn with_confirm(mut self, confirm: impl AsRef<str>) -> Self {
        self.confirm = Some(normalize_confirm(confirm.as_ref()));
        self
    }

    #[must_use]
    pub const fn with_secret(mut self, secret: bool) -> Self {
        self.secret = secret;
        self
    }

    #[must_use]
    pub const fn with_hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }

    /// Returns a normalized copy (ensuring any `confirm` is trimmed, bounded, and non-empty).
    #[must_use]
    pub fn normalized(&self) -> Self {
        Self {
            confirm: self.confirm.as_deref().map(normalize_confirm),
            secret: self.secret,
            hidden: self.hidden,
        }
    }

    /// Merges `self` (child/closer) over `ancestor` (parent/outer).
    ///
    /// Nearest `confirm` wins; `secret` and `hidden` propagate monotonically from any ancestor.
    #[must_use]
    pub fn inherit_from(&self, ancestor: &Self) -> Self {
        let own = self.normalized();
        let parent = ancestor.normalized();
        Self {
            confirm: own.confirm.or(parent.confirm),
            secret: own.secret || parent.secret,
            hidden: own.hidden || parent.hidden,
        }
    }
}

/// Redacts a component state/result value when `secret` is true and the value is non-empty and non-null.
///
/// Mirrors `@ui-sdk/core`'s `redact(entry, value)`: empty strings and `null` remain observable so
/// agents can tell whether a secret field is empty vs filled (`"[redacted]"`).
#[must_use]
pub fn redact_value(secret: bool, value: Value) -> Value {
    if !secret {
        return value;
    }
    match &value {
        Value::Null => Value::Null,
        Value::String(s) if s.is_empty() => value,
        _ => Value::String(REDACTED.to_owned()),
    }
}

/// Unconditionally redacts a value when `secret` is true (used for `ObservedChange` `value`/`previous`).
#[must_use]
pub fn redact_observed(secret: bool, value: Value) -> Value {
    if secret { Value::String(REDACTED.to_owned()) } else { value }
}
