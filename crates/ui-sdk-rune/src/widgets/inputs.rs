use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use parking_lot::Mutex;
use rune::{El, Key, KeyEvent, TextEdit, Tx, col, el, row, text};
use rune_kit::{ButtonVariant, ControlSize, Field, FieldMetrics, Kit, State, TextInput as KitTextInput};
use serde_json::Value;
use ui_sdk::{AgentPolicy, ChangeSource, ComponentAdapter, ComponentHandle, ComponentKind, ComponentRef, ComponentSnapshot, NumberInput, OtpInput, Registry, SdkError};

use super::Binding;
use super::chrome::{self, InputShellSpec, TxHandler, button_label_text, render_styled_button};

/// Wraps a control in a labelled form field with optional description and inline error text.
#[must_use]
pub fn field(label: impl Into<String>, description: Option<&str>, error: Option<&str>, control: El, kit: &Kit) -> El {
    let mut f = Field::new().label(label).control(control);
    if let Some(desc) = description
        && !desc.is_empty()
    {
        f = f.prefix(desc);
    }
    let built = f.build(kit).shrink().min_w(0.0);
    if let Some(err) = error
        && !err.is_empty()
    {
        col()
            .w_full()
            .shrink()
            .min_w(0.0)
            .gap(4.0)
            .items_start()
            .child(built)
            .child(text(err.to_owned()).font(kit.ty.small).color(kit.c.danger.fg))
    } else {
        built
    }
}

fn field_without_label(error: Option<&str>, control: El, kit: &Kit) -> El {
    let mut column = col().w_full().shrink().min_w(0.0).gap(4.0).items_start().child(control);
    if let Some(err) = error.filter(|err| !err.is_empty()) {
        column = column.child(text(err.to_owned()).font(kit.ty.small).color(kit.c.danger.fg));
    }
    column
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

type TextSubmitHandler<S> = Box<dyn Fn(&mut S, &mut Tx) + 'static>;

/// Optional inline adornments and Enter-to-submit callback for [`text_input_with_options`] and
/// [`password_input_with_options`].
pub struct TextInputOptions<S = ()> {
    pub prefix: Option<String>,
    pub suffix: Option<String>,
    pub hidden_label: bool,
    on_submit: Option<TextSubmitHandler<S>>,
}

impl<S> Default for TextInputOptions<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> fmt::Debug for TextInputOptions<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TextInputOptions")
            .field("prefix", &self.prefix)
            .field("suffix", &self.suffix)
            .field("hidden_label", &self.hidden_label)
            .field("has_on_submit", &self.on_submit.is_some())
            .finish()
    }
}

impl<S> TextInputOptions<S> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            prefix: None,
            suffix: None,
            hidden_label: false,
            on_submit: None,
        }
    }

    /// Renders an inline leading adornment inside the input box (e.g. `"$"` for currency inputs).
    #[must_use]
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }

    /// Renders an inline trailing adornment inside the input box (e.g. `"%"` or `"USD"`).
    #[must_use]
    pub fn with_suffix(mut self, suffix: impl Into<String>) -> Self {
        self.suffix = Some(suffix.into());
        self
    }

    /// Keeps the model's label for assistive tech and agents but draws no label above the box, for
    /// a field whose row already says what it is (e.g. a rate beside its store's name).
    #[must_use]
    pub const fn with_hidden_label(mut self) -> Self {
        self.hidden_label = true;
        self
    }

    /// Invoked when the user presses Enter while this input is focused.
    ///
    /// Intercepts Enter ahead of any enclosing dialog's default button. Leave unset to let Enter
    /// fall through to an enclosing dialog's primary/default submit action.
    #[must_use]
    pub fn with_on_submit(mut self, handler: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.on_submit = Some(Box::new(handler));
        self
    }

    #[must_use]
    pub fn prefix(&self) -> Option<&str> {
        self.prefix.as_deref()
    }

    #[must_use]
    pub fn suffix(&self) -> Option<&str> {
        self.suffix.as_deref()
    }

    #[must_use]
    pub fn has_on_submit(&self) -> bool {
        self.on_submit.is_some()
    }
}

/// Renders a [`TextFieldModel`] with [`field`] + [`rune_kit::TextInput`].
#[must_use]
pub fn text_input<S: 'static>(model: &TextFieldModel, edit: &TextEdit, kit: &Kit, lens: impl for<'a> Fn(&'a mut S) -> &'a mut TextEdit + Copy + 'static) -> El {
    render_text_input(model, edit, kit, false, TextInputOptions::new(), lens)
}

