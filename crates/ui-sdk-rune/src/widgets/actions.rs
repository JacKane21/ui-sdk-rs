use std::sync::Arc;

use parking_lot::Mutex;
use rune::{El, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Spinner, State};
use serde_json::Value;
use ui_sdk::{AgentPolicy, ChangeSource, ComponentAdapter, ComponentHandle, ComponentKind, ComponentRef, ComponentSnapshot, Registry, SdkError, WorkAction};

use super::Binding;

type PressHandler = Arc<dyn Fn(ChangeSource) -> Result<Value, SdkError> + Send + Sync>;

struct ButtonState {
    id: String,
    label: String,
    row: Option<String>,
    disabled: bool,
    policy: AgentPolicy,
    press_count: u64,
    on_press: Option<PressHandler>,
    binding: Option<Binding>,
}

/// Synchronized push button model backed by [`ui_sdk::Registry`] and rendered with [`rune_kit::Button`].
#[derive(Clone)]
pub struct ButtonModel {
    inner: Arc<Mutex<ButtonState>>,
}

impl ButtonModel {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(ButtonState {
                id: id.into(),
                label: label.into(),
                row: None,
                disabled: false,
                policy: AgentPolicy::default(),
                press_count: 0,
                on_press: None,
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
    pub fn on_press<F>(self, handler: F) -> Self
    where
        F: Fn(ChangeSource) -> Result<Value, SdkError> + Send + Sync + 'static,
    {
        self.inner.lock().on_press = Some(Arc::new(handler));
        self
    }

    #[must_use]
    pub fn register(&self, registry: &Registry) -> ComponentHandle {
        let handle = registry.register(Arc::new(self.clone()));
        self.inner.lock().binding = Some(Binding {
            registry: registry.clone(),
            r#ref: handle.r#ref().clone(),
        });
        handle
    }

    #[must_use]
    pub fn register_child(&self, registry: &Registry, parent: &ComponentRef) -> ComponentHandle {
        let handle = registry.register_child(parent, Arc::new(self.clone()));
        self.inner.lock().binding = Some(Binding {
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
    pub fn is_disabled(&self) -> bool {
        self.inner.lock().disabled
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    #[must_use]
    pub fn press_count(&self) -> u64 {
        self.inner.lock().press_count
    }

    pub fn press(&self, source: ChangeSource) -> Result<Value, SdkError> {
        let (label, prev_count, next_count, handler, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return Err(SdkError::Disabled(format!("{} is disabled.", state.label)));
            }
            let prev = state.press_count;
            state.press_count = prev.saturating_add(1);
            (state.label.clone(), prev, state.press_count, state.on_press.clone(), state.binding.clone())
        };

        let result = if let Some(handler) = handler {
            handler(source)?
        } else {
            Value::String(format!("Pressed \"{label}\""))
        };

        if let Some(binding) = binding {
            binding.emit("pressCount", Value::from(next_count), Value::from(prev_count), "press", source);
        }
        Ok(result)
    }
}

impl ComponentAdapter for ButtonModel {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        ComponentSnapshot {
            kind: ComponentKind::Button,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            is_own_button: true,
            disabled: state.disabled,
            actions: vec!["press".to_owned()],
            policy: state.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, _args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        if action != "press" {
            return Err(SdkError::UnsupportedAction(format!("button does not support {action}.")));
        }
        self.press(source)
    }
}

/// Renders a [`ButtonModel`] using [`rune_kit::Button`], wiring clicks with [`ChangeSource::Mouse`].
#[must_use]
pub fn button<S: 'static>(model: &ButtonModel, kit: &Kit, variant: ButtonVariant) -> El {
    let id = model.id();
    let label = model.label();
    let disabled = model.is_disabled();
    let m = model.clone();

    let mut btn = Button::new(label).variant(variant).control_size(ControlSize::Large);
    if disabled {
        btn = btn.state(State::Disabled);
    } else {
        btn = btn.on_press(move |_s: &mut S| {
            let _ = m.press(ChangeSource::Mouse);
        });
    }
    btn.build(kit).key(id)
}

/// Renders a [`WorkAction`] using [`rune_kit::Button`] with pending spinner, disabled lock,
/// and inline error text.
#[must_use]
pub fn work_button<S: 'static>(action: &WorkAction, kit: &Kit, variant: ButtonVariant, on_user_press: impl Fn(&mut S, &mut Tx) + 'static) -> El {
    let snap = action.inspect();
    let label = snap.label.unwrap_or_else(|| snap.id.clone());
    let pending = snap.pending;
    let disabled = snap.disabled || pending;
    let error = snap.error;
    let key = snap.id;

    let btn_el = if pending {
        let spinner = Spinner::new().size(14.0).color(kit.c.text_base).build(kit);
        let text_label = format!("{label}…");
        Button::new(label)
            .variant(ButtonVariant::Loading)
            .control_size(ControlSize::Large)
            .state(State::Disabled)
            .label_with(move |font, ink| row().gap(6.0).center_y().child(spinner).child(text(text_label).font(font).color(ink)))
            .build(kit)
    } else {
        let mut btn = Button::new(label).variant(variant).control_size(ControlSize::Large);
        if disabled {
            btn = btn.state(State::Disabled);
        } else {
            btn = btn.on_press_tx(on_user_press);
        }
        btn.build(kit)
    };

    let mut container = col().key(key).gap(4.0).items_start().child(btn_el);
    if let Some(err) = error {
        container = container.child(text(err).font(kit.ty.small).color(kit.c.danger.fg));
    }
    container
}
