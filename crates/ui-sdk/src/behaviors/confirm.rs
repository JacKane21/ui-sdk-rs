use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ButtonDescriptor, ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry, next_modal_layer};
use crate::text::fold;
use crate::types::{ChangeSource, ComponentKind, ComponentRef};

/// Confirmation prompt queued inside [`ConfirmController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmRequest {
    pub title: String,
    pub description: Option<String>,
    pub confirm_label: String,
    pub cancel_label: String,
    /// Optional human-confirmation policy attached to the confirm action.
    pub confirm: Option<String>,
}

impl ConfirmRequest {
    #[must_use]
    pub fn new(title: impl Into<String>, confirm_label: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            description: None,
            confirm_label: confirm_label.into(),
            cancel_label: "Cancel".to_owned(),
            confirm: None,
        }
    }

    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub fn with_cancel_label(mut self, cancel_label: impl Into<String>) -> Self {
        self.cancel_label = cancel_label.into();
        self
    }

    #[must_use]
    pub fn with_confirm_policy(mut self, confirm: impl Into<String>) -> Self {
        self.confirm = Some(confirm.into());
        self
    }
}

struct QueuedConfirm {
    id: u64,
    layer: u64,
    request: ConfirmRequest,
    responder: Option<oneshot::Sender<bool>>,
}

struct ConfirmState {
    id: String,
    label: Option<String>,
    policy: AgentPolicy,
    next_id: u64,
    queue: VecDeque<QueuedConfirm>,
    binding: Option<RegistryBinding>,
}

/// Queued confirmation dialog controller integrating directly with [`Registry`].
#[derive(Clone)]
pub struct ConfirmController {
    inner: Arc<Mutex<ConfirmState>>,
}

impl Default for ConfirmController {
    fn default() -> Self {
        Self::new("confirm")
    }
}

impl ConfirmController {
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(ConfirmState {
                id: id.into(),
                label: None,
                policy: AgentPolicy::default(),
                next_id: 0,
                queue: VecDeque::new(),
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_label(self, label: impl Into<String>) -> Self {
        self.inner.lock().label = Some(label.into());
        self
    }

    #[must_use]
    pub fn with_policy(self, policy: AgentPolicy) -> Self {
        self.inner.lock().policy = policy.normalized();
        self
    }

    /// Registers this controller as an `alert-dialog` in `registry`.
    #[must_use]
    pub fn register(&self, registry: &Registry) -> ComponentHandle {
        let handle = registry.register(Arc::new(self.clone()));
        self.inner.lock().binding = Some(RegistryBinding {
            registry: registry.clone(),
            r#ref: handle.r#ref().clone(),
        });
        handle
    }

    /// Registers this controller under `parent` in `registry`.
    #[must_use]
    pub fn register_child(&self, registry: &Registry, parent: &ComponentRef) -> ComponentHandle {
        let handle = registry.register_child(parent, Arc::new(self.clone()));
        self.inner.lock().binding = Some(RegistryBinding {
            registry: registry.clone(),
            r#ref: handle.r#ref().clone(),
        });
        handle
    }

    /// Enqueues a confirmation request and returns a oneshot receiver resolving to `true` (accepted) or `false` (cancelled).
    pub fn ask(&self, request: ConfirmRequest) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        let (was_open, binding) = {
            let mut state = self.inner.lock();
            let was_open = !state.queue.is_empty();
            state.next_id = state.next_id.saturating_add(1);
            let id = state.next_id;
            state.queue.push_back(QueuedConfirm {
                id,
                layer: next_modal_layer(),
                request,
                responder: Some(tx),
            });
            (was_open, state.binding.clone())
        };
        if !was_open && let Some(binding) = binding {
            binding.emit("open", Value::Bool(true), Value::Bool(false), "ask", ChangeSource::Programmatic);
        }
        rx
    }

    /// Returns the currently active confirmation request, if any.
    #[must_use]
    pub fn current(&self) -> Option<ConfirmRequest> {
        self.inner.lock().queue.front().map(|item| item.request.clone())
    }

    /// Returns the monotonic request ID of the currently active confirmation request, if any.
    #[must_use]
    pub fn current_id(&self) -> Option<u64> {
        self.inner.lock().queue.front().map(|item| item.id)
    }

    /// Number of queued confirmation requests (including the active one).
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.inner.lock().queue.len()
    }

