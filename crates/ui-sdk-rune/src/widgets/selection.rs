use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use rune::{El, TextEdit, Tx, col, el, row, text};
use rune_kit::{
    Checkbox, Field, Kit, RadioGroup as KitRadioGroup, RadioItem as KitRadioItem, SegmentedControl as KitSegmented, Select as KitSelect, SelectAppearance, Spinner, State, Switch as KitSwitch,
    TextInput as KitTextInput,
};
use serde_json::Value;
use ui_sdk::{
    AgentPolicy, Autocomplete, ChangeSource, ComponentAdapter, ComponentHandle, ComponentKind, ComponentRef, ComponentSnapshot, RadioGroup, Registry, SdkError, SegmentedControl, Select, Switch,
    ToggleGroup,
};

use super::Binding;

struct CheckboxState {
    id: String,
    label: String,
    description: Option<String>,
    row: Option<String>,
    checked: bool,
    disabled: bool,
    policy: AgentPolicy,
    binding: Option<Binding>,
}

/// Synchronized checkbox model backed by [`ui_sdk::Registry`] and rendered with [`rune_kit::Checkbox`].
#[derive(Clone)]
pub struct CheckboxModel {
    inner: Arc<Mutex<CheckboxState>>,
}

impl CheckboxModel {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, initial_checked: bool) -> Self {
        Self {
            inner: Arc::new(Mutex::new(CheckboxState {
                id: id.into(),
                label: label.into(),
                description: None,
                row: None,
                checked: initial_checked,
                disabled: false,
                policy: AgentPolicy::default(),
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
    pub fn checked(&self) -> bool {
        self.inner.lock().checked
    }

    pub fn set_disabled(&self, disabled: bool) {
        self.inner.lock().disabled = disabled;
    }

    pub fn set_checked(&self, checked: bool, source: ChangeSource) -> bool {
        let (prev, binding) = {
            let mut state = self.inner.lock();
            if state.disabled {
                return state.checked;
            }
            let prev = state.checked;
            state.checked = checked;
            (prev, state.binding.clone())
        };
        if prev != checked
            && let Some(binding) = binding
        {
            binding.emit("checked", Value::Bool(checked), Value::Bool(prev), "set-checked", source);
        }
        checked
    }

    pub fn toggle(&self, source: ChangeSource) -> bool {
        let target = !self.checked();
        self.set_checked(target, source)
    }
}

impl ComponentAdapter for CheckboxModel {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let mut map = BTreeMap::new();
        map.insert("checked".to_owned(), Value::Bool(state.checked));
        ComponentSnapshot {
            kind: ComponentKind::Checkbox,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            row: state.row.clone(),
            state: map,
            state_keys: vec!["checked".to_owned()],
            disabled: state.disabled,
            actions: vec!["setChecked".to_owned(), "toggle".to_owned()],
            policy: state.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        match action {
            "setChecked" => {
                let checked = args
                    .first()
                    .and_then(Value::as_bool)
                    .ok_or_else(|| SdkError::InvalidArgument("setChecked takes true or false.".to_owned()))?;
                Ok(Value::Bool(self.set_checked(checked, source)))
            }
            "toggle" => Ok(Value::Bool(self.toggle(source))),
            other => Err(SdkError::UnsupportedAction(format!("checkbox does not support {other}."))),
        }
    }
}

/// Renders a [`CheckboxModel`] using [`rune_kit::Checkbox`].
#[must_use]
pub fn checkbox<S: 'static>(model: &CheckboxModel, kit: &Kit) -> El {
    let (id, label, desc, checked, disabled) = {
        let state = model.inner.lock();
        (state.id.clone(), state.label.clone(), state.description.clone(), state.checked, state.disabled)
    };
    let m = model.clone();

    let mut cb = Checkbox::new(checked).label(label);
    if let Some(desc) = desc {
        cb = cb.description(desc);
    }
    if disabled {
        cb = cb.state(State::Disabled);
    } else {
        cb = cb.on_toggle(move |_s: &mut S| {
            m.toggle(ChangeSource::Mouse);
        });
    }
    cb.build(kit).key(id)
}

/// Renders a [`ui_sdk::Switch`] using [`rune_kit::Switch`].
#[must_use]
pub fn switch<S: 'static>(model: &Switch, kit: &Kit) -> El {
    let id = model.id();
    let label = model.label();
    let words = model.words();
    let description = model.description();
    let checked = model.checked();
    let disabled = model.is_disabled();
    let m = model.clone();

    let mut sw = KitSwitch::new(checked);
    match words {
        None => {
            sw = sw.label(label);
        }
        Some(None) => {
            sw = sw.label(label).hide_label();
        }
        Some(Some(display_words)) => {
            sw = sw.label(display_words);
        }
    }
    if let Some(desc) = description {
        sw = sw.description(desc);
    }
    if disabled {
        sw = sw.state(State::Disabled);
    } else {
        sw = sw.on_toggle(move |_s: &mut S| {
            m.toggle(ChangeSource::Mouse);
        });
    }
    sw.build(kit).key(id)
}

/// Renders a [`ui_sdk::SegmentedControl`] with [`rune_kit::SegmentedControl`].
#[must_use]
pub fn segmented_control<S: 'static>(model: &SegmentedControl, kit: &Kit) -> El {
    let snap = model.inspect();
    let id = snap.id;
    let label = snap.label.unwrap_or_else(|| "Mode".to_owned());
    let disabled = snap.disabled;
    let items = model.items();
    let current = model.value();

    let labels: Vec<String> = items.iter().map(|it| it.label.clone()).collect();
    let selected = current.as_deref().and_then(|v| items.iter().position(|it| it.value == v));

    let mut seg = KitSegmented::new(&labels, selected).label(label.clone()).fit();
    for (idx, item) in items.iter().enumerate() {
        if disabled || item.disabled {
            seg = seg.segment_state(idx, State::Disabled);
        }
    }

    if !disabled {
        let m = model.clone();
        let values: Vec<String> = items.into_iter().map(|it| it.value).collect();
        seg = seg.on_pick(move |_s: &mut S, idx: usize, _tx: &mut Tx| {
            if let Some(val) = values.get(idx) {
                let _ = m.select(val, ChangeSource::Mouse);
            }
        });
    }

    Field::new().label(label).control(seg.build(kit)).build(kit).key(id)
}

/// Renders a [`ui_sdk::Select`] using [`rune_kit::Select`], pushing open popups into `overlays`.
#[must_use]
pub fn select<S: 'static>(model: &Select, kit: &Kit, overlays: &mut Vec<El>) -> El {
    let snap = model.inspect();
    let id = snap.id;
    let label = snap.label.unwrap_or_else(|| "Select".to_owned());
    let disabled = snap.disabled;
    let options = model.options();
    let open = model.is_open();
    let current_val = model.value();

