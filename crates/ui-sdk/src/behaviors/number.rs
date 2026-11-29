use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Number, Value};

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::types::{ChangeSource, ComponentKind, ComponentRef};

struct NumberState {
    id: String,
    label: String,
    row: Option<String>,
    value: Option<f64>,
    min: Option<f64>,
    max: Option<f64>,
    step: f64,
    disabled: bool,
    read_only: bool,
    error: Option<String>,
    policy: AgentPolicy,
    binding: Option<RegistryBinding>,
}

/// Numeric input state machine with `min`, `max`, `step`, clamping, `increment`/`decrement`, and string parsing.
#[derive(Clone)]
pub struct NumberInput {
    inner: Arc<Mutex<NumberState>>,
}

impl NumberInput {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(NumberState {
                id: id.into(),
                label: label.into(),
                row: None,
                value: None,
                min: None,
                max: None,
                step: 1.0,
                disabled: false,
                read_only: false,
                error: None,
                policy: AgentPolicy::default(),
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_min(self, min: f64) -> Self {
        {
            let mut state = self.inner.lock();
            state.min = Some(min);
            if let Some(v) = state.value {
                state.value = Some(clamp_val(v, state.min, state.max));
            }
        }
        self
    }

    #[must_use]
    pub fn with_max(self, max: f64) -> Self {
        {
            let mut state = self.inner.lock();
            state.max = Some(max);
            if let Some(v) = state.value {
                state.value = Some(clamp_val(v, state.min, state.max));
            }
        }
        self
    }

    #[must_use]
    pub fn with_step(self, step: f64) -> Self {
        if step.is_finite() && step > 0.0 {
            self.inner.lock().step = step;
        }
        self
    }

    #[must_use]
    pub fn with_value(self, value: Option<f64>) -> Self {
        {
            let mut state = self.inner.lock();
            state.value = value.filter(|v| v.is_finite()).map(|v| clamp_val(v, state.min, state.max));
        }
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
    pub fn with_disabled(self, disabled: bool) -> Self {
        self.inner.lock().disabled = disabled;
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
    pub fn value(&self) -> Option<f64> {
        self.inner.lock().value
    }

    #[must_use]
    pub fn min(&self) -> Option<f64> {
        self.inner.lock().min
    }

    #[must_use]
    pub fn max(&self) -> Option<f64> {
        self.inner.lock().max
    }

    #[must_use]
    pub fn step(&self) -> f64 {
        self.inner.lock().step
    }

    /// Sets and clamps `value` to `[min, max]`, rejecting non-finite floats.
    pub fn set_value(&self, value: Option<f64>, source: ChangeSource) -> Result<Option<f64>, SdkError> {
        if let Some(v) = value
            && !v.is_finite()
        {
            return Err(SdkError::InvalidArgument("number-input takes a finite number.".to_owned()));
        }

        let (prev, next, binding) = {
            let mut state = self.inner.lock();
            let prev = state.value;
            let clamped = value.map(|v| clamp_val(v, state.min, state.max));
            state.value = clamped;
            (prev, clamped, state.binding.clone())
        };

        if prev != next
            && let Some(binding) = binding
        {
            binding.emit("value", opt_f64_to_json(next), opt_f64_to_json(prev), "set-value", source);
        }
        Ok(next)
    }

    /// Parses a string (empty/whitespace -> `None`, valid number -> clamped `Some(n)`).
    pub fn parse_and_set(&self, raw: &str, source: ChangeSource) -> Result<Option<f64>, SdkError> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return self.set_value(None, source);
        }
        let parsed: f64 = trimmed.parse().map_err(|_| SdkError::InvalidArgument(format!("number-input takes a number, not \"{raw}\".")))?;
        self.set_value(Some(parsed), source)
    }

    /// Increments the value by `step`, clamped to `[min, max]`.
    pub fn increment(&self, source: ChangeSource) -> f64 {
        let (prev, next, binding) = {
            let mut state = self.inner.lock();
            let prev = state.value;
            let base = prev.unwrap_or_else(|| state.min.unwrap_or(0.0));
            let stepped = clamp_val(base + state.step, state.min, state.max);
            state.value = Some(stepped);
            (prev, stepped, state.binding.clone())
        };

        if prev != Some(next)
            && let Some(binding) = binding
        {
            binding.emit("value", opt_f64_to_json(Some(next)), opt_f64_to_json(prev), "increment", source);
        }
        next
    }

    /// Decrements the value by `step`, clamped to `[min, max]`.
    pub fn decrement(&self, source: ChangeSource) -> f64 {
        let (prev, next, binding) = {
            let mut state = self.inner.lock();
            let prev = state.value;
            let base = prev.unwrap_or_else(|| state.min.unwrap_or(0.0));
            let stepped = clamp_val(base - state.step, state.min, state.max);
            state.value = Some(stepped);
            (prev, stepped, state.binding.clone())
        };

        if prev != Some(next)
            && let Some(binding) = binding
        {
            binding.emit("value", opt_f64_to_json(Some(next)), opt_f64_to_json(prev), "decrement", source);
        }
        next
    }

    pub fn clear(&self, source: ChangeSource) {
        let _ = self.set_value(None, source);
    }
}

impl ComponentAdapter for NumberInput {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("value".to_owned(), opt_f64_to_json(state.value));
        if let Some(min) = state.min {
            map.insert("min".to_owned(), opt_f64_to_json(Some(min)));
        }
        if let Some(max) = state.max {
            map.insert("max".to_owned(), opt_f64_to_json(Some(max)));
        }
        map.insert("step".to_owned(), opt_f64_to_json(Some(state.step)));

        ComponentSnapshot {
            kind: ComponentKind::NumberInput,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["value".to_owned()],
            error: state.error.clone(),
            disabled: state.disabled,
            read_only: state.read_only,
            actions: vec!["setValue".to_owned(), "increment".to_owned(), "decrement".to_owned(), "clear".to_owned()],
            policy: state.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        match action {
            "setValue" => {
                let updated = match args.first() {
                    None | Some(Value::Null) => self.set_value(None, source)?,
                    Some(Value::Number(n)) => {
                        let f = n.as_f64().ok_or_else(|| SdkError::InvalidArgument("number-input takes a number.".to_owned()))?;
                        self.set_value(Some(f), source)?
                    }
                    Some(Value::String(s)) => self.parse_and_set(s, source)?,
                    Some(other) => {
                        return Err(SdkError::InvalidArgument(format!("number-input takes a number, not {other}.")));
                    }
                };
                Ok(opt_f64_to_json(updated))
            }
            "increment" => Ok(opt_f64_to_json(Some(self.increment(source)))),
            "decrement" => Ok(opt_f64_to_json(Some(self.decrement(source)))),
            "clear" => {
                self.clear(source);
                Ok(Value::Null)
            }
            other => Err(SdkError::UnsupportedAction(format!("number-input does not support {other}."))),
        }
    }
}

fn clamp_val(value: f64, min: Option<f64>, max: Option<f64>) -> f64 {
    let mut v = value;
    if let Some(lo) = min
        && v < lo
    {
        v = lo;
    }
    if let Some(hi) = max
        && v > hi
    {
        v = hi;
    }
    v
}

fn opt_f64_to_json(value: Option<f64>) -> Value {
    let Some(v) = value else {
        return Value::Null;
    };
    if v.fract() == 0.0 && v >= (i64::MIN as f64) && v <= (i64::MAX as f64) {
        #[allow(clippy::cast_possible_truncation)]
        return Value::Number(Number::from(v as i64));
    }
    Number::from_f64(v).map_or(Value::Null, Value::Number)
}
