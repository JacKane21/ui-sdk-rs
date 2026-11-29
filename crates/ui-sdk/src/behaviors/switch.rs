use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::types::{ChangeSource, ComponentKind, ComponentRef};

type SwitchChangeHandler = Arc<dyn Fn(bool, ChangeSource) + Send + Sync>;

struct SwitchState {
    id: String,
    label: String,
    words: Option<Option<String>>,
    description: Option<String>,
    row: Option<String>,
    checked: bool,
    disabled: bool,
    policy: AgentPolicy,
    on_change: Option<SwitchChangeHandler>,
    binding: Option<RegistryBinding>,
}

/// Boolean toggle switch state machine (`checked` / `setChecked` / `toggle`).
#[derive(Clone)]
pub struct Switch {
    inner: Arc<Mutex<SwitchState>>,
}

impl Switch {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, initial_checked: bool) -> Self {
        Self {
            inner: Arc::new(Mutex::new(SwitchState {
                id: id.into(),
                label: label.into(),
                words: None,
                description: None,
                row: None,
                checked: initial_checked,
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

    /// Optional visible text override beside the switch (`Some(None)` hides visible text while keeping `label`).
    #[must_use]
    pub fn with_words(self, words: Option<String>) -> Self {
        self.inner.lock().words = Some(words);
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
        F: Fn(bool, ChangeSource) + Send + Sync + 'static,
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

    /// Returns the display words if explicitly overridden (`None` = use `label`, `Some(None)` = hide visible text).
    #[must_use]
    pub fn words(&self) -> Option<Option<String>> {
        self.inner.lock().words.clone()
    }

    #[must_use]
    pub fn checked(&self) -> bool {
        self.inner.lock().checked
    }

    #[must_use]
    pub fn is_disabled(&self) -> bool {
        self.inner.lock().disabled
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    pub fn set_checked(&self, checked: bool, source: ChangeSource) -> bool {
        let (prev, handler, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return state.checked;
            }
            let prev = state.checked;
            state.checked = checked;
            (prev, state.on_change.clone(), state.binding.clone())
        };
        if prev != checked {
            if let Some(handler) = handler {
                handler(checked, source);
            }
            if let Some(binding) = binding {
                binding.emit("checked", Value::Bool(checked), Value::Bool(prev), "set-checked", source);
            }
        }
        checked
    }

    pub fn toggle(&self, source: ChangeSource) -> bool {
        let target = !self.checked();
        self.set_checked(target, source)
    }
}

impl ComponentAdapter for Switch {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("checked".to_owned(), Value::Bool(state.checked));

        ComponentSnapshot {
            kind: ComponentKind::Switch,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["checked".to_owned()],
            disabled: state.disabled,
            actions: vec!["setChecked".to_owned(), "toggle".to_owned()],
            policy: state.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        match action {
            "setChecked" => {
                let checked = args
                    .first()
                    .and_then(Value::as_bool)
                    .ok_or_else(|| SdkError::InvalidArgument("setChecked takes true or false.".to_owned()))?;
                Ok(Value::Bool(self.set_checked(checked, source)))
            }
            "toggle" => Ok(Value::Bool(self.toggle(source))),
            other => Err(SdkError::UnsupportedAction(format!("switch does not support {other}."))),
        }
    }
}