    /// Accepts the active confirmation request. Returns `true` if a request was active.
    pub fn accept(&self) -> bool {
        self.resolve_current(true, "accept", ChangeSource::Mouse)
    }

    /// Accepts the active confirmation request with an explicit [`ChangeSource`].
    pub fn accept_with_source(&self, source: ChangeSource) -> bool {
        self.resolve_current(true, "accept", source)
    }

    /// Cancels the active confirmation request. Returns `true` if a request was active.
    pub fn cancel(&self) -> bool {
        self.resolve_current(false, "cancel", ChangeSource::Mouse)
    }

    /// Cancels the active confirmation request with an explicit [`ChangeSource`].
    pub fn cancel_with_source(&self, source: ChangeSource) -> bool {
        self.resolve_current(false, "cancel", source)
    }

    fn resolve_current(&self, accepted: bool, reason: &str, source: ChangeSource) -> bool {
        let (popped, now_open, binding) = {
            let mut state = self.inner.lock();
            let popped = state.queue.pop_front();
            let now_open = !state.queue.is_empty();
            (popped, now_open, state.binding.clone())
        };

        let Some(mut item) = popped else {
            return false;
        };
        if let Some(tx) = item.responder.take() {
            let _ = tx.send(accepted);
        }
        if !now_open && let Some(binding) = binding {
            binding.emit("open", Value::Bool(false), Value::Bool(true), reason, source);
        }
        true
    }
}

impl ComponentAdapter for ConfirmController {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let front = state.queue.front();
        let active = front.map(|q| &q.request);
        let revision = front.map(|q| q.id);
        let is_open = active.is_some();

        let mut map = BTreeMap::new();
        map.insert("open".to_owned(), Value::Bool(is_open));

        let mut text = Vec::new();
        let mut buttons = Vec::new();
        let label = active.map(|req| req.title.clone()).or_else(|| state.label.clone());

        if let Some(req) = active {
            text.push(req.title.clone());
            if let Some(desc) = &req.description {
                text.push(desc.clone());
            }
            buttons.push(ButtonDescriptor::new(req.cancel_label.clone()));
            let mut confirm_btn = ButtonDescriptor::new(req.confirm_label.clone());
            if let Some(confirm_text) = &req.confirm {
                confirm_btn = confirm_btn.with_policy(AgentPolicy::new().with_confirm(confirm_text));
            }
            buttons.push(confirm_btn);
        }

        let actions = if is_open { vec!["setOpen".to_owned(), "press".to_owned()] } else { Vec::new() };

        ComponentSnapshot {
            kind: ComponentKind::AlertDialog,
            id: state.id.clone(),
            label,
            state: map,
            state_keys: vec!["open".to_owned()],
            text,
            buttons,
            visible: is_open,
            actions,
            policy: state.policy.clone(),
            revision,
            modal_layer: front.map(|q| q.layer),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        match action {
            "press" => {
                let button = args
                    .first()
                    .and_then(Value::as_str)
                    .ok_or_else(|| SdkError::InvalidArgument("press requires a button label".to_owned()))?;
                let active = self.current().ok_or_else(|| SdkError::Disabled("No active confirmation dialog.".to_owned()))?;
                let needle = fold(button);
                if fold(&active.confirm_label) == needle {
                    self.resolve_current(true, "confirm-press", source);
                    Ok(Value::String(format!("Pressed \"{}\"", active.confirm_label)))
                } else if fold(&active.cancel_label) == needle {
                    self.resolve_current(false, "cancel-press", source);
                    Ok(Value::String(format!("Pressed \"{}\"", active.cancel_label)))
                } else {
                    Err(SdkError::NotFound(format!("No button \"{button}\" in confirmation dialog.")))
                }
            }
            "setOpen" => {
                let open = args
                    .first()
                    .and_then(Value::as_bool)
                    .ok_or_else(|| SdkError::InvalidArgument("setOpen takes true or false.".to_owned()))?;
                if open {
                    return Err(SdkError::InvalidArgument("Cannot open a confirmation dialog without a request.".to_owned()));
                }
                self.resolve_current(false, "close", source);
                Ok(Value::Bool(true))
            }
            other => Err(SdkError::UnsupportedAction(format!("alert-dialog does not support {other}."))),
        }
    }
}
