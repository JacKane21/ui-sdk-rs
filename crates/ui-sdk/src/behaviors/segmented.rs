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

struct SegmentedState {
    id: String,
    label: String,
    row: Option<String>,
    items: Vec<OptionItem>,
    value: Option<String>,
    disabled: bool,
    policy: AgentPolicy,
    binding: Option<RegistryBinding>,
}

/// Single-select segmented control with disabled items and keyboard next/previous wrapping.
#[derive(Clone)]
pub struct SegmentedControl {
    inner: Arc<Mutex<SegmentedState>>,
}

impl SegmentedControl {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, items: Vec<OptionItem>, initial_value: Option<String>) -> Self {
        let value = initial_value.filter(|v| items.iter().any(|it| it.value == *v && !it.disabled));
        Self {
            inner: Arc::new(Mutex::new(SegmentedState {
                id: id.into(),
                label: label.into(),
                row: None,
                items,
                value,
                disabled: false,
                policy: AgentPolicy::default(),
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_row(self, row: impl Into<String>) -> Self {
        self.inner.lock().row = Some(row.into());
        self
    }

    #[must_use]
    pub fn with_policy(self, policy: AgentPolicy) -> Self {
        self.inner.lock().policy = policy.normalized();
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
    pub fn value(&self) -> Option<String> {
        self.inner.lock().value.clone()
    }

    #[must_use]
    pub fn items(&self) -> Vec<OptionItem> {
        self.inner.lock().items.clone()
    }

    /// Replaces the segment list in place without re-registering.
    pub fn set_items(&self, items: Vec<OptionItem>) {
        self.inner.lock().items = items;
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    /// Selects an option by value or folded label, rejecting unknown or disabled items.
    pub fn select(&self, target: &str, source: ChangeSource) -> Result<String, SdkError> {
        let (prev, next, binding) = {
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
                return Err(SdkError::InvalidArgument(format!("No item \"{target}\" in {}.", state.label)));
            };
            if item.disabled {
                return Err(SdkError::Disabled(format!("\"{}\" in {} is disabled.", item.label, state.label)));
            }

            let prev = state.value.clone();
            state.value = Some(item.value.clone());
            (prev, item.value, state.binding.clone())
        };

        if prev.as_deref() != Some(next.as_str())
            && let Some(binding) = binding
        {
            binding.emit("value", Value::String(next.clone()), prev.map_or(Value::Null, Value::String), "select", source);
        }
        Ok(next)
    }

    /// Moves selection to the next enabled item, wrapping from the end back to the start.
    pub fn select_next(&self, source: ChangeSource) -> Option<String> {
        self.step_selection(1, "next", source)
    }

    /// Moves selection to the previous enabled item, wrapping from the start back to the end.
    pub fn select_previous(&self, source: ChangeSource) -> Option<String> {
        self.step_selection(-1, "previous", source)
    }

    fn step_selection(&self, delta: isize, reason: &str, source: ChangeSource) -> Option<String> {
        let (prev, next, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return state.value.clone();
            }
            let enabled: Vec<String> = state.items.iter().filter(|item| !item.disabled).map(|item| item.value.clone()).collect();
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
            (prev, chosen, state.binding.clone())
        };

        if prev.as_deref() != Some(next.as_str())
            && let Some(binding) = binding
        {
            binding.emit("value", Value::String(next.clone()), prev.map_or(Value::Null, Value::String), reason, source);
        }
        Some(next)
    }
}

impl ComponentAdapter for SegmentedControl {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("value".to_owned(), state.value.clone().map_or(Value::Null, Value::String));

        ComponentSnapshot {
            kind: ComponentKind::SegmentedControl,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["value".to_owned()],
            items: state.items.clone(),
            closed_set: true,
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
                    .ok_or_else(|| SdkError::InvalidArgument("setValue on segmented-control takes a string value or label.".to_owned()))?;
                let chosen = self.select(target, source)?;
                Ok(Value::String(chosen))
            }
            "next" => Ok(self.select_next(source).map_or(Value::Null, Value::String)),
            "previous" => Ok(self.select_previous(source).map_or(Value::Null, Value::String)),
            other => Err(SdkError::UnsupportedAction(format!("segmented-control does not support {other}."))),
        }
    }
}
