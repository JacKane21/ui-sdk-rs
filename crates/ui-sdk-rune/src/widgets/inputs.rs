use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use rune::{El, Key, KeyEvent, TextEdit, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Field, Kit, State, TextInput as KitTextInput};
use serde_json::Value;
use ui_sdk::{AgentPolicy, ChangeSource, ComponentAdapter, ComponentHandle, ComponentKind, ComponentRef, ComponentSnapshot, NumberInput, OtpInput, Registry, SdkError};

use super::Binding;

/// Wraps a control in a labelled form field with optional description and inline error text.
#[must_use]
pub fn field(label: impl Into<String>, description: Option<&str>, error: Option<&str>, control: El, kit: &Kit) -> El {
    let mut f = Field::new().label(label).control(control);
    if let Some(desc) = description
        && !desc.is_empty()
    {
        f = f.prefix(desc);
    }
    let built = f.build(kit);
    if let Some(err) = error
        && !err.is_empty()
    {
        col().w_full().gap(4.0).items_start().child(built).child(text(err.to_owned()).font(kit.ty.small).color(kit.c.danger.fg))
    } else {
        built
    }
}

struct TextFieldState {
    id: String,
    label: String,
    description: Option<String>,
    placeholder: String,
    row: Option<String>,
    value: String,
    password: bool,
    disabled: bool,
    read_only: bool,
    error: Option<String>,
    policy: AgentPolicy,
    binding: Option<Binding>,
}

/// Synchronized single-line text or password field model backed by [`ui_sdk::Registry`]
/// and rendered with [`rune_kit::TextInput`].
#[derive(Clone)]
pub struct TextFieldModel {
    inner: Arc<Mutex<TextFieldState>>,
}

