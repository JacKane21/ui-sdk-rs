use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ButtonDescriptor, ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry, next_modal_layer};
use crate::text::fold;
use crate::types::{ChangeSource, ComponentKind, ComponentRef};

type DialogButtonHandler = Arc<dyn Fn(ChangeSource) -> Result<Value, SdkError> + Send + Sync>;
type DialogCloseHandler = Arc<dyn Fn(ChangeSource) + Send + Sync>;

/// Action button inside a [`Dialog`] footer.
#[derive(Clone)]
pub struct DialogButton {
    pub label: String,
    pub disabled: bool,
    pub primary: bool,
    pub danger: bool,
    pub closes: bool,
    pub policy: AgentPolicy,
    on_press: Option<DialogButtonHandler>,
}

impl DialogButton {
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            disabled: false,
            primary: false,
            danger: false,
            closes: false,
            policy: AgentPolicy::default(),
            on_press: None,
        }
    }

    #[must_use]
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    #[must_use]
    pub const fn primary(mut self, primary: bool) -> Self {
        self.primary = primary;
        self
    }

    #[must_use]
    pub const fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    /// When `true`, pressing this button also closes the dialog after its handler succeeds.
    #[must_use]
    pub const fn closes_dialog(mut self, closes: bool) -> Self {
        self.closes = closes;
        self
    }

    #[must_use]
    pub fn with_policy(mut self, policy: AgentPolicy) -> Self {
        self.policy = policy.normalized();
        self
    }

    #[must_use]
    pub fn on_press<F>(mut self, handler: F) -> Self
    where
        F: Fn(ChangeSource) -> Result<Value, SdkError> + Send + Sync + 'static,
    {
        self.on_press = Some(Arc::new(handler));
        self
    }

    fn to_descriptor(&self) -> ButtonDescriptor {
        ButtonDescriptor::new(self.label.clone()).disabled(self.disabled).with_policy(self.policy.clone())
    }
}

struct DialogState {
    id: String,
    title: String,
    description: Option<String>,
    row: Option<String>,
    open: bool,
    modal: bool,
    layer: u64,
    dismissible: bool,
    buttons: Vec<DialogButton>,
    policy: AgentPolicy,
    revision: u64,
    on_close: Option<DialogCloseHandler>,
    binding: Option<RegistryBinding>,
}

/// Controlled open/close dialog behavior (distinct from queued [`crate::ConfirmController`]).
#[derive(Clone)]
pub struct Dialog {
    inner: Arc<Mutex<DialogState>>,
}