/// Renders a [`TextFieldModel`] with optional inline prefix/suffix adornments and Enter submit hook.
#[must_use]
pub fn text_input_with_options<S: 'static>(
    model: &TextFieldModel,
    edit: &TextEdit,
    kit: &Kit,
    options: TextInputOptions<S>,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut TextEdit + Copy + 'static,
) -> El {
    render_text_input(model, edit, kit, false, options, lens)
}

/// Renders a [`PasswordFieldModel`] with `.secure()` masking and type-level `secret: true`.
#[must_use]
pub fn password_input<S: 'static>(model: &PasswordFieldModel, edit: &TextEdit, kit: &Kit, lens: impl for<'a> Fn(&'a mut S) -> &'a mut TextEdit + Copy + 'static) -> El {
    render_text_input(&model.inner, edit, kit, true, TextInputOptions::new(), lens)
}

/// Renders a [`PasswordFieldModel`] with `.secure()` masking, optional adornments, and Enter submit hook.
#[must_use]
pub fn password_input_with_options<S: 'static>(
    model: &PasswordFieldModel,
    edit: &TextEdit,
    kit: &Kit,
    options: TextInputOptions<S>,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut TextEdit + Copy + 'static,
) -> El {
    render_text_input(&model.inner, edit, kit, true, options, lens)
}

fn render_text_input<S: 'static>(
    model: &TextFieldModel,
    edit: &TextEdit,
    kit: &Kit,
    force_secure: bool,
    options: TextInputOptions<S>,
    lens: impl for<'a> Fn(&'a mut S) -> &'a mut TextEdit + Copy + 'static,
) -> El {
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
    let prefix = options.prefix.filter(|s| !s.is_empty());
    let suffix = options.suffix.filter(|s| !s.is_empty());
    let invalid = error.is_some();

    let mut input = KitTextInput::new(edit).label(label.clone()).placeholder(placeholder).width(None).invalid(invalid).read_only(read_only);
    if password {
        input = input.secure();
    }
    if let Some(sfx) = suffix {
        input = input.trailing(text(sfx).key("suffix").font(kit.ty.ui_compact).color(kit.c.text_muted).a11y_hidden());
    }
    if disabled {
        input = input.state(State::Disabled);
    } else {
        input = input.on_edit(lens).on_change(move |s: &mut S, _tx: &mut Tx| {
            let current = lens(s).text.clone();
            m.set_value(current, ChangeSource::Keyboard);
        });
        if !read_only && let Some(on_submit) = options.on_submit {
            input = input.on_submit(move |s: &mut S, tx: &mut Tx| on_submit(s, tx));
        }
    }

    let metrics = kit.metrics.field.unwrap_or_else(|| FieldMetrics::kit(kit));
    let style = kit.ty.ui_compact;
    let height = metrics.height.max(style.line_px() + 12.0);
    let focused = edit.focused && !disabled;
    let red_prefix = invalid && !disabled && kit.invalid_text;

    let prefix_el = prefix.map(|pfx| {
        let prefix_color = if red_prefix { kit.c.danger.fg } else { kit.c.text_muted };
        let mut el_pfx = text(pfx).key("prefix").font(style).color(prefix_color).a11y_hidden();
        if disabled {
            el_pfx = el_pfx.layer_opacity(0.5);
        }
        el_pfx
    });
    let shell_key = if prefix_el.is_some() { "adorned-input" } else { "input-shell" };
    let inner = input.plain().height(height).build(kit);
    let control = chrome::wrap_input_shell(
        InputShellSpec {
            key: shell_key,
            height,
            radius: metrics.radius,
            padding_x: metrics.padding_x,
            focused,
            invalid,
            disabled,
        },
        inner,
        prefix_el,
        kit,
    );

    if options.hidden_label {
        return field_without_label(error.as_deref(), control, kit).key(id);
    }
    field(label, description.as_deref(), error.as_deref(), control, kit).key(id)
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
        let border_color = if disabled {
            chrome::input_disabled_border(kit)
        } else if error.is_some() {
            kit.c.danger.fg
        } else if active {
            kit.c.border_focus
        } else {
            chrome::input_border(kit)
        };
        let display = if digit.is_some() { "•" } else { "" };
        let m_click = model.clone();
        let mut cell = el()
            .key(format!("slot-{idx}"))
            .size(36.0, 40.0)
            .center()
            .radius(kit.radius.md)
            .fill(if disabled { chrome::input_disabled_surface(kit) } else { chrome::input_surface(kit) })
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

    let dec_on_press: Option<TxHandler<S>> = if at_min {
        None
    } else {
        let m_dec = model.clone();
        Some(Box::new(move |_s: &mut S, tx: &mut Tx| {
            let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
            let _ = m_dec.decrement(source);
        }))
    };
    let dec_btn = render_styled_button::<S>(
        "Decrement".to_owned(),
        |font, ink| button_label_text("−".to_owned(), font, ink),
        kit,
        ButtonVariant::Outline,
        ControlSize::Regular,
        at_min,
        dec_on_press,
    )
    .key("dec");

    let inc_on_press: Option<TxHandler<S>> = if at_max {
        None
    } else {
        let m_inc = model.clone();
        Some(Box::new(move |_s: &mut S, tx: &mut Tx| {
            let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
            let _ = m_inc.increment(source);
        }))
    };
    let inc_btn = render_styled_button::<S>(
        "Increment".to_owned(),
        |font, ink| button_label_text("+".to_owned(), font, ink),
        kit,
        ButtonVariant::Outline,
        ControlSize::Regular,
        at_max,
        inc_on_press,
    )
    .key("inc");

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
        .fill(if disabled { chrome::input_disabled_surface(kit) } else { chrome::input_surface(kit) })
        .border(1.0, if disabled { chrome::input_disabled_border(kit) } else { chrome::input_border(kit) })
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

    let control = row().gap(6.0).center_y().child(dec_btn).child(readout).child(inc_btn);

    field(label, None, snap.error.as_deref(), control, kit).key(id)
}

