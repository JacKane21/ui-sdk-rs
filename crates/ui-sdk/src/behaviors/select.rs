use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::text::fold;
use crate::types::{ChangeSource, ComponentKind, ComponentRef, OptionItem};

struct SelectState {
    kind: ComponentKind,
    id: String,
    label: String,
    row: Option<String>,
    options: Vec<OptionItem>,
    value: Option<String>,
    query: String,
    open: bool,
    free_text: bool,
    items_require_open: bool,
    disabled: bool,
    placeholder: Option<String>,
    policy: AgentPolicy,
    binding: Option<RegistryBinding>,
}

/// Closed-set single-select dropdown state machine.
#[derive(Clone)]
pub struct Select {
    inner: Arc<Mutex<SelectState>>,
}

/// Filterable autocomplete state machine supporting either closed-set or free-text values.
#[derive(Clone)]
pub struct Autocomplete {
    inner: Arc<Mutex<SelectState>>,
}

impl Select {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, options: Vec<OptionItem>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(SelectState {
                kind: ComponentKind::Select,
                id: id.into(),
                label: label.into(),
                row: None,
                options,
                value: None,
                query: String::new(),
                open: false,
                free_text: false,
                items_require_open: false,
                disabled: false,
                placeholder: None,
                policy: AgentPolicy::default(),
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_value(self, value: Option<String>) -> Self {
        self.inner.lock().value = value;
        self
    }

    #[must_use]
    pub fn with_row(self, row: impl Into<String>) -> Self {
        self.inner.lock().row = Some(row.into());
        self
    }

    #[must_use]
    pub fn with_items_require_open(self, require_open: bool) -> Self {
        self.inner.lock().items_require_open = require_open;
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
    pub fn value(&self) -> Option<String> {
        self.inner.lock().value.clone()
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.inner.lock().open
    }

    #[must_use]
    pub fn options(&self) -> Vec<OptionItem> {
        self.inner.lock().options.clone()
    }

    /// Replaces the option list in place without re-registering.
    pub fn set_options(&self, options: Vec<OptionItem>) {
        self.inner.lock().options = options;
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    pub fn set_open(&self, open: bool, source: ChangeSource) {
        set_open_shared(&self.inner, open, source);
    }

    pub fn select(&self, target: &str, source: ChangeSource) -> Result<String, SdkError> {
        select_shared(&self.inner, target, source)
    }

    pub fn clear(&self, source: ChangeSource) {
        clear_shared(&self.inner, source);
    }
}

impl Autocomplete {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, options: Vec<OptionItem>, free_text: bool) -> Self {
        Self {
            inner: Arc::new(Mutex::new(SelectState {
                kind: ComponentKind::Autocomplete,
                id: id.into(),
                label: label.into(),
                row: None,
                options,
                value: None,
                query: String::new(),
                open: false,
                free_text,
                items_require_open: false,
                disabled: false,
                placeholder: None,
                policy: AgentPolicy::default(),
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_value(self, value: Option<String>) -> Self {
        self.inner.lock().value = value;
        self
    }

    #[must_use]
    pub fn with_placeholder(self, placeholder: impl Into<String>) -> Self {
        self.inner.lock().placeholder = Some(placeholder.into());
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
    pub fn value(&self) -> Option<String> {
        self.inner.lock().value.clone()
    }

    #[must_use]
    pub fn query(&self) -> String {
        self.inner.lock().query.clone()
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.inner.lock().open
    }

    #[must_use]
    pub fn is_free_text(&self) -> bool {
        self.inner.lock().free_text
    }

    #[must_use]
    pub fn options(&self) -> Vec<OptionItem> {
        self.inner.lock().options.clone()
    }

    /// Replaces the option list in place without re-registering.
    pub fn set_options(&self, options: Vec<OptionItem>) {
        self.inner.lock().options = options;
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    /// Returns options matching the current `query` (case- and diacritic-insensitive).
    #[must_use]
    pub fn filtered_options(&self) -> Vec<OptionItem> {
        let state = self.inner.lock();
        let needle = fold(state.query.trim());
        if needle.is_empty() {
            return state.options.clone();
        }
        state
            .options
            .iter()
            .filter(|opt| fold(&opt.label).contains(&needle) || fold(&opt.value).contains(&needle))
            .cloned()
            .collect()
    }

    pub fn set_query(&self, query: impl Into<String>, source: ChangeSource) {
        let next = query.into();
        let (prev, binding) = {
            let mut state = self.inner.lock();
            let prev = std::mem::replace(&mut state.query, next.clone());
            (prev, state.binding.clone())
        };
        if prev != next
            && let Some(binding) = binding
        {
            binding.emit("query", Value::String(next), Value::String(prev), "query", source);
        }
    }

    pub fn set_open(&self, open: bool, source: ChangeSource) {
        set_open_shared(&self.inner, open, source);
    }

    pub fn select(&self, target: &str, source: ChangeSource) -> Result<String, SdkError> {
        select_shared(&self.inner, target, source)
    }

    pub fn clear(&self, source: ChangeSource) {
        clear_shared(&self.inner, source);
    }
}

fn set_open_shared(inner: &Mutex<SelectState>, open: bool, source: ChangeSource) {
    let (prev, binding) = {
        let mut state = inner.lock();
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

fn select_shared(inner: &Mutex<SelectState>, target: &str, source: ChangeSource) -> Result<String, SdkError> {
    let (prev_val, was_open, chosen, binding) = {
        let mut state = inner.lock();
        if state.disabled {
            return Err(SdkError::Disabled(format!("{} is disabled.", state.label)));
        }
        let needle = fold(target);
        let matched = state
            .options
            .iter()
            .find(|opt| opt.value == target)
            .or_else(|| state.options.iter().find(|opt| fold(&opt.label) == needle))
            .cloned();

        let chosen = if let Some(item) = matched {
            if item.disabled {
                return Err(SdkError::Disabled(format!("\"{}\" in {} is disabled.", item.label, state.label)));
            }
            item.value
        } else if state.free_text {
            target.to_owned()
        } else {
            return Err(SdkError::InvalidArgument(format!("No item \"{target}\" in {}.", state.label)));
        };

        let prev_val = state.value.clone();
        let was_open = state.open;
        state.value = Some(chosen.clone());
        state.open = false;
        (prev_val, was_open, chosen, state.binding.clone())
    };

    if let Some(binding) = binding {
        if prev_val.as_deref() != Some(chosen.as_str()) {
            binding.emit("value", Value::String(chosen.clone()), prev_val.map_or(Value::Null, Value::String), "select", source);
        }
        if was_open {
            binding.emit("open", Value::Bool(false), Value::Bool(true), "select", source);
        }
    }

    Ok(chosen)
}

fn clear_shared(inner: &Mutex<SelectState>, source: ChangeSource) {
    let (prev_val, prev_query, binding) = {
        let mut state = inner.lock();
        let prev_val = state.value.take();
        let prev_query = std::mem::take(&mut state.query);
        (prev_val, prev_query, state.binding.clone())
    };
    if let Some(binding) = binding {
        if let Some(prev) = prev_val {
            binding.emit("value", Value::Null, Value::String(prev), "clear", source);
        }
        if !prev_query.is_empty() {
            binding.emit("query", Value::String(String::new()), Value::String(prev_query), "clear", source);
        }
    }
}

fn inspect_shared(inner: &Mutex<SelectState>, with_query: bool) -> ComponentSnapshot {
    let state = inner.lock();
    let mut map = BTreeMap::new();
    map.insert("value".to_owned(), state.value.clone().map_or(Value::Null, Value::String));
    map.insert("open".to_owned(), Value::Bool(state.open));
    if with_query && !state.query.is_empty() {
        map.insert("query".to_owned(), Value::String(state.query.clone()));
    }
    if let Some(ph) = &state.placeholder {
        map.insert("placeholder".to_owned(), Value::String(ph.clone()));
    }

    let mut actions = vec!["setValue".to_owned(), "setOpen".to_owned(), "clear".to_owned()];
    if with_query {
        actions.push("setQuery".to_owned());
    }

    ComponentSnapshot {
        kind: state.kind.clone(),
        id: state.id.clone(),
        label: Some(state.label.clone()),
        row: state.row.clone(),
        state: map,
        state_keys: vec!["open".to_owned(), "value".to_owned()],
        items: state.options.clone(),
        items_require_open: state.items_require_open,
        closed_set: !state.free_text,
        disabled: state.disabled,
        actions,
        policy: state.policy.clone(),
        ..ComponentSnapshot::default()
    }
}

fn invoke_shared(inner: &Mutex<SelectState>, with_query: bool, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
    match action {
        "setValue" => match args.first() {
            None | Some(Value::Null) => {
                clear_shared(inner, source);
                Ok(Value::Null)
            }
            Some(Value::String(target)) => {
                let chosen = select_shared(inner, target, source)?;
                Ok(Value::String(chosen))
            }
            Some(other) => Err(SdkError::InvalidArgument(format!("setValue takes a string or null, not {other}."))),
        },
        "setOpen" => {
            let open = args
                .first()
                .and_then(Value::as_bool)
                .ok_or_else(|| SdkError::InvalidArgument("setOpen takes true or false.".to_owned()))?;
            set_open_shared(inner, open, source);
            Ok(Value::Bool(open))
        }
        "setQuery" if with_query => {
            let query = args.first().and_then(Value::as_str).ok_or_else(|| SdkError::InvalidArgument("setQuery takes a string.".to_owned()))?;
            let (prev, binding) = {
                let mut state = inner.lock();
                let prev = std::mem::replace(&mut state.query, query.to_owned());
                (prev, state.binding.clone())
            };
            if prev != query
                && let Some(binding) = binding
            {
                binding.emit("query", Value::String(query.to_owned()), Value::String(prev), "query", source);
            }
            Ok(Value::String(query.to_owned()))
        }
        "clear" => {
            clear_shared(inner, source);
            Ok(Value::Null)
        }
        other => Err(SdkError::UnsupportedAction(format!("component does not support {other}."))),
    }
}

impl ComponentAdapter for Select {
    fn inspect(&self) -> ComponentSnapshot {
        inspect_shared(&self.inner, false)
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        invoke_shared(&self.inner, false, action, args, source)
    }
}

impl ComponentAdapter for Autocomplete {
    fn inspect(&self) -> ComponentSnapshot {
        inspect_shared(&self.inner, true)
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        invoke_shared(&self.inner, true, action, args, source)
    }
}