impl Dialog {
    #[must_use]
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(DialogState {
                id: id.into(),
                title: title.into(),
                description: None,
                row: None,
                open: false,
                modal: true,
                layer: 0,
                dismissible: true,
                buttons: Vec::new(),
                policy: AgentPolicy::default(),
                revision: 0,
                on_close: None,
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_description(self, description: impl Into<String>) -> Self {
        self.inner.lock().description = Some(description.into());
        self
    }

    #[must_use]
    pub fn with_open(self, open: bool) -> Self {
        {
            let mut state = self.inner.lock();
            state.open = open;
            if open {
                state.layer = next_modal_layer();
            }
        }
        self
    }

    /// Controls whether the open dialog makes everything outside it inert to agents (default `true`).
    ///
    /// Register the dialog's own controls as its children so they stay reachable while it is open.
    #[must_use]
    pub fn with_modal(self, modal: bool) -> Self {
        self.inner.lock().modal = modal;
        self
    }

    /// Controls whether Escape / outside click / header close button can dismiss the dialog.
    #[must_use]
    pub fn with_dismissible(self, dismissible: bool) -> Self {
        self.inner.lock().dismissible = dismissible;
        self
    }

    #[must_use]
    pub fn with_button(self, button: DialogButton) -> Self {
        self.inner.lock().buttons.push(button);
        self
    }

    #[must_use]
    pub fn with_buttons(self, buttons: Vec<DialogButton>) -> Self {
        self.inner.lock().buttons = buttons;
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
    pub fn on_close<F>(self, handler: F) -> Self
    where
        F: Fn(ChangeSource) + Send + Sync + 'static,
    {
        self.inner.lock().on_close = Some(Arc::new(handler));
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
    pub fn description(&self) -> Option<String> {
        self.inner.lock().description.clone()
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.inner.lock().open
    }

    #[must_use]
    pub fn is_dismissible(&self) -> bool {
        self.inner.lock().dismissible
    }

    #[must_use]
    pub fn buttons(&self) -> Vec<DialogButton> {
        self.inner.lock().buttons.clone()
    }

    pub fn set_title(&self, title: impl Into<String>) {
        let mut state = self.inner.lock();
        state.title = title.into();
        state.revision = state.revision.saturating_add(1);
    }

    pub fn set_description(&self, description: Option<String>) {
        let mut state = self.inner.lock();
        state.description = description;
        state.revision = state.revision.saturating_add(1);
    }

    pub fn set_dismissible(&self, dismissible: bool) {
        self.inner.lock().dismissible = dismissible;
    }

    pub fn set_buttons(&self, buttons: Vec<DialogButton>) {
        let mut state = self.inner.lock();
        state.buttons = buttons;
        state.revision = state.revision.saturating_add(1);
    }

    pub fn open(&self, source: ChangeSource) {
        self.set_open(true, source);
    }

    pub fn close(&self, source: ChangeSource) {
        self.set_open(false, source);
    }

    pub fn set_open(&self, open: bool, source: ChangeSource) {
        let (prev, on_close, binding) = {
            let mut state = self.inner.lock();
            if !open && !state.dismissible && source != ChangeSource::Programmatic {
                return;
            }
            let prev = state.open;
            if prev != open {
                state.open = open;
                state.revision = state.revision.saturating_add(1);
                if open {
                    state.layer = next_modal_layer();
                }
            }
            (prev, state.on_close.clone(), state.binding.clone())
        };

        if prev != open {
            if !open && let Some(handler) = on_close {
                handler(source);
            }
            if let Some(binding) = binding {
                binding.emit("open", Value::Bool(open), Value::Bool(prev), if open { "open" } else { "close" }, source);
            }
        }
    }

    pub fn press_button(&self, label: &str, source: ChangeSource) -> Result<Value, SdkError> {
        let (btn, dialog_title) = {
            let state = self.inner.lock();
            if !state.open {
                return Err(SdkError::Disabled(format!("{} is closed.", state.title)));
            }
            let needle = fold(label);
            let matched = state.buttons.iter().find(|b| fold(&b.label) == needle).cloned();
            (matched, state.title.clone())
        };

        let Some(btn) = btn else {
            return Err(SdkError::NotFound(format!("No button \"{label}\" in dialog \"{dialog_title}\".")));
        };
        if btn.disabled {
            return Err(SdkError::Disabled(format!("\"{}\" in \"{dialog_title}\" is disabled.", btn.label)));
        }

        let result = if let Some(handler) = btn.on_press {
            handler(source)?
        } else {
            Value::String(format!("Pressed \"{}\"", btn.label))
        };

        if btn.closes {
            self.set_open(false, ChangeSource::Programmatic);
        }

        Ok(result)
    }
}

impl ComponentAdapter for Dialog {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("open".to_owned(), Value::Bool(state.open));

        let mut text = Vec::new();
        let mut buttons = Vec::new();
        if state.open {
            text.push(state.title.clone());
            if let Some(desc) = &state.description {
                text.push(desc.clone());
            }
            for btn in &state.buttons {
                buttons.push(btn.to_descriptor());
            }
        }

        let mut actions = Vec::new();
        if state.open {
            if state.dismissible {
                actions.push("setOpen".to_owned());
            }
            if !buttons.is_empty() {
                actions.push("press".to_owned());
            }
        }

        ComponentSnapshot {
            kind: ComponentKind::Dialog,
            id: state.id.clone(),
            label: Some(state.title.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["open".to_owned()],
            text,
            buttons,
            visible: state.open,
            actions,
            policy: state.policy.clone(),
            revision: Some(state.revision),
            modal_layer: (state.open && state.modal).then_some(state.layer),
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
                if !open && !self.is_dismissible() {
                    return Err(SdkError::Disabled("Dialog cannot be dismissed right now.".to_owned()));
                }
                self.set_open(open, source);
                Ok(Value::Bool(self.is_open()))
            }
            "press" => {
                let label = args
                    .first()
                    .and_then(Value::as_str)
                    .ok_or_else(|| SdkError::InvalidArgument("press requires a button label.".to_owned()))?;
                self.press_button(label, source)
            }
            other => Err(SdkError::UnsupportedAction(format!("dialog does not support {other}."))),
        }
    }
}