#[cfg(test)]
mod tests {
    use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, TextEdit, col};
    use rune_kit::Kit;

    use super::{PasswordFieldModel, TextFieldModel, TextInputOptions, password_input_with_options, text_input_with_options};

    struct InputTestState {
        price: TextFieldModel,
        price_edit: TextEdit,
        tax: TextFieldModel,
        tax_edit: TextEdit,
        secret: PasswordFieldModel,
        secret_edit: TextEdit,
        price_submits: usize,
        secret_submits: usize,
    }

    fn input_view(state: &InputTestState, _cx: &mut Cx<InputTestState>) -> El {
        let kit = Kit::neutral(true);
        col()
            .w_full()
            .padding(16.0)
            .gap(12.0)
            .child(text_input_with_options(
                &state.price,
                &state.price_edit,
                &kit,
                TextInputOptions::new().with_prefix("$").with_suffix("USD").with_on_submit(|s: &mut InputTestState, _| {
                    s.price_submits += 1;
                }),
                |s: &mut InputTestState| &mut s.price_edit,
            ))
            .child(text_input_with_options(
                &state.tax,
                &state.tax_edit,
                &kit,
                TextInputOptions::new().with_suffix("%"),
                |s: &mut InputTestState| &mut s.tax_edit,
            ))
            .child(password_input_with_options(
                &state.secret,
                &state.secret_edit,
                &kit,
                TextInputOptions::new().with_on_submit(|s: &mut InputTestState, _| {
                    s.secret_submits += 1;
                }),
                |s: &mut InputTestState| &mut s.secret_edit,
            ))
    }

    #[test]
    fn text_input_options_prefix_suffix_and_enter_submit() {
        let opts = TextInputOptions::<()>::new().with_prefix("$").with_suffix("USD").with_on_submit(|_, _| {});
        assert_eq!(opts.prefix(), Some("$"));
        assert_eq!(opts.suffix(), Some("USD"));
        assert!(opts.has_on_submit());

        let state = InputTestState {
            price: TextFieldModel::new("target-price", "Target price").with_value("199.99"),
            price_edit: TextEdit::new("199.99"),
            tax: TextFieldModel::new("tax-rate", "Tax rate").with_value("8.25"),
            tax_edit: TextEdit::new("8.25"),
            secret: PasswordFieldModel::new("vault-secret", "Vault password"),
            secret_edit: TextEdit::new(""),
            price_submits: 0,
            secret_submits: 0,
        };

        let mut rt = Runtime::new(state, input_view, (480.0, 320.0), Env::new(true, 1.0));
        rt.frame(0.0);

        // Prefix and suffix adornments are laid out inside the adorned input box.
        let Some((adorned_rect, _)) = rt.presented("adorned-input") else {
            panic!("expected adorned-input box for prefixed text input");
        };
        let Some((prefix_rect, _)) = rt.presented("prefix") else {
            panic!("expected inline prefix adornment");
        };
        assert!(
            prefix_rect[0] >= adorned_rect[0] && prefix_rect[0] + prefix_rect[2] <= adorned_rect[0] + adorned_rect[2],
            "prefix must sit inside adorned box: prefix={prefix_rect:?}, adorned={adorned_rect:?}"
        );

        // Clicking on the "$" prefix focuses the inner editor via role("textbox") press routing.
        let Some((px, py)) = rt.find("prefix") else {
            panic!("expected prefix hit coordinates");
        };
        rt.pointer_down(px, py);
        rt.pointer_up(px, py);
        rt.frame(0.0);
        assert!(rt.state.price_edit.focused, "clicking prefix adornment should focus inner editor");

        // Pressing Enter invokes the input's on_submit handler.
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(rt.state.price_submits, 1);

        // Clicking the password field and pressing Enter invokes password_input_with_options's on_submit.
        let Some((sx, sy)) = rt.find("vault-secret") else {
            panic!("expected vault-secret field coordinates");
        };
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.0);
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(rt.state.secret_submits, 1);
    }

    #[test]
    fn dark_inputs_and_prefixed_fields_stay_bordered_without_flex_right_clipping() {
        use rune::row;

        use crate::widgets::chrome;

        let dark = Kit::neutral(true);
        assert!(chrome::input_border(&dark).a >= 0.16, "dark input border must be clearly visible");

        struct FlexRowState {
            left: TextFieldModel,
            left_edit: TextEdit,
            right: TextFieldModel,
            right_edit: TextEdit,
        }

        fn flex_view(state: &FlexRowState, _cx: &mut Cx<FlexRowState>) -> El {
            let kit = Kit::neutral(true);
            row()
                .key("flex-row")
                .w(360.0)
                .gap(12.0)
                .child(text_input_with_options(
                    &state.left,
                    &state.left_edit,
                    &kit,
                    TextInputOptions::new().with_prefix("$"),
                    |s: &mut FlexRowState| &mut s.left_edit,
                ))
                .child(text_input_with_options(
                    &state.right,
                    &state.right_edit,
                    &kit,
                    TextInputOptions::new().with_suffix("qty"),
                    |s: &mut FlexRowState| &mut s.right_edit,
                ))
        }

        let state = FlexRowState {
            left: TextFieldModel::new("flex-left", "Price").with_value("499.00"),
            left_edit: TextEdit::new("499.00"),
            right: TextFieldModel::new("flex-right", "Limit").with_value("4"),
            right_edit: TextEdit::new("4"),
        };

        let mut rt = Runtime::new(state, flex_view, (420.0, 160.0), Env::new(true, 1.0));
        rt.frame(0.0);

        let Some((row_rect, _)) = rt.presented("flex-row") else {
            panic!("expected flex-row");
        };
        let Some((adorned_rect, _)) = rt.presented("adorned-input") else {
            panic!("expected adorned-input");
        };
        let Some((shell_rect, _)) = rt.presented("input-shell") else {
            panic!("expected input-shell");
        };

        assert!(
            adorned_rect[0] + adorned_rect[2] <= row_rect[0] + row_rect[2] + 0.5,
            "prefixed input must not overflow flex row right edge: adorned={adorned_rect:?}, row={row_rect:?}"
        );
        assert!(
            shell_rect[0] + shell_rect[2] <= row_rect[0] + row_rect[2] + 0.5,
            "plain input must not overflow flex row right edge: shell={shell_rect:?}, row={row_rect:?}"
        );
    }

    struct LabelState {
        shown: TextFieldModel,
        shown_edit: TextEdit,
        hidden: TextFieldModel,
        hidden_edit: TextEdit,
    }

    fn label_view(state: &LabelState, _cx: &mut Cx<LabelState>) -> El {
        let kit = Kit::neutral(false);
        col()
            .w_full()
            .padding(16.0)
            .gap(12.0)
            .child(text_input_with_options::<LabelState>(
                &state.shown,
                &state.shown_edit,
                &kit,
                TextInputOptions::new().with_suffix("%"),
                |s| &mut s.shown_edit,
            ))
            .child(text_input_with_options::<LabelState>(
                &state.hidden,
                &state.hidden_edit,
                &kit,
                TextInputOptions::new().with_suffix("%").with_hidden_label(),
                |s| &mut s.hidden_edit,
            ))
    }

    #[test]
    fn a_hidden_label_draws_only_the_box() {
        let state = LabelState {
            shown: TextFieldModel::new("rate-shown", "Cash back at Amazon"),
            shown_edit: TextEdit::new(""),
            hidden: TextFieldModel::new("rate-hidden", "Cash back at Amazon"),
            hidden_edit: TextEdit::new(""),
        };
        let mut rt = Runtime::new(state, label_view, (480.0, 240.0), Env::new(false, 1.0));
        rt.frame(0.0);
        let (Some((shown, _)), Some((hidden, _))) = (rt.presented("rate-shown"), rt.presented("rate-hidden")) else {
            panic!("expected both fields laid out");
        };
        assert!(hidden[3] < shown[3], "no label row above the box: hidden={hidden:?}, shown={shown:?}");
    }
}
