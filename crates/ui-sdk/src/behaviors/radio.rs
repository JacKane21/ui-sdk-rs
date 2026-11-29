use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::text::fold;
use crate::types::{ChangeSource, ComponentKind, ComponentRef, OptionItem};

type RadioChangeHandler = Arc<dyn Fn(&str, ChangeSource) + Send + Sync>;

/// One option inside a [`RadioGroup`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RadioOption {
    pub value: String,
    pub label: String,
    pub description: Option<String>,
    pub disabled: bool,
}

impl RadioOption {
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            description: None,
            disabled: false,
        }
    }

    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    #[must_use]
    pub fn to_option_item(&self) -> OptionItem {
        OptionItem::new(self.value.clone(), self.label.clone()).disabled(self.disabled)
    }
}

struct RadioGroupState {
    id: String,
    label: String,
    description: Option<String>,
    row: Option<String>,
    items: Vec<RadioOption>,
    value: Option<String>,
    busy: Option<String>,
    disabled: bool,
    policy: AgentPolicy,
    on_change: Option<RadioChangeHandler>,
    binding: Option<RegistryBinding>,
}

/// Single-select radio group / radio list with per-option disabled, description, and busy row state.
#[derive(Clone)]
pub struct RadioGroup {
    inner: Arc<Mutex<RadioGroupState>>,
}