    let labels: Vec<String> = options.iter().map(|opt| opt.label.clone()).collect();
    let current_label = current_val.as_deref().and_then(|v| options.iter().find(|opt| opt.value == v).map(|opt| opt.label.as_str()));

    let mut sel = KitSelect::new(id.clone(), &labels)
        .appearance(SelectAppearance::Field)
        .fill()
        .label(label.clone())
        .placeholder("Choose…")
        .current(current_label)
        .open(open);

    if disabled {
        sel = sel.state(State::Disabled);
    } else {
        let m_toggle = model.clone();
        let m_close = model.clone();
        let m_choose = model.clone();
        sel = sel
            .on_toggle(move |_s: &mut S| {
                m_toggle.set_open(!m_toggle.is_open(), ChangeSource::Mouse);
            })
            .on_close(move |_s: &mut S| {
                m_close.set_open(false, ChangeSource::Mouse);
            })
            .on_choose(move |_s: &mut S, chosen: &str, _tx: &mut Tx| {
                let _ = m_choose.select(chosen, ChangeSource::Mouse);
            });
    }

    let trigger = sel.build(kit, overlays);
    Field::new().label(label).control(trigger).build(kit).key(id)
}

/// Renders a [`ui_sdk::Autocomplete`] with a [`rune_kit::TextInput`] and dropdown list of filtered
/// options pushed onto `overlays` when open.
#[must_use]
pub fn autocomplete<S: 'static>(model: &Autocomplete, edit: &TextEdit, kit: &Kit, overlays: &mut Vec<El>, lens: impl for<'a> Fn(&'a mut S) -> &'a mut TextEdit + Copy + 'static) -> El {
    let snap = model.inspect();
    let id = snap.id;
    let label = snap.label.unwrap_or_else(|| "Search".to_owned());
    let disabled = snap.disabled;
    let open = model.is_open();
    let placeholder = snap.state.get("placeholder").and_then(Value::as_str).unwrap_or("Filter…").to_owned();

    let m_change = model.clone();
    let m_focus = model.clone();
    let mut input = KitTextInput::new(edit).label(label.clone()).placeholder(placeholder).width(None);
    if disabled {
        input = input.state(State::Disabled);
    } else {
        input = input
            .on_edit(lens)
            .on_focus_change(move |_s: &mut S, focused: bool, _tx: &mut Tx| {
                m_focus.set_open(focused, ChangeSource::Keyboard);
            })
            .on_change(move |s: &mut S, _tx: &mut Tx| {
                let q = lens(s).text.clone();
                m_change.set_query(q, ChangeSource::Keyboard);
                m_change.set_open(true, ChangeSource::Keyboard);
            });
    }

    if open && !disabled {
        let filtered = model.filtered_options();
        let mut list = col()
            .key(format!("{id}-popup"))
            .w(280.0)
            .padding(4.0)
            .gap(2.0)
            .radius(kit.radius.md)
            .fill(kit.c.layer_01)
            .border(1.0, kit.c.border_base);

        if filtered.is_empty() {
            list = list.child(el().px(10.0).py(6.0).child(text("No matches").font(kit.ty.small).color(kit.c.text_muted)));
        } else {
            for item in filtered.into_iter().take(8) {
                let item_val = item.value.clone();
                let item_label = item.label.clone();
                let m_pick = model.clone();
                let mut item_row = row()
                    .key(format!("opt-{item_val}"))
                    .w_full()
                    .h(28.0)
                    .px(10.0)
                    .center_y()
                    .radius(kit.radius.sm)
                    .hover(kit.c.hover)
                    .child(text(item_label.clone()).font(kit.ty.ui).color(if item.disabled { kit.c.text_faint } else { kit.c.text_base }));
                if !item.disabled {
                    item_row = item_row.on_press(move |s: &mut S| {
                        if m_pick.select(&item_val, ChangeSource::Mouse).is_ok() {
                            lens(s).replace_text(item_label.clone());
                        }
                    });
                }
                list = list.child(item_row);
            }
        }
        overlays.push(list);
    }

    Field::new().label(label).control(input.build(kit)).build(kit).key(id)
}

