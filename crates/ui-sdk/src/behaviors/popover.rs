use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::types::{ChangeSource, ComponentKind, ComponentRef};

struct PopoverState {
    id: String,
    label: String,
    title: Option<String>,
    description: Option<String>,
    row: Option<String>,
    open: bool,
    disabled: bool,
    policy: AgentPolicy,
    binding: Option<RegistryBinding>,
}

/// Anchored open/close overlay state machine (`Popover`).
#[derive(Clone)]
pub struct Popover {
    inner: Arc<Mutex<PopoverState>>,
}

impl Popover {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(PopoverState {
                id: id.into(),
                label: label.into(),
                title: None,
                description: None,
                row: None,
                open: false,
                disabled: false,
                policy: AgentPolicy::default(),
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_title(self, title: impl Into<String>) -> Self {
        self.inner.lock().title = Some(title.into());
        self
    }

    #[must_use]
    pub fn with_description(self, description: impl Into<String>) -> Self {
        self.inner.lock().description = Some(description.into());
        self
    }

    #[must_use]
    pub fn with_open(self, open: bool) -> Self {
        self.inner.lock().open = open;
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
    pub fn title(&self) -> Option<String> {
        self.inner.lock().title.clone()
    }

    #[must_use]
    pub fn description(&self) -> Option<String> {
        self.inner.lock().description.clone()
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.inner.lock().open
    }

    #[must_use]
    pub fn is_disabled(&self) -> bool {
        self.inner.lock().disabled
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    pub fn open(&self, source: ChangeSource) {
        self.set_open(true, source);
    }

    pub fn close(&self, source: ChangeSource) {
        self.set_open(false, source);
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
}

impl ComponentAdapter for Popover {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("open".to_owned(), Value::Bool(state.open));

        let mut text = Vec::new();
        if state.open {
            if let Some(title) = &state.title {
                text.push(title.clone());
            }
            if let Some(desc) = &state.description {
                text.push(desc.clone());
            }
        }

        ComponentSnapshot {
            kind: ComponentKind::Popover,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["open".to_owned()],
            text,
            disabled: state.disabled,
            reveals: true,
            actions: vec!["setOpen".to_owned(), "toggle".to_owned()],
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
            "toggle" => {
                self.toggle(source);
                Ok(Value::Bool(self.is_open()))
            }
            other => Err(SdkError::UnsupportedAction(format!("popover does not support {other}."))),
        }
    }
}