impl RadioGroup {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, items: Vec<RadioOption>, initial_value: Option<String>) -> Self {
        let value = initial_value.filter(|v| items.iter().any(|it| it.value == *v && !it.disabled));
        Self {
            inner: Arc::new(Mutex::new(RadioGroupState {
                id: id.into(),
                label: label.into(),
                description: None,
                row: None,
                items,
                value,
                busy: None,
                disabled: false,
                policy: AgentPolicy::default(),
                on_change: None,
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_description(self, description: impl Into<String>) -> Self {
        self.inner.lock().description = Some(description.into());
        self
    }

    #[must_use]
    pub fn with_row(self, row: impl Into<String>) -> Self {
        self.inner.lock().row = Some(row.into());
        self
    }

    #[must_use]
    pub fn with_disabled(self, disabled: bool) -> Self {
        self.inner.lock().disabled = disabled;
        self
    }

    #[must_use]
    pub fn with_policy(self, policy: AgentPolicy) -> Self {
        self.inner.lock().policy = policy.normalized();
        self
    }

    #[must_use]
    pub fn on_change<F>(self, handler: F) -> Self
    where
        F: Fn(&str, ChangeSource) + Send + Sync + 'static,
    {
        self.inner.lock().on_change = Some(Arc::new(handler));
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
    pub fn id(&self) -> String {
        self.inner.lock().id.clone()
    }

    #[must_use]
    pub fn label(&self) -> String {
        self.inner.lock().label.clone()
    }

    #[must_use]
    pub fn description(&self) -> Option<String> {
        self.inner.lock().description.clone()
    }

    #[must_use]
    pub fn value(&self) -> Option<String> {
        self.inner.lock().value.clone()
    }

    #[must_use]
    pub fn busy(&self) -> Option<String> {
        self.inner.lock().busy.clone()
    }

    #[must_use]
    pub fn is_disabled(&self) -> bool {
        self.inner.lock().disabled
    }

    #[must_use]
    pub fn items(&self) -> Vec<RadioOption> {
        self.inner.lock().items.clone()
    }

    /// Replaces the radio option list in place without re-registering.
    pub fn set_items(&self, items: Vec<RadioOption>) {
        self.inner.lock().items = items;
    }

    /// Marks one option value as currently loading/busy (or `None` to clear).
    pub fn set_busy(&self, busy: Option<String>) {
        let (prev_pending, next_pending, binding) = {
            let mut state = self.inner.lock();
            let prev_pending = state.busy.is_some();
            let next_pending = busy.is_some();
            state.busy = busy;
            (prev_pending, next_pending, state.binding.clone())
        };
        if prev_pending != next_pending
            && let Some(binding) = binding
        {
            binding.emit("pending", Value::Bool(next_pending), Value::Bool(prev_pending), "busy", ChangeSource::Programmatic);
        }
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    /// Selects a radio option by value or folded label, rejecting unknown or disabled items.
    pub fn select(&self, target: &str, source: ChangeSource) -> Result<String, SdkError> {
        let (prev, next, handler, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return Err(SdkError::Disabled(format!("{} is disabled.", state.label)));
            }
            let needle = fold(target);
            let matched = state
                .items
                .iter()
                .find(|item| item.value == target)
                .or_else(|| state.items.iter().find(|item| fold(&item.label) == needle))
                .cloned();

            let Some(item) = matched else {
                return Err(SdkError::InvalidArgument(format!("No option \"{target}\" in {}.", state.label)));
            };
            if item.disabled {
                return Err(SdkError::Disabled(format!("\"{}\" in {} is disabled.", item.label, state.label)));
            }

            let prev = state.value.clone();
            state.value = Some(item.value.clone());
            (prev, item.value, state.on_change.clone(), state.binding.clone())
        };

        if prev.as_deref() != Some(next.as_str()) {
            if let Some(handler) = handler {
                handler(&next, source);
            }
            if let Some(binding) = binding {
                binding.emit("value", Value::String(next.clone()), prev.map_or(Value::Null, Value::String), "select", source);
            }
        }
        Ok(next)
    }

    /// Moves selection to the next enabled radio option, wrapping around.
    pub fn select_next(&self, source: ChangeSource) -> Option<String> {
        self.step(1, "next", source)
    }

    /// Moves selection to the previous enabled radio option, wrapping around.
    pub fn select_previous(&self, source: ChangeSource) -> Option<String> {
        self.step(-1, "previous", source)
    }

    fn step(&self, delta: isize, reason: &str, source: ChangeSource) -> Option<String> {
        let (prev, next, handler, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return state.value.clone();
            }
            let enabled: Vec<String> = state.items.iter().filter(|it| !it.disabled).map(|it| it.value.clone()).collect();
            if enabled.is_empty() {
                return state.value.clone();
            }
            let target_idx = match state.value.as_ref().and_then(|v| enabled.iter().position(|e| e == v)) {
                Some(idx) => {
                    let len = enabled.len();
                    if delta >= 0 { (idx + 1) % len } else { (idx + len - 1) % len }
                }
                None => {
                    if delta >= 0 {
                        0
                    } else {
                        enabled.len() - 1
                    }
                }
            };
            let prev = state.value.clone();
            let chosen = enabled[target_idx].clone();
            state.value = Some(chosen.clone());
            (prev, chosen, state.on_change.clone(), state.binding.clone())
        };

        if prev.as_deref() != Some(next.as_str()) {
            if let Some(handler) = handler {
                handler(&next, source);
            }
            if let Some(binding) = binding {
                binding.emit("value", Value::String(next.clone()), prev.map_or(Value::Null, Value::String), reason, source);
            }
        }
        Some(next)
    }
}

impl ComponentAdapter for RadioGroup {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("value".to_owned(), state.value.clone().map_or(Value::Null, Value::String));

        ComponentSnapshot {
            kind: ComponentKind::RadioGroup,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["value".to_owned()],
            items: state.items.iter().map(RadioOption::to_option_item).collect(),
            closed_set: true,
            pending: state.busy.is_some(),
            disabled: state.disabled,
            actions: vec!["setValue".to_owned(), "next".to_owned(), "previous".to_owned()],
            policy: state.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        match action {
            "setValue" => {
                let target = args
                    .first()
                    .and_then(Value::as_str)
                    .ok_or_else(|| SdkError::InvalidArgument("setValue on radio-group takes a string value or label.".to_owned()))?;
                let chosen = self.select(target, source)?;
                Ok(Value::String(chosen))
            }
            "next" => Ok(self.select_next(source).map_or(Value::Null, Value::String)),
            "previous" => Ok(self.select_previous(source).map_or(Value::Null, Value::String)),
            other => Err(SdkError::UnsupportedAction(format!("radio-group does not support {other}."))),
        }
    }
}