impl TextFieldModel {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(TextFieldState {
                id: id.into(),
                label: label.into(),
                description: None,
                placeholder: String::new(),
                row: None,
                value: String::new(),
                password: false,
                disabled: false,
                read_only: false,
                error: None,
                policy: AgentPolicy::default(),
                binding: None,
            })),
        }
    }

    #[must_use]
    fn password_internal(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(TextFieldState {
                id: id.into(),
                label: label.into(),
                description: None,
                placeholder: String::new(),
                row: None,
                value: String::new(),
                password: true,
                disabled: false,
                read_only: false,
                error: None,
                policy: AgentPolicy::new().with_secret(true),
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
    pub fn with_placeholder(self, placeholder: impl Into<String>) -> Self {
        self.inner.lock().placeholder = placeholder.into();
        self
    }

    #[must_use]
    pub fn with_value(self, value: impl Into<String>) -> Self {
        self.inner.lock().value = value.into();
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
    pub fn with_read_only(self, read_only: bool) -> Self {
        self.inner.lock().read_only = read_only;
        self
    }

    /// Attaches an [`AgentPolicy`]. Password fields always keep `secret: true`.
    #[must_use]
    pub fn with_policy(self, policy: AgentPolicy) -> Self {
        {
            let mut state = self.inner.lock();
            let mut normalized = policy.normalized();
            if state.password {
                normalized.secret = true;
            }
            state.policy = normalized;
        }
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
    pub fn value(&self) -> String {
        self.inner.lock().value.clone()
    }

    #[must_use]
    pub fn is_password(&self) -> bool {
        self.inner.lock().password
    }

    pub fn set_error(&self, error: Option<String>) {
        self.inner.lock().error = error;
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    pub fn set_value(&self, next: impl Into<String>, source: ChangeSource) -> String {
        let next = next.into();
        let (prev, binding) = {
            let mut state = self.inner.lock();
            if state.disabled || state.read_only {
                return state.value.clone();
            }
            let prev = std::mem::replace(&mut state.value, next.clone());
            (prev, state.binding.clone())
        };
        if prev != next
            && let Some(binding) = binding
        {
            binding.emit("value", Value::String(next.clone()), Value::String(prev), "set-value", source);
        }
        next
    }

    pub fn clear(&self, source: ChangeSource) {
        let _ = self.set_value(String::new(), source);
    }

    /// Copies the model's current text into a Rune [`TextEdit`] (e.g. after an agent mutation).
    pub fn sync_to_edit(&self, edit: &mut TextEdit) {
        let current = self.value();
        if edit.text != current {
            edit.replace_text(current);
        }
    }
}

impl ComponentAdapter for TextFieldModel {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("value".to_owned(), Value::String(state.value.clone()));
        if !state.placeholder.is_empty() {
            map.insert("placeholder".to_owned(), Value::String(state.placeholder.clone()));
        }

        let mut policy = state.policy.clone();
        if state.password {
            policy.secret = true;
        }

        ComponentSnapshot {
            kind: if state.password { ComponentKind::PasswordField } else { ComponentKind::TextField },
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["value".to_owned()],
            error: state.error.clone(),
            disabled: state.disabled,
            read_only: state.read_only,
            actions: vec!["setValue".to_owned(), "clear".to_owned()],
            policy,
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        match action {
            "setValue" => {
                let raw = match args.first() {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Null) => String::new(),
                    _ => return Err(SdkError::InvalidArgument("setValue takes a string.".to_owned())),
                };
                let applied = self.set_value(raw, source);
                Ok(Value::String(applied))
            }
            "clear" => {
                self.clear(source);
                Ok(Value::String(String::new()))
            }
            other => Err(SdkError::UnsupportedAction(format!("text field does not support {other}."))),
        }
    }
}

/// Synchronized password field model enforcing `secret: true` and `.secure()` masking at the type level.
#[derive(Clone)]
pub struct PasswordFieldModel {
    inner: TextFieldModel,
}

impl PasswordFieldModel {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            inner: TextFieldModel::password_internal(id, label),
        }
    }

    #[must_use]
    pub fn with_description(self, description: impl Into<String>) -> Self {
        Self {
            inner: self.inner.with_description(description),
        }
    }

    #[must_use]
    pub fn with_placeholder(self, placeholder: impl Into<String>) -> Self {
        Self {
            inner: self.inner.with_placeholder(placeholder),
        }
    }

    #[must_use]
    pub fn with_value(self, value: impl Into<String>) -> Self {
        Self { inner: self.inner.with_value(value) }
    }

    #[must_use]
    pub fn with_row(self, row: impl Into<String>) -> Self {
        Self { inner: self.inner.with_row(row) }
    }

    #[must_use]
    pub fn with_disabled(self, disabled: bool) -> Self {
        Self {
            inner: self.inner.with_disabled(disabled),
        }
    }

    #[must_use]
    pub fn with_read_only(self, read_only: bool) -> Self {
        Self {
            inner: self.inner.with_read_only(read_only),
        }
    }

    /// Attaches an [`AgentPolicy`], unconditionally preserving `secret: true`.
    #[must_use]
    pub fn with_policy(self, policy: AgentPolicy) -> Self {
        Self {
            inner: self.inner.with_policy(policy.with_secret(true)),
        }
    }

    #[must_use]
    pub fn register(&self, registry: &Registry) -> ComponentHandle {
        self.inner.register(registry)
    }

    #[must_use]
    pub fn register_child(&self, registry: &Registry, parent: &ComponentRef) -> ComponentHandle {
        self.inner.register_child(registry, parent)
    }

    #[must_use]
    pub fn value(&self) -> String {
        self.inner.value()
    }

    pub fn set_error(&self, error: Option<String>) {
        self.inner.set_error(error);
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.set_disabled(disabled);
    }

    pub fn set_value(&self, next: impl Into<String>, source: ChangeSource) -> String {
        self.inner.set_value(next, source)
    }

    pub fn clear(&self, source: ChangeSource) {
        self.inner.clear(source);
    }

    /// Copies the model's current text into a Rune [`TextEdit`] (e.g. after an agent mutation).
    pub fn sync_to_edit(&self, edit: &mut TextEdit) {
        self.inner.sync_to_edit(edit);
    }
}

impl ComponentAdapter for PasswordFieldModel {
    fn inspect(&self) -> ComponentSnapshot {
        let mut snap = self.inner.inspect();
        snap.kind = ComponentKind::PasswordField;
        snap.policy.secret = true;
        snap
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        self.inner.invoke(action, args, source)
    }
}

/// Renders a [`TextFieldModel`] with [`field`] + [`rune_kit::TextInput`].
#[must_use]
pub fn text_input<S: 'static>(model: &TextFieldModel, edit: &TextEdit, kit: &Kit, lens: impl for<'a> Fn(&'a mut S) -> &'a mut TextEdit + Copy + 'static) -> El {
    render_text_input(model, edit, kit, false, lens)
}

/// Renders a [`PasswordFieldModel`] with `.secure()` masking and type-level `secret: true`.
#[must_use]
pub fn password_input<S: 'static>(model: &PasswordFieldModel, edit: &TextEdit, kit: &Kit, lens: impl for<'a> Fn(&'a mut S) -> &'a mut TextEdit + Copy + 'static) -> El {
    render_text_input(&model.inner, edit, kit, true, lens)
}

fn render_text_input<S: 'static>(model: &TextFieldModel, edit: &TextEdit, kit: &Kit, force_secure: bool, lens: impl for<'a> Fn(&'a mut S) -> &'a mut TextEdit + Copy + 'static) -> El {
    let (id, label, description, placeholder, password, disabled, read_only, error) = {
        let state = model.inner.lock();
        (
            state.id.clone(),
            state.label.clone(),
            state.description.clone(),
            state.placeholder.clone(),
            state.password || force_secure,
            state.disabled,
            state.read_only,
            state.error.clone(),
        )
    };
    let m = model.clone();

    let mut input = KitTextInput::new(edit)
        .label(label.clone())
        .placeholder(placeholder)
        .width(None)
        .invalid(error.is_some())
        .read_only(read_only);
    if password {
        input = input.secure();
    }
    if disabled {
        input = input.state(State::Disabled);
    } else {
        input = input.on_edit(lens).on_change(move |s: &mut S, _tx: &mut Tx| {
            let current = lens(s).text.clone();
            m.set_value(current, ChangeSource::Keyboard);
        });
    }

    field(label, description.as_deref(), error.as_deref(), input.build(kit), kit).key(id)
}

/// Renders a [`ui_sdk::OtpInput`] as segmented digit cells (masked for `secret: true`).
#[must_use]
pub fn otp_input<S: 'static>(model: &OtpInput, kit: &Kit) -> El {
    let snap = model.inspect();
    let id = snap.id;
    let label = snap.label.unwrap_or_else(|| "Code".to_owned());
    let disabled = snap.disabled;
    let error = snap.error;
    let slots = model.slots();
    let cursor = model.cursor();
    let len = model.length();

    let mut cells = row().gap(8.0).center_y();
    for (idx, digit) in slots.iter().enumerate() {
        let active = !disabled && idx == cursor;
        let border_color = if error.is_some() {
            kit.c.danger.fg
        } else if active {
            kit.c.border_focus
        } else {
            kit.c.border_base
        };
        let display = if digit.is_some() { "•" } else { "" };
        let m_click = model.clone();
        let mut cell = el()
            .key(format!("slot-{idx}"))
            .size(36.0, 40.0)
            .center()
            .radius(kit.radius.md)
            .fill(if disabled { kit.c.surface_disabled } else { kit.c.bg_base })
            .border(if active { 1.5 } else { 1.0 }, border_color)
            .child(text(display).font(kit.ty.mono).color(kit.c.text_base));
        if !disabled {
            cell = cell.on_press(move |_s: &mut S| {
                m_click.set_cursor(idx);
            });
        }
        cells = cells.child(cell);
    }

    let m_key = model.clone();
    let mut group = cells.focusable(!disabled).disabled(disabled).label(label.clone());
    if !disabled {
        group = group.on_key(move |_s: &mut S, ev: &KeyEvent, _tx: &mut Tx| match &ev.key {
            Key::Text(txt) => {
                let digits: String = txt.chars().filter(char::is_ascii_digit).collect();
                if digits.len() == 1
                    && let Some(ch) = digits.chars().next()
                {
                    m_key.input_char_with_source(ch, ChangeSource::Keyboard)
                } else if !digits.is_empty() {
                    let _ = m_key.paste_with_source(&digits, ChangeSource::Keyboard);
                    true
                } else {
                    false
                }
            }
            Key::Backspace => m_key.backspace_with_source(ChangeSource::Keyboard),
            Key::Left => {
                m_key.set_cursor(m_key.cursor().saturating_sub(1));
                true
            }
            Key::Right => {
                m_key.set_cursor((m_key.cursor() + 1).min(len.saturating_sub(1)));
                true
            }
            _ => false,
        });
    }

    field(label, None, error.as_deref(), group, kit).key(id)
}

/// Renders a [`ui_sdk::NumberInput`] with decrement (`−`), value readout, and increment (`+`).
#[must_use]
pub fn number_input<S: 'static>(model: &NumberInput, kit: &Kit) -> El {
    let snap = model.inspect();
    let id = snap.id;
    let label = snap.label.unwrap_or_else(|| "Number".to_owned());
    let disabled = snap.disabled || snap.read_only;
    let val = model.value();
    let min = model.min();
    let max = model.max();

    let at_min = disabled || min.is_some_and(|lo| val.is_some_and(|v| v <= lo));
    let at_max = disabled || max.is_some_and(|hi| val.is_some_and(|v| v >= hi));

    let m_dec = model.clone();
    let mut dec_btn = Button::new("−").variant(ButtonVariant::Outline).control_size(ControlSize::Regular);
    if at_min {
        dec_btn = dec_btn.state(State::Disabled);
    } else {
        dec_btn = dec_btn.on_press(move |_s: &mut S| {
            let _ = m_dec.decrement(ChangeSource::Mouse);
        });
    }

    let m_inc = model.clone();
    let mut inc_btn = Button::new("+").variant(ButtonVariant::Outline).control_size(ControlSize::Regular);
    if at_max {
        inc_btn = inc_btn.state(State::Disabled);
    } else {
        inc_btn = inc_btn.on_press(move |_s: &mut S| {
            let _ = m_inc.increment(ChangeSource::Mouse);
        });
    }

    let formatted = val.map_or_else(
        || "—".to_owned(),
        |v| {
            if v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v:.2}") }
        },
    );

    let m_key = model.clone();
    let mut readout = el()
        .key("value")
        .min_w(84.0)
        .h(28.0)
        .px(10.0)
        .center()
        .radius(kit.radius.md)
        .fill(if disabled { kit.c.surface_disabled } else { kit.c.bg_base })
        .border(1.0, kit.c.border_base)
        .focusable(!disabled)
        .disabled(disabled)
        .child(text(formatted).font(kit.ty.mono).color(kit.c.text_base));

    if !disabled {
        readout = readout.on_key(move |_s: &mut S, ev: &KeyEvent, _tx: &mut Tx| match ev.key {
            Key::Up => {
                let _ = m_key.increment(ChangeSource::Keyboard);
                true
            }
            Key::Down => {
                let _ = m_key.decrement(ChangeSource::Keyboard);
                true
            }
            Key::Backspace | Key::Delete => {
                m_key.clear(ChangeSource::Keyboard);
                true
            }
            _ => false,
        });
    }

    let control = row().gap(6.0).center_y().child(dec_btn.build(kit).key("dec")).child(readout).child(inc_btn.build(kit).key("inc"));

    field(label, None, snap.error.as_deref(), control, kit).key(id)
}