/// Renders a [`ui_sdk::RadioGroup`] using [`rune_kit::RadioGroup`], displaying a spinner when an option is busy.
#[must_use]
pub fn radio_group<S: 'static>(model: &RadioGroup, kit: &Kit) -> El {
    let id = model.id();
    let label = model.label();
    let description = model.description();
    let disabled = model.is_disabled();
    let current = model.value();
    let busy = model.busy();
    let items = model.items();

    if busy.is_none() {
        let mut group = KitRadioGroup::new().label(label).disabled(disabled);
        if let Some(desc) = description {
            group = group.description(desc);
        }
        for item in items {
            let checked = current.as_deref() == Some(item.value.as_str());
            let mut radio = KitRadioItem::new(item.label, checked);
            if let Some(desc) = item.description {
                radio = radio.description(desc);
            }
            if disabled || item.disabled {
                radio = radio.state(State::Disabled);
            } else {
                let m = model.clone();
                let val = item.value;
                radio = radio.on_select(move |_s: &mut S| {
                    let _ = m.select(&val, ChangeSource::Mouse);
                });
            }
            group = group.item(radio);
        }
        return group.build(kit).key(id);
    }

    // Busy row mode: render list with inline Spinner on the busy option while dimming sibling rows.
    let mut list = col().key(id).role("radiogroup").label(label.clone()).gap(8.0).w_full();
    list = list.child(text(label).font(kit.ty.small).color(kit.c.text_faint));
    if let Some(desc) = description {
        list = list.child(text(desc).font(kit.ty.small).color(kit.c.text_muted));
    }
    for item in items {
        let is_busy = busy.as_deref() == Some(item.value.as_str());
        let checked = current.as_deref() == Some(item.value.as_str());
        let row_disabled = disabled || item.disabled || busy.is_some();

        let indicator = if is_busy {
            Spinner::new().size(14.0).color(kit.c.bg_accent).build(kit)
        } else {
            el().size(14.0, 14.0)
                .radius(7.0)
                .border(1.5, if checked { kit.c.bg_accent } else { kit.c.border_strong })
                .fill(if checked { kit.c.bg_accent } else { kit.c.bg_base })
        };

        let mut words = col()
            .gap(2.0)
            .child(text(item.label).font(kit.ty.ui).color(if row_disabled && !is_busy { kit.c.text_muted } else { kit.c.text_base }));
        if let Some(desc) = item.description {
            words = words.child(text(desc).font(kit.ty.small).color(kit.c.text_muted));
        }

        let item_row = row()
            .key(format!("radio-{}", item.value))
            .w_full()
            .gap(8.0)
            .center_y()
            .opacity(if !is_busy { 0.6 } else { 1.0 })
            .child(indicator)
            .child(words);
        list = list.child(item_row);
    }
    list
}

