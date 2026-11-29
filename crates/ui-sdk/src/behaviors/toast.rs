use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ButtonDescriptor, ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::text::fold;
use crate::types::{ChangeSource, ComponentKind, ComponentRef};

/// Visual tone for a [`ToastMessage`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToastTone {
    #[default]
    Neutral,
    Success,
    Warning,
    Danger,
}

/// One notification entry inside a [`ToastQueue`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastMessage {
    pub id: u64,
    pub title: String,
    pub description: Option<String>,
    pub tone: ToastTone,
}

impl ToastMessage {
    #[must_use]
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            id: 0,
            title: title.into(),
            description: None,
            tone: ToastTone::Neutral,
        }
    }

    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    #[must_use]
    pub const fn with_tone(mut self, tone: ToastTone) -> Self {
        self.tone = tone;
        self
    }
}

struct ToastQueueState {
    id: String,
    label: String,
    max_visible: usize,
    next_id: u64,
    items: VecDeque<ToastMessage>,
    policy: AgentPolicy,
    binding: Option<RegistryBinding>,
}

/// Status notification queue (`Toast`) exposing active notifications and dismiss controls to agents.
#[derive(Clone)]
pub struct ToastQueue {
    inner: Arc<Mutex<ToastQueueState>>,
}

impl Default for ToastQueue {
    fn default() -> Self {
        Self::new("toasts", "Notifications")
    }
}

impl ToastQueue {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(ToastQueueState {
                id: id.into(),
                label: label.into(),
                max_visible: 5,
                next_id: 0,
                items: VecDeque::new(),
                policy: AgentPolicy::default(),
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_max_visible(self, max_visible: usize) -> Self {
        self.inner.lock().max_visible = max_visible.max(1);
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
    pub fn items(&self) -> Vec<ToastMessage> {
        self.inner.lock().items.iter().cloned().collect()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.lock().items.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.lock().items.is_empty()
    }

    /// Pushes a new notification onto the queue and returns its assigned ID.
    pub fn push(&self, mut message: ToastMessage) -> u64 {
        let (id, prev_len, next_len, binding) = {
            let mut state = self.inner.lock();
            let prev_len = state.items.len();
            state.next_id = state.next_id.saturating_add(1);
            let id = state.next_id;
            message.id = id;
            state.items.push_back(message);
            while state.items.len() > state.max_visible {
                state.items.pop_front();
            }
            (id, prev_len, state.items.len(), state.binding.clone())
        };
        if let Some(binding) = binding {
            binding.emit("count", Value::from(next_len), Value::from(prev_len), "push", ChangeSource::Programmatic);
        }
        id
    }

    /// Dismisses a single notification by ID. Returns `true` if removed.
    pub fn dismiss(&self, id: u64, source: ChangeSource) -> bool {
        let (removed, prev_len, next_len, binding) = {
            let mut state = self.inner.lock();
            let prev_len = state.items.len();
            let before = state.items.len();
            state.items.retain(|m| m.id != id);
            let removed = state.items.len() < before;
            (removed, prev_len, state.items.len(), state.binding.clone())
        };
        if removed && let Some(binding) = binding {
            binding.emit("count", Value::from(next_len), Value::from(prev_len), "dismiss", source);
        }
        removed
    }

    /// Dismisses the newest notification (or all if empty returns false).
    pub fn dismiss_latest(&self, source: ChangeSource) -> bool {
        let latest = self.inner.lock().items.back().map(|m| m.id);
        match latest {
            Some(id) => self.dismiss(id, source),
            None => false,
        }
    }

    /// Dismisses every active notification.
    pub fn dismiss_all(&self, source: ChangeSource) {
        let (prev_len, binding) = {
            let mut state = self.inner.lock();
            let prev_len = state.items.len();
            state.items.clear();
            (prev_len, state.binding.clone())
        };
        if prev_len > 0
            && let Some(binding) = binding
        {
            binding.emit("count", Value::from(0usize), Value::from(prev_len), "dismiss-all", source);
        }
    }
}

impl ComponentAdapter for ToastQueue {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let visible = !state.items.is_empty();
        let mut map = BTreeMap::new();
        map.insert("count".to_owned(), Value::from(state.items.len()));

        let mut text = Vec::new();
        for item in &state.items {
            if let Some(desc) = &item.description {
                text.push(format!("{}: {desc}", item.title));
            } else {
                text.push(item.title.clone());
            }
        }

        let buttons = if visible { vec![ButtonDescriptor::new("Dismiss")] } else { Vec::new() };
        let actions = if visible { vec!["dismiss".to_owned(), "press".to_owned()] } else { Vec::new() };

        ComponentSnapshot {
            kind: ComponentKind::Toast,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            state: map,
            state_keys: vec!["count".to_owned()],
            text,
            buttons,
            visible,
            actions,
            policy: state.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        match action {
            "dismiss" => {
                if let Some(id) = args.first().and_then(Value::as_u64) {
                    Ok(Value::Bool(self.dismiss(id, source)))
                } else {
                    self.dismiss_all(source);
                    Ok(Value::Bool(true))
                }
            }
            "press" => {
                if let Some(btn) = args.first().and_then(Value::as_str)
                    && fold(btn) != "dismiss"
                {
                    return Err(SdkError::NotFound(format!("No button \"{btn}\" in toast.")));
                }
                self.dismiss_all(source);
                Ok(Value::String("Pressed \"Dismiss\"".to_owned()))
            }
            other => Err(SdkError::UnsupportedAction(format!("toast does not support {other}."))),
        }
    }
}
