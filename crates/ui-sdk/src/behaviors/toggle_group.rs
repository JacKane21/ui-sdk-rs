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

/// One selectable chip/tile/pill inside a [`ToggleGroup`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToggleOption {
    pub value: String,
    pub label: String,
    pub detail: Option<String>,
    pub hint: Option<String>,
    pub count: Option<usize>,
    pub disabled: bool,
}

impl ToggleOption {
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            detail: None,
            hint: None,
            count: None,
            disabled: false,
        }
    }

    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    #[must_use]
    pub const fn with_count(mut self, count: usize) -> Self {
        self.count = Some(count);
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

struct ToggleGroupState {
    id: String,
    label: String,
    row: Option<String>,
    items: Vec<ToggleOption>,
    values: Vec<String>,
    multiple: bool,
    disabled: bool,
    policy: AgentPolicy,
    binding: Option<RegistryBinding>,
}

/// Single-select or multi-select chip/tile/pill toggle group state machine.
#[derive(Clone)]
pub struct ToggleGroup {
    inner: Arc<Mutex<ToggleGroupState>>,
}

impl ToggleGroup {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, items: Vec<ToggleOption>, multiple: bool) -> Self {
        Self {
            inner: Arc::new(Mutex::new(ToggleGroupState {
                id: id.into(),
                label: label.into(),
                row: None,
                items,
                values: Vec::new(),
                multiple,
                disabled: false,
                policy: AgentPolicy::default(),
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_values(self, values: Vec<String>) -> Self {
        {
            let mut state = self.inner.lock();
            let mut filtered = Vec::new();
            for raw in values {
                if let Some(item) = state.items.iter().find(|it| it.value == raw && !it.disabled)
                    && !filtered.contains(&item.value)
                {
                    filtered.push(item.value.clone());
                    if !state.multiple {
                        break;
                    }
                }
            }
            state.values = filtered;
        }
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
    pub fn is_multiple(&self) -> bool {
        self.inner.lock().multiple
    }

    #[must_use]
    pub fn is_disabled(&self) -> bool {
        self.inner.lock().disabled
    }

    #[must_use]
    pub fn values(&self) -> Vec<String> {
        self.inner.lock().values.clone()
    }

    #[must_use]
    pub fn is_selected(&self, value: &str) -> bool {
        self.inner.lock().values.iter().any(|v| v == value)
    }

    #[must_use]
    pub fn items(&self) -> Vec<ToggleOption> {
        self.inner.lock().items.clone()
    }

    /// Replaces the toggle options in place without re-registering.
    pub fn set_items(&self, items: Vec<ToggleOption>) {
        self.inner.lock().items = items;
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    /// Toggles a single option by value or folded label.
    pub fn toggle(&self, target: &str, source: ChangeSource) -> Result<Vec<String>, SdkError> {
        let (prev, next, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return Err(SdkError::Disabled(format!("{} is disabled.", state.label)));
            }
            let chosen = resolve_option(&state, target)?;
            let prev = state.values.clone();
            if let Some(pos) = state.values.iter().position(|v| v == &chosen) {
                state.values.remove(pos);
            } else if state.multiple {
                state.values.push(chosen);
            } else {
                state.values = vec![chosen];
            }
            (prev, state.values.clone(), state.binding.clone())
        };

        if prev != next
            && let Some(binding) = binding
        {
            binding.emit("value", strings_to_json(&next), strings_to_json(&prev), "toggle", source);
        }
        Ok(next)
    }

    /// Replaces the selected values (each matched by value or folded label).
    pub fn set_values(&self, targets: &[String], source: ChangeSource) -> Result<Vec<String>, SdkError> {
        let (prev, next, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return Err(SdkError::Disabled(format!("{} is disabled.", state.label)));
            }
            if !state.multiple && targets.len() > 1 {
                return Err(SdkError::InvalidArgument(format!("{} allows selecting at most one option.", state.label)));
            }
            let mut resolved = Vec::with_capacity(targets.len());
            for raw in targets {
                let chosen = resolve_option(&state, raw)?;
                if !resolved.contains(&chosen) {
                    resolved.push(chosen);
                }
            }
            let prev = std::mem::replace(&mut state.values, resolved.clone());
            (prev, resolved, state.binding.clone())
        };

        if prev != next
            && let Some(binding) = binding
        {
            binding.emit("value", strings_to_json(&next), strings_to_json(&prev), "set-value", source);
        }
        Ok(next)
    }

    /// Clears all selected options.
    pub fn clear(&self, source: ChangeSource) -> Vec<String> {
        let (prev, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return state.values.clone();
            }
            let prev = std::mem::take(&mut state.values);
            (prev, state.binding.clone())
        };
        if !prev.is_empty()
            && let Some(binding) = binding
        {
            binding.emit("value", Value::Array(Vec::new()), strings_to_json(&prev), "clear", source);
        }
        Vec::new()
    }
}

fn resolve_option(state: &ToggleGroupState, target: &str) -> Result<String, SdkError> {
    let needle = fold(target);
    let matched = state
        .items
        .iter()
        .find(|item| item.value == target)
        .or_else(|| state.items.iter().find(|item| fold(&item.label) == needle));

    let Some(item) = matched else {
        return Err(SdkError::InvalidArgument(format!("No option \"{target}\" in {}.", state.label)));
    };
    if item.disabled {
        return Err(SdkError::Disabled(format!("\"{}\" in {} is disabled.", item.label, state.label)));
    }
    Ok(item.value.clone())
}

fn strings_to_json(values: &[String]) -> Value {
    Value::Array(values.iter().cloned().map(Value::String).collect())
}

impl ComponentAdapter for ToggleGroup {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("value".to_owned(), strings_to_json(&state.values));
        if state.multiple {
            map.insert("multiple".to_owned(), Value::Bool(true));
        }

        ComponentSnapshot {
            kind: ComponentKind::ToggleGroup,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["value".to_owned()],
            items: state.items.iter().map(ToggleOption::to_option_item).collect(),
            closed_set: true,
            disabled: state.disabled,
            actions: vec!["setValue".to_owned(), "toggle".to_owned(), "clear".to_owned()],
            policy: state.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        match action {
            "setValue" => match args.first() {
                None | Some(Value::Null) => {
                    let cleared = self.clear(source);
                    Ok(strings_to_json(&cleared))
                }
                Some(Value::String(single)) => {
                    let next = self.set_values(std::slice::from_ref(single), source)?;
                    Ok(strings_to_json(&next))
                }
                Some(Value::Array(arr)) => {
                    let mut targets = Vec::with_capacity(arr.len());
                    for elem in arr {
                        let Some(s) = elem.as_str() else {
                            return Err(SdkError::InvalidArgument("setValue array elements must be strings.".to_owned()));
                        };
                        targets.push(s.to_owned());
                    }
                    let next = self.set_values(&targets, source)?;
                    Ok(strings_to_json(&next))
                }
                Some(other) => Err(SdkError::InvalidArgument(format!("setValue on toggle-group takes a string, array of strings, or null, not {other}."))),
            },
            "toggle" => {
                let target = args
                    .first()
                    .and_then(Value::as_str)
                    .ok_or_else(|| SdkError::InvalidArgument("toggle on toggle-group takes an option value or label.".to_owned()))?;
                let next = self.toggle(target, source)?;
                Ok(strings_to_json(&next))
            }
            "clear" => {
                let cleared = self.clear(source);
                Ok(strings_to_json(&cleared))
            }
            other => Err(SdkError::UnsupportedAction(format!("toggle-group does not support {other}."))),
        }
    }
}