/// Visual appearance for [`toggle_chips`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToggleChipsLook {
    #[default]
    Chips,
    Tiles,
    Pills,
}

/// Renders a [`ui_sdk::ToggleGroup`] as interactive chips, tiles, or pills.
#[must_use]
pub fn toggle_chips<S: 'static>(model: &ToggleGroup, kit: &Kit, look: ToggleChipsLook) -> El {
    let id = model.id();
    let label = model.label();
    let disabled = model.is_disabled();
    let items = model.items();
    let selected = model.values();

    let mut container = row().w_full().flex_wrap().gap(6.0);
    for item in items {
        let pressed = selected.iter().any(|v| v == &item.value);
        let item_disabled = disabled || item.disabled;
        let radius = match look {
            ToggleChipsLook::Chips => 999.0,
            ToggleChipsLook::Tiles | ToggleChipsLook::Pills => kit.radius.md,
        };
        let (fill, border, fg) = if pressed {
            match look {
                ToggleChipsLook::Chips => (kit.c.bg_accent, kit.c.bg_accent, kit.c.text_contrast),
                ToggleChipsLook::Tiles | ToggleChipsLook::Pills => (kit.c.layer_02, kit.c.border_strong, kit.c.text_base),
            }
        } else {
            (kit.c.bg_base, kit.c.border_base, if item_disabled { kit.c.text_faint } else { kit.c.text_muted })
        };

        let mut chip = match look {
            ToggleChipsLook::Tiles => {
                let mut inner = col().gap(2.0).child(text(item.label.clone()).font(kit.ty.ui_medium).color(fg));
                if let Some(detail) = item.detail {
                    inner = inner.child(text(detail).font(kit.ty.small).color(kit.c.text_muted));
                }
                let mut tile = row().min_w(140.0).px(10.0).py(6.0).gap(8.0).center_y().child(inner);
                if let Some(count) = item.count {
                    tile = tile.child(text(count.to_string()).font(kit.ty.ui_medium).color(fg));
                }
                tile
            }
            ToggleChipsLook::Pills => {
                let dot = el().size(7.0, 7.0).radius(3.5).fill(if pressed { kit.c.bg_accent } else { kit.c.border_strong });
                let mut pill = row().h(28.0).px(10.0).gap(6.0).center_y().child(dot).child(text(item.label.clone()).font(kit.ty.small).color(fg));
                if let Some(hint) = item.hint {
                    pill = pill.child(text(format!("({hint})")).font(kit.ty.small).color(kit.c.text_muted));
                }
                pill
            }
            ToggleChipsLook::Chips => {
                let mut c = row().h(28.0).px(10.0).gap(6.0).center_y().child(text(item.label.clone()).font(kit.ty.small).color(fg));
                if let Some(count) = item.count {
                    c = c.child(text(count.to_string()).font(kit.ty.small).color(fg).opacity(0.7));
                }
                c
            }
        };

        chip = chip
            .key(format!("chip-{}", item.value))
            .role("button")
            .label(item.label)
            .radius(radius)
            .fill(fill)
            .border(1.0, border)
            .focusable(!item_disabled)
            .disabled(item_disabled);

        if item_disabled {
            chip = chip.opacity(0.45);
        } else {
            let m = model.clone();
            let val = item.value;
            chip = chip.hover(kit.c.hover).on_press(move |_s: &mut S| {
                let _ = m.toggle(&val, ChangeSource::Mouse);
            });
        }

        container = container.child(chip);
    }

    Field::new().label(label).control(container).build(kit).key(id)
}
