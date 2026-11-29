use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::types::{ChangeSource, ComponentKind, ComponentRef};

struct CollapsibleState {
    id: String,
    title: String,
    row: Option<String>,
    open: bool,
    disabled: bool,
    policy: AgentPolicy,
    binding: Option<RegistryBinding>,
}

/// Disclosure / collapsible container supporting auto-reveal when agents target descendants.
#[derive(Clone)]
pub struct Collapsible {
    inner: Arc<Mutex<CollapsibleState>>,
}

impl Collapsible {
    #[must_use]
    pub fn new(id: impl Into<String>, title: impl Into<String>, initial_open: bool) -> Self {
        Self {
            inner: Arc::new(Mutex::new(CollapsibleState {
                id: id.into(),
                title: title.into(),
                row: None,
                open: initial_open,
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
    pub fn title(&self) -> String {
        self.inner.lock().title.clone()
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

    pub fn set_open(&self, open: bool, source: ChangeSource) -> bool {
        let (prev, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return state.open;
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
        open
    }

    pub fn toggle(&self, source: ChangeSource) -> bool {
        let target = !self.is_open();
        self.set_open(target, source)
    }
}

impl ComponentAdapter for Collapsible {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("open".to_owned(), Value::Bool(state.open));

        ComponentSnapshot {
            kind: ComponentKind::Collapsible,
            id: state.id.clone(),
            label: Some(state.title.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["open".to_owned()],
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
                Ok(Value::Bool(self.set_open(open, source)))
            }
            "toggle" => Ok(Value::Bool(self.toggle(source))),
            other => Err(SdkError::UnsupportedAction(format!("collapsible does not support {other}."))),
        }
    }
}
