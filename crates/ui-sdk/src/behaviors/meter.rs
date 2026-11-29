use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::types::{ChangeSource, ComponentKind, ComponentRef};

struct MeterState {
    id: String,
    label: String,
    row: Option<String>,
    value: f64,
    min: f64,
    max: f64,
    words: Option<String>,
    policy: AgentPolicy,
}

/// Read-only scalar gauge (`Meter`) exposing its fraction and optional descriptive words to agents.
#[derive(Clone)]
pub struct Meter {
    inner: Arc<Mutex<MeterState>>,
}

impl Meter {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, value: f64) -> Self {
        Self {
            inner: Arc::new(Mutex::new(MeterState {
                id: id.into(),
                label: label.into(),
                row: None,
                value: sanitize(value, 0.0, 1.0),
                min: 0.0,
                max: 1.0,
                words: None,
                policy: AgentPolicy::default(),
            })),
        }
    }

    #[must_use]
    pub fn with_bounds(self, min: f64, max: f64) -> Self {
        {
            let mut state = self.inner.lock();
            if min.is_finite() && max.is_finite() && max > min {
                state.min = min;
                state.max = max;
                state.value = sanitize(state.value, min, max);
            }
        }
        self
    }

    /// Human-readable level words shown to assistive technology and agents (e.g. `"Ready"`).
    #[must_use]
    pub fn with_words(self, words: impl Into<String>) -> Self {
        self.inner.lock().words = Some(words.into());
        self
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
    pub fn register(&self, registry: &Registry) -> ComponentHandle {
        registry.register(Arc::new(self.clone()))
    }

    #[must_use]
    pub fn register_child(&self, registry: &Registry, parent: &ComponentRef) -> ComponentHandle {
        registry.register_child(parent, Arc::new(self.clone()))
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
    pub fn value(&self) -> f64 {
        self.inner.lock().value
    }

    #[must_use]
    pub fn fraction(&self) -> f32 {
        let state = self.inner.lock();
        let span = state.max - state.min;
        if span <= 0.0 {
            return 0.0;
        }
        ((state.value - state.min) / span).clamp(0.0, 1.0) as f32
    }

    #[must_use]
    pub fn words(&self) -> Option<String> {
        self.inner.lock().words.clone()
    }

    /// Updates value and optional level words in place without re-registering.
    pub fn set_value(&self, value: f64, words: Option<String>) {
        let mut state = self.inner.lock();
        state.value = sanitize(value, state.min, state.max);
        state.words = words;
    }
}

impl ComponentAdapter for Meter {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("value".to_owned(), serde_json::Number::from_f64(state.value).map_or(Value::Null, Value::Number));
        map.insert("min".to_owned(), serde_json::Number::from_f64(state.min).map_or(Value::Null, Value::Number));
        map.insert("max".to_owned(), serde_json::Number::from_f64(state.max).map_or(Value::Null, Value::Number));

        let text = state.words.clone().into_iter().collect();

        ComponentSnapshot {
            kind: ComponentKind::Meter,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["value".to_owned()],
            text,
            read_only: false,
            actions: Vec::new(),
            policy: state.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, _args: &[Value], _source: ChangeSource) -> Result<Value, SdkError> {
        Err(SdkError::UnsupportedAction(format!("meter is read-only and does not support {action}.")))
    }
}

struct ProgressState {
    id: String,
    label: String,
    row: Option<String>,
    value: Option<f64>,
    show_value: bool,
    status_text: Option<String>,
    policy: AgentPolicy,
}

/// Determinate (`Some(0.0..=1.0)`) or indeterminate (`None`) progress bar model.
#[derive(Clone)]
pub struct Progress {
    inner: Arc<Mutex<ProgressState>>,
}

impl Progress {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, value: Option<f64>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(ProgressState {
                id: id.into(),
                label: label.into(),
                row: None,
                value: value.map(|v| sanitize(v, 0.0, 1.0)),
                show_value: false,
                status_text: None,
                policy: AgentPolicy::default(),
            })),
        }
    }

    #[must_use]
    pub fn with_show_value(self, show_value: bool) -> Self {
        self.inner.lock().show_value = show_value;
        self
    }

    #[must_use]
    pub fn with_status_text(self, text: impl Into<String>) -> Self {
        self.inner.lock().status_text = Some(text.into());
        self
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
    pub fn register(&self, registry: &Registry) -> ComponentHandle {
        registry.register(Arc::new(self.clone()))
    }

    #[must_use]
    pub fn register_child(&self, registry: &Registry, parent: &ComponentRef) -> ComponentHandle {
        registry.register_child(parent, Arc::new(self.clone()))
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
    pub fn value(&self) -> Option<f64> {
        self.inner.lock().value
    }

    #[must_use]
    pub fn shows_value(&self) -> bool {
        self.inner.lock().show_value
    }

    #[must_use]
    pub fn status_text(&self) -> Option<String> {
        self.inner.lock().status_text.clone()
    }

    /// Updates progress value (`None` for indeterminate) in place without re-registering.
    pub fn set_value(&self, value: Option<f64>) {
        self.inner.lock().value = value.map(|v| sanitize(v, 0.0, 1.0));
    }

    pub fn set_status_text(&self, status_text: Option<String>) {
        self.inner.lock().status_text = status_text;
    }
}

impl ComponentAdapter for Progress {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("value".to_owned(), state.value.and_then(serde_json::Number::from_f64).map_or(Value::Null, Value::Number));

        let text = state.status_text.clone().into_iter().collect();

        ComponentSnapshot {
            kind: ComponentKind::Progress,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["value".to_owned()],
            text,
            actions: Vec::new(),
            policy: state.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, _args: &[Value], _source: ChangeSource) -> Result<Value, SdkError> {
        Err(SdkError::UnsupportedAction(format!("progress is read-only and does not support {action}.")))
    }
}

fn sanitize(val: f64, min: f64, max: f64) -> f64 {
    if !val.is_finite() {
        return min;
    }
    val.clamp(min, max)
}
