use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::types::{ChangeSource, ComponentKind, ComponentRef};

struct OtpState {
    id: String,
    label: String,
    length: usize,
    slots: Vec<Option<char>>,
    cursor: usize,
    disabled: bool,
    error: Option<String>,
    policy: AgentPolicy,
    binding: Option<RegistryBinding>,
}

/// Fixed-length one-time-code input with digit filtering, paste distribution, backspace navigation,
/// and mandatory `secret: true` redaction.
#[derive(Clone)]
pub struct OtpInput {
    inner: Arc<Mutex<OtpState>>,
}

impl OtpInput {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, length: usize) -> Self {
        let safe_len = length.max(1);
        Self {
            inner: Arc::new(Mutex::new(OtpState {
                id: id.into(),
                label: label.into(),
                length: safe_len,
                slots: vec![None; safe_len],
                cursor: 0,
                disabled: false,
                error: None,
                policy: AgentPolicy::new().with_secret(true),
                binding: None,
            })),
        }
    }

    /// Attaches extra policy flags (such as `confirm` or `hidden`) while keeping `secret: true`.
    #[must_use]
    pub fn with_policy(self, policy: AgentPolicy) -> Self {
        let mut normalized = policy.normalized();
        normalized.secret = true;
        self.inner.lock().policy = normalized;
        self
    }

    #[must_use]
    pub fn with_disabled(self, disabled: bool) -> Self {
        self.inner.lock().disabled = disabled;
        self
    }

    #[must_use]
    pub fn register(&self, registry: &Registry) -> ComponentHandle {
        let handle = registry.register(Arc::new(self.clone()));
        self.inner.lock().binding = Some(RegistryBinding {
            registry: registry.clone(),
            r#ref: handle.r#ref().clone(),
        });
        handle
    }

    #[must_use]
    pub fn register_child(&self, registry: &Registry, parent: &ComponentRef) -> ComponentHandle {
        let handle = registry.register_child(parent, Arc::new(self.clone()));
        self.inner.lock().binding = Some(RegistryBinding {
            registry: registry.clone(),
            r#ref: handle.r#ref().clone(),
        });
        handle
    }

    #[must_use]
    pub fn length(&self) -> usize {
        self.inner.lock().length
    }

    #[must_use]
    pub fn cursor(&self) -> usize {
        self.inner.lock().cursor
    }

    #[must_use]
    pub fn slots(&self) -> Vec<Option<char>> {
        self.inner.lock().slots.clone()
    }

    #[must_use]
    pub fn value(&self) -> String {
        self.inner.lock().slots.iter().flatten().copied().collect()
    }

    #[must_use]
    pub fn is_complete(&self) -> bool {
        let state = self.inner.lock();
        state.slots.iter().all(Option::is_some)
    }

    pub fn set_cursor(&self, index: usize) {
        let mut state = self.inner.lock();
        let max_idx = state.length.saturating_sub(1);
        state.cursor = index.min(max_idx);
    }

    pub fn set_error(&self, error: Option<String>) {
        self.inner.lock().error = error;
    }

    /// Inserts a single character at the current cursor if it is an ASCII digit; ignores non-digits.
    pub fn input_char(&self, ch: char) -> bool {
        self.input_char_with_source(ch, ChangeSource::Keyboard)
    }

    pub fn input_char_with_source(&self, ch: char, source: ChangeSource) -> bool {
        if !ch.is_ascii_digit() {
            return false;
        }
        let (changed, prev, next, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return false;
            }
            let prev: String = state.slots.iter().flatten().copied().collect();
            let idx = state.cursor.min(state.length.saturating_sub(1));
            state.slots[idx] = Some(ch);
            if idx + 1 < state.length {
                state.cursor = idx + 1;
            }
            let next: String = state.slots.iter().flatten().copied().collect();
            (prev != next, prev, next, state.binding.clone())
        };

        if changed && let Some(binding) = binding {
            binding.emit("value", Value::String(next), Value::String(prev), "input", source);
        }
        true
    }

    /// Distributes ASCII digits from `pasted` across slots.
    ///
    /// If `pasted` contains at least `length` digits (full-code paste), fills from slot `0`.
    /// Otherwise distributes starting at the current cursor.
    pub fn paste(&self, pasted: &str) -> String {
        self.paste_with_source(pasted, ChangeSource::Keyboard)
    }

    pub fn paste_with_source(&self, pasted: &str, source: ChangeSource) -> String {
        let digits: Vec<char> = pasted.chars().filter(char::is_ascii_digit).collect();
        let (changed, prev, next, binding) = {
            let mut state = self.inner.lock();
            if state.disabled || digits.is_empty() {
                let current: String = state.slots.iter().flatten().copied().collect();
                return current;
            }
            let prev: String = state.slots.iter().flatten().copied().collect();
            let start = if digits.len() >= state.length { 0 } else { state.cursor.min(state.length.saturating_sub(1)) };
            let mut last_written = start;
            for (offset, digit) in digits.into_iter().enumerate() {
                let idx = start + offset;
                if idx >= state.length {
                    break;
                }
                state.slots[idx] = Some(digit);
                last_written = idx;
            }
            state.cursor = (last_written + 1).min(state.length.saturating_sub(1));
            let next: String = state.slots.iter().flatten().copied().collect();
            (prev != next, prev, next, state.binding.clone())
        };

        if changed && let Some(binding) = binding {
            binding.emit("value", Value::String(next.clone()), Value::String(prev), "paste", source);
        }
        next
    }

    /// Clears the current slot if filled; otherwise steps back one slot and clears it.
    pub fn backspace(&self) -> bool {
        self.backspace_with_source(ChangeSource::Keyboard)
    }

    pub fn backspace_with_source(&self, source: ChangeSource) -> bool {
        let (changed, prev, next, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return false;
            }
            let prev: String = state.slots.iter().flatten().copied().collect();
            let idx = state.cursor.min(state.length.saturating_sub(1));
            if state.slots[idx].is_some() {
                state.slots[idx] = None;
            } else if idx > 0 {
                let prev_idx = idx - 1;
                state.cursor = prev_idx;
                state.slots[prev_idx] = None;
            }
            let next: String = state.slots.iter().flatten().copied().collect();
            (prev != next, prev, next, state.binding.clone())
        };

        if changed && let Some(binding) = binding {
            binding.emit("value", Value::String(next), Value::String(prev), "backspace", source);
        }
        changed
    }

    /// Replaces the entire code with filtered ASCII digits truncated to `length`.
    pub fn set_value(&self, raw: &str, source: ChangeSource) -> String {
        let digits: Vec<char> = raw.chars().filter(char::is_ascii_digit).collect();
        let (changed, prev, next, binding) = {
            let mut state = self.inner.lock();
            let prev: String = state.slots.iter().flatten().copied().collect();
            state.slots.fill(None);
            let mut count = 0usize;
            for (idx, digit) in digits.into_iter().take(state.length).enumerate() {
                state.slots[idx] = Some(digit);
                count = idx + 1;
            }
            state.cursor = count.min(state.length.saturating_sub(1));
            let next: String = state.slots.iter().flatten().copied().collect();
            (prev != next, prev, next, state.binding.clone())
        };

        if changed && let Some(binding) = binding {
            binding.emit("value", Value::String(next.clone()), Value::String(prev), "set-value", source);
        }
        next
    }

    pub fn clear(&self, source: ChangeSource) {
        let _ = self.set_value("", source);
    }
}

impl ComponentAdapter for OtpInput {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let code: String = state.slots.iter().flatten().copied().collect();
        let mut map = BTreeMap::new();
        map.insert("value".to_owned(), Value::String(code));

        let mut policy = state.policy.clone();
        policy.secret = true;

        ComponentSnapshot {
            kind: ComponentKind::OtpInput,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            state: map,
            state_keys: vec!["value".to_owned()],
            error: state.error.clone(),
            disabled: state.disabled,
            actions: vec!["setValue".to_owned(), "clear".to_owned()],
            policy,
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        match action {
            "setValue" => {
                let raw = match args.first() {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Number(n)) => n.to_string(),
                    Some(Value::Null) => String::new(),
                    _ => {
                        return Err(SdkError::InvalidArgument("setValue on otp-input takes a string of digits.".to_owned()));
                    }
                };
                let value = self.set_value(&raw, source);
                Ok(Value::String(value))
            }
            "clear" => {
                self.clear(source);
                Ok(Value::Bool(true))
            }
            other => Err(SdkError::UnsupportedAction(format!("otp-input does not support {other}."))),
        }
    }
}
