use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ButtonDescriptor, ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::text::fold;
use crate::types::{ChangeSource, ComponentKind, ComponentRef, OptionItem};

type MenuActionHandler = Arc<dyn Fn(&str, ChangeSource) -> Result<Value, SdkError> + Send + Sync>;

/// One action item inside a [`Menu`], supporting per-item `disabled`, `danger`, and [`AgentPolicy`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuActionItem {
    pub value: String,
    pub label: String,
    pub description: Option<String>,
    pub disabled: bool,
    pub danger: bool,
    pub policy: AgentPolicy,
}

impl MenuActionItem {
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            description: None,
            disabled: false,
            danger: false,
            policy: AgentPolicy::default(),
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
    pub const fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    #[must_use]
    pub fn with_policy(mut self, policy: AgentPolicy) -> Self {
        self.policy = policy.normalized();
        self
    }

    #[must_use]
    pub fn to_button_descriptor(&self) -> ButtonDescriptor {
        ButtonDescriptor::new(self.label.clone()).disabled(self.disabled).with_policy(self.policy.clone())
    }

    #[must_use]
    pub fn to_option_item(&self) -> OptionItem {
        OptionItem::new(self.value.clone(), self.label.clone()).disabled(self.disabled)
    }
}

struct MenuState {
    id: String,
    label: String,
    heading: Option<String>,
    row: Option<String>,
    items: Vec<MenuActionItem>,
    open: bool,
    disabled: bool,
    policy: AgentPolicy,
    on_action: Option<MenuActionHandler>,
    binding: Option<RegistryBinding>,
}

/// Trigger + popup action menu state machine (`MoreMenu`) with per-item `disabled` and `confirm` policy.
#[derive(Clone)]
pub struct Menu {
    inner: Arc<Mutex<MenuState>>,
}

impl Menu {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, items: Vec<MenuActionItem>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(MenuState {
                id: id.into(),
                label: label.into(),
                heading: None,
                row: None,
                items,
                open: false,
                disabled: false,
                policy: AgentPolicy::default(),
                on_action: None,
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_heading(self, heading: impl Into<String>) -> Self {
        self.inner.lock().heading = Some(heading.into());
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
    pub fn on_action<F>(self, handler: F) -> Self
    where
        F: Fn(&str, ChangeSource) -> Result<Value, SdkError> + Send + Sync + 'static,
    {
        self.inner.lock().on_action = Some(Arc::new(handler));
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
    pub fn heading(&self) -> Option<String> {
        self.inner.lock().heading.clone()
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.inner.lock().open
    }

    #[must_use]
    pub fn is_disabled(&self) -> bool {
        self.inner.lock().disabled
    }

    #[must_use]
    pub fn items(&self) -> Vec<MenuActionItem> {
        self.inner.lock().items.clone()
    }

    /// Replaces menu items in place without re-registering.
    pub fn set_items(&self, items: Vec<MenuActionItem>) {
        self.inner.lock().items = items;
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    pub fn set_open(&self, open: bool, source: ChangeSource) {
        let (prev, binding) = {
            let mut state = self.inner.lock();
            if open && state.disabled {
                return;
            }
            let prev = state.open;
            state.open = open;
            (prev, state.binding.clone())
        };
        if prev != open
            && let Some(binding) = binding
        {
            binding.emit("open", Value::Bool(open), Value::Bool(prev), if open { "open" } else { "close" }, source);
        }
    }

    pub fn toggle(&self, source: ChangeSource) {
        let next = !self.is_open();
        self.set_open(next, source);
    }

    /// Triggers a menu item by value or folded label, closing the menu after execution.
    pub fn trigger_item(&self, target: &str, source: ChangeSource) -> Result<Value, SdkError> {
        let (item, was_open, handler, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return Err(SdkError::Disabled(format!("{} is disabled.", state.label)));
            }
            let needle = fold(target);
            let matched = state
                .items
                .iter()
                .find(|it| it.value == target)
                .or_else(|| state.items.iter().find(|it| fold(&it.label) == needle))
                .cloned();

            let Some(item) = matched else {
                return Err(SdkError::NotFound(format!("No menu item \"{target}\" in {}.", state.label)));
            };
            if item.disabled {
                return Err(SdkError::Disabled(format!("\"{}\" in {} is disabled.", item.label, state.label)));
            }

            let was_open = state.open;
            state.open = false;
            (item, was_open, state.on_action.clone(), state.binding.clone())
        };

        let result = if let Some(handler) = handler {
            handler(&item.value, source)?
        } else {
            Value::String(format!("Pressed \"{}\"", item.label))
        };

        if let Some(binding) = binding {
            if was_open {
                binding.emit("open", Value::Bool(false), Value::Bool(true), "action", source);
            }
            binding.emit("action", Value::String(item.value), Value::Null, "action", source);
        }

        Ok(result)
    }
}

impl ComponentAdapter for Menu {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("open".to_owned(), Value::Bool(state.open));

        let buttons: Vec<ButtonDescriptor> = state.items.iter().map(MenuActionItem::to_button_descriptor).collect();
        let items: Vec<OptionItem> = state.items.iter().map(MenuActionItem::to_option_item).collect();
        let mut text = Vec::new();
        if let Some(heading) = &state.heading {
            text.push(heading.clone());
        }

        ComponentSnapshot {
            kind: ComponentKind::Menu,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["open".to_owned()],
            items,
            text,
            buttons,
            disabled: state.disabled,
            actions: vec!["setOpen".to_owned(), "press".to_owned()],
            policy: state.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        match action {
            "setOpen" => {
                let open = args
                    .first()
                    .and_then(Value::as_bool)
                    .ok_or_else(|| SdkError::InvalidArgument("setOpen takes true or false.".to_owned()))?;
                self.set_open(open, source);
                Ok(Value::Bool(self.is_open()))
            }
            "press" => {
                let target = args
                    .first()
                    .and_then(Value::as_str)
                    .ok_or_else(|| SdkError::InvalidArgument("press on menu requires an item label.".to_owned()))?;
                self.trigger_item(target, source)
            }
            other => Err(SdkError::UnsupportedAction(format!("menu does not support {other}."))),
        }
    }
}
