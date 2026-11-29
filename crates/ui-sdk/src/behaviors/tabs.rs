use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::text::fold;
use crate::types::{ChangeSource, ComponentKind, ComponentRef, OptionItem, Orientation};

/// One tab inside [`Tabs`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabItem {
    pub value: String,
    pub label: String,
    pub count: Option<usize>,
    pub disabled: bool,
}

impl TabItem {
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            count: None,
            disabled: false,
        }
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

struct TabsState {
    id: String,
    label: String,
    row: Option<String>,
    items: Vec<TabItem>,
    value: Option<String>,
    orientation: Orientation,
    disabled: bool,
    policy: AgentPolicy,
    binding: Option<RegistryBinding>,
}

/// Tab bar state machine with horizontal/vertical orientation, disabled tabs, and dynamic updates.
#[derive(Clone)]
pub struct Tabs {
    inner: Arc<Mutex<TabsState>>,
}

impl Tabs {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, items: Vec<TabItem>, initial_value: Option<String>) -> Self {
        let value = initial_value
            .filter(|v| items.iter().any(|it| it.value == *v && !it.disabled))
            .or_else(|| items.iter().find(|it| !it.disabled).map(|it| it.value.clone()));
        Self {
            inner: Arc::new(Mutex::new(TabsState {
                id: id.into(),
                label: label.into(),
                row: None,
                items,
                value,
                orientation: Orientation::Horizontal,
                disabled: false,
                policy: AgentPolicy::default(),
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_orientation(self, orientation: Orientation) -> Self {
        self.inner.lock().orientation = orientation;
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
    pub fn value(&self) -> Option<String> {
        self.inner.lock().value.clone()
    }

    #[must_use]
    pub fn orientation(&self) -> Orientation {
        self.inner.lock().orientation
    }

    #[must_use]
    pub fn items(&self) -> Vec<TabItem> {
        self.inner.lock().items.clone()
    }

    /// Replaces the tab list in place without re-registering.
    pub fn set_items(&self, items: Vec<TabItem>) {
        self.inner.lock().items = items;
    }

    /// Updates a single tab's badge count in place.
    pub fn set_count(&self, value: &str, count: Option<usize>) {
        let mut state = self.inner.lock();
        if let Some(tab) = state.items.iter_mut().find(|t| t.value == value) {
            tab.count = count;
        }
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    /// Selects a tab by value or folded label, rejecting unknown or disabled tabs.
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
                return Err(SdkError::InvalidArgument(format!("No tab \"{target}\" in {}.", state.label)));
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

    /// Moves selection to the next enabled tab, wrapping around.
    pub fn select_next(&self, source: ChangeSource) -> Option<String> {
        self.step(1, "next", source)
    }

    /// Moves selection to the previous enabled tab, wrapping around.
    pub fn select_previous(&self, source: ChangeSource) -> Option<String> {
        self.step(-1, "previous", source)
    }

    fn step(&self, delta: isize, reason: &str, source: ChangeSource) -> Option<String> {
        let (prev, next, binding) = {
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

impl ComponentAdapter for Tabs {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("value".to_owned(), state.value.clone().map_or(Value::Null, Value::String));
        map.insert(
            "orientation".to_owned(),
            Value::String(match state.orientation {
                Orientation::Horizontal => "horizontal".to_owned(),
                Orientation::Vertical => "vertical".to_owned(),
            }),
        );

        ComponentSnapshot {
            kind: ComponentKind::Tabs,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["value".to_owned()],
            items: state.items.iter().map(TabItem::to_option_item).collect(),
            closed_set: true,
            disabled: state.disabled,
            actions: vec!["setValue".to_owned(), "select".to_owned(), "next".to_owned(), "previous".to_owned()],
            policy: state.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        match action {
            "setValue" | "select" => {
                let target = args
                    .first()
                    .and_then(Value::as_str)
                    .ok_or_else(|| SdkError::InvalidArgument(format!("{action} on tabs takes a tab value or label.")))?;
                let chosen = self.select(target, source)?;
                Ok(Value::String(chosen))
            }
            "next" => Ok(self.select_next(source).map_or(Value::Null, Value::String)),
            "previous" => Ok(self.select_previous(source).map_or(Value::Null, Value::String)),
            other => Err(SdkError::UnsupportedAction(format!("tabs does not support {other}."))),
        }
    }
}
