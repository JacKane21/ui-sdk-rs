use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::types::{ChangeSource, ComponentKind, ComponentRef};

/// Lifecycle state of an asynchronous user or agent action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkState {
    Idle,
    Pending,
    Failed(String),
}

type TriggerFn = Arc<dyn Fn(ChangeSource) -> Result<Value, SdkError> + Send + Sync>;

struct WorkActionInner {
    id: String,
    label: String,
    row: Option<String>,
    state: WorkState,
    disabled: bool,
    policy: AgentPolicy,
    on_press: Option<TriggerFn>,
    on_start: Option<TriggerFn>,
    binding: Option<RegistryBinding>,
}

/// Async action state machine (`Idle | Pending | Failed(String)`) preventing double-trigger while pending.
#[derive(Clone)]
pub struct WorkAction {
    inner: Arc<Mutex<WorkActionInner>>,
}

impl WorkAction {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(WorkActionInner {
                id: id.into(),
                label: label.into(),
                row: None,
                state: WorkState::Idle,
                disabled: false,
                policy: AgentPolicy::default(),
                on_press: None,
                on_start: None,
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

    /// Sets a synchronous callback executed when pressed via the agent bridge.
    #[must_use]
    pub fn on_press<F>(self, handler: F) -> Self
    where
        F: Fn(ChangeSource) -> Result<Value, SdkError> + Send + Sync + 'static,
    {
        self.inner.lock().on_press = Some(Arc::new(handler));
        self
    }

    /// Sets a starter callback executed when pressed via the agent bridge that leaves the action
    /// `Pending` until asynchronous work calls [`WorkAction::succeed`] or [`WorkAction::fail`].
    #[must_use]
    pub fn on_start<F>(self, handler: F) -> Self
    where
        F: Fn(ChangeSource) -> Result<Value, SdkError> + Send + Sync + 'static,
    {
        self.inner.lock().on_start = Some(Arc::new(handler));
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
    pub fn state(&self) -> WorkState {
        self.inner.lock().state.clone()
    }

    #[must_use]
    pub fn is_pending(&self) -> bool {
        matches!(self.inner.lock().state, WorkState::Pending)
    }

    #[must_use]
    pub fn error(&self) -> Option<String> {
        match &self.inner.lock().state {
            WorkState::Failed(msg) => Some(msg.clone()),
            WorkState::Idle | WorkState::Pending => None,
        }
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    /// Attempts to transition `Idle | Failed -> Pending`.
    ///
    /// Returns `false` if already `Pending` or `disabled`, preventing double-triggers.
    pub fn try_start(&self, source: ChangeSource) -> bool {
        let (started, prev_pending, binding) = {
            let mut inner = self.inner.lock();
            if inner.disabled || matches!(inner.state, WorkState::Pending) {
                return false;
            }
            inner.state = WorkState::Pending;
            (true, false, inner.binding.clone())
        };
        if started && let Some(binding) = binding {
            binding.emit("pending", Value::Bool(true), Value::Bool(prev_pending), "start", source);
        }
        started
    }

    /// Marks the pending action as completed cleanly (`Pending -> Idle`).
    pub fn succeed(&self, source: ChangeSource) {
        let (was_pending, binding) = {
            let mut inner = self.inner.lock();
            let was_pending = matches!(inner.state, WorkState::Pending);
            inner.state = WorkState::Idle;
            (was_pending, inner.binding.clone())
        };
        if was_pending && let Some(binding) = binding {
            binding.emit("pending", Value::Bool(false), Value::Bool(true), "complete", source);
        }
    }

    /// Marks the action as failed (`Pending | Idle -> Failed(message)`).
    pub fn fail(&self, message: impl Into<String>, source: ChangeSource) {
        let msg = message.into();
        let (was_pending, binding) = {
            let mut inner = self.inner.lock();
            let was_pending = matches!(inner.state, WorkState::Pending);
            inner.state = WorkState::Failed(msg.clone());
            (was_pending, inner.binding.clone())
        };
        if let Some(binding) = binding {
            if was_pending {
                binding.emit("pending", Value::Bool(false), Value::Bool(true), "fail", source);
            }
            binding.emit("error", Value::String(msg), Value::Null, "fail", source);
        }
    }

    /// Resets a failed action back to `Idle` (does not interrupt a `Pending` action).
    pub fn reset(&self) -> bool {
        let mut inner = self.inner.lock();
        if matches!(inner.state, WorkState::Pending) {
            return false;
        }
        inner.state = WorkState::Idle;
        true
    }

    /// Executes an async task while enforcing single-flight (`Pending`) protection.
    pub async fn run<T, E, Fut>(&self, source: ChangeSource, work: impl FnOnce() -> Fut) -> Result<T, SdkError>
    where
        E: std::fmt::Display,
        Fut: Future<Output = Result<T, E>>,
    {
        if !self.try_start(source) {
            return Err(SdkError::Disabled(format!("{} is already running or disabled.", self.inner.lock().label)));
        }
        match work().await {
            Ok(val) => {
                self.succeed(source);
                Ok(val)
            }
            Err(err) => {
                let message = err.to_string();
                self.fail(message.clone(), source);
                Err(SdkError::ActionFailed(message))
            }
        }
    }
}

impl ComponentAdapter for WorkAction {
    fn inspect(&self) -> ComponentSnapshot {
        let inner = self.inner.lock();
        let pending = matches!(inner.state, WorkState::Pending);
        let error = match &inner.state {
            WorkState::Failed(msg) => Some(msg.clone()),
            WorkState::Idle | WorkState::Pending => None,
        };
        let mut state = BTreeMap::new();
        if pending {
            state.insert("pending".to_owned(), Value::Bool(true));
        }

        ComponentSnapshot {
            kind: ComponentKind::Button,
            id: inner.id.clone(),
            label: Some(inner.label.clone()),
            row: inner.row.clone(),
            state,
            state_keys: vec!["pending".to_owned()],
            is_own_button: true,
            pending,
            error,
            disabled: inner.disabled || pending,
            actions: vec!["press".to_owned()],
            policy: inner.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, _args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        if action != "press" {
            return Err(SdkError::UnsupportedAction(format!("button does not support {action}.")));
        }
        let (label, on_start, on_press) = {
            let inner = self.inner.lock();
            if inner.disabled || matches!(inner.state, WorkState::Pending) {
                return Err(SdkError::Disabled(format!("{} is disabled or already running.", inner.label)));
            }
            (inner.label.clone(), inner.on_start.clone(), inner.on_press.clone())
        };

        if let Some(starter) = on_start {
            if !self.try_start(source) {
                return Err(SdkError::Disabled(format!("{label} is already running.")));
            }
            match starter(source) {
                Ok(val) => Ok(val),
                Err(err) => {
                    self.fail(err.to_string(), source);
                    Err(err)
                }
            }
        } else if let Some(handler) = on_press {
            if !self.try_start(source) {
                return Err(SdkError::Disabled(format!("{label} is already running.")));
            }
            match handler(source) {
                Ok(val) => {
                    self.succeed(source);
                    Ok(val)
                }
                Err(err) => {
                    self.fail(err.to_string(), source);
                    Err(err)
                }
            }
        } else {
            if !self.try_start(source) {
                return Err(SdkError::Disabled(format!("{label} is already running.")));
            }
            Ok(Value::String(format!("Pressed \"{label}\"")))
        }
    }
}
