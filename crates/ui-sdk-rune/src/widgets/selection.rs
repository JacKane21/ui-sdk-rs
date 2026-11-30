use std::collections::BTreeMap;
use std::sync::Arc;

use parking_lot::Mutex;
use rune::{El, TextEdit, TextStyle, Tx, col, el, row, text};
use rune_kit::{
    Checkbox, Field, FieldMetrics, Kit, RadioGroup as KitRadioGroup, RadioItem as KitRadioItem, SegmentedMetrics, Select as KitSelect, SelectAppearance, Spinner, State, TextInput as KitTextInput,
};
use serde_json::Value;
use ui_sdk::{
    AgentPolicy, Autocomplete, ChangeSource, ComponentAdapter, ComponentHandle, ComponentKind, ComponentRef, ComponentSnapshot, RadioGroup, Registry, SdkError, SegmentedControl, Select, Switch,
    ToggleGroup,
};

use super::Binding;
use super::chrome::{self, InputShellSpec};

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

const SWITCH_TRACK_W: f32 = 34.0;
const SWITCH_TRACK_H: f32 = 20.0;
const SWITCH_THUMB_SIZE: f32 = 16.0;
const SWITCH_INSET: f32 = 2.0;

/// Renders a [`ui_sdk::Switch`] with a crisp, solid circular thumb and high-contrast OFF vs ON
/// track distinction in both light and dark modes.
#[must_use]
pub fn switch<S: 'static>(model: &Switch, kit: &Kit) -> El {
    let id = model.id();
    let label = model.label();
    let words = model.words();
    let description = model.description();
    let checked = model.checked();
    let disabled = model.is_disabled();
    let palette = chrome::switch_palette(kit, checked);

    let thumb_x = if checked { SWITCH_TRACK_W - SWITCH_INSET - SWITCH_THUMB_SIZE } else { SWITCH_INSET };
    let mut thumb = el()
        .key("thumb")
        .size(SWITCH_THUMB_SIZE, SWITCH_THUMB_SIZE)
        .absolute(thumb_x, SWITCH_INSET)
        .radius(SWITCH_THUMB_SIZE * 0.5)
        .fill(palette.thumb_fill)
        .motion(kit.motion.control);
    if let Some(border) = palette.thumb_border {
        thumb = thumb.border(0.5, border);
    }
    if let Some(shadow) = palette.thumb_shadow {
        thumb = thumb.box_shadow(shadow);
    }

    let mut track = el()
        .key("control")
        .size(SWITCH_TRACK_W, SWITCH_TRACK_H)
        .radius(SWITCH_TRACK_H * 0.5)
        .fill(palette.track_fill)
        .border(1.0, palette.track_border)
        .focus_ring(2.0, 2.0, kit.c.border_focus)
        .motion(kit.motion.control)
        .child(thumb)
        .a11y_hidden();

    if !disabled {
        track = track.hover(palette.hover_overlay);
    } else {
        track = track.layer_opacity(0.45);
    }

    let visible_label = match words {
        None => Some(label.clone()),
        Some(None) => None,
        Some(Some(display_words)) => Some(display_words),
    };

    let mut root = row().key(id).role("switch").label(label).checked(checked).gap(8.0).center_y().focusable(!disabled).disabled(disabled);

    if let Some(desc) = &description {
        root = root.description(desc.clone());
    }

    if visible_label.is_some() || description.is_some() {
        let mut copy = col().gap(2.0).shrink().min_w(0.0).a11y_hidden();
        if let Some(vis) = visible_label {
            copy = copy.child(text(vis).key("label").font(kit.ty.ui).color(if disabled { kit.c.text_muted } else { kit.c.text_base }));
        }
        if let Some(desc) = description {
            copy = copy.child(text(desc).key("description").font(kit.ty.small).color(kit.c.text_muted));
        }
        root = root.child(copy);
    }

    root = root.child(track);

    if !disabled {
        let m = model.clone();
        root = root.on_press_tx(move |_s: &mut S, tx: &mut Tx| {
            let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
            m.toggle(source);
        });
    }
    root
}

/// Visual layout options for [`segmented_control_with_options`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SegmentedOptions {
    /// Omits the visible `Field` label row above the segmented control while preserving the
    /// accessible and agent-bridge name on the control.
    pub hide_label: bool,
    /// Stretches the segmented control to fill its container width with equal-width segments.
    pub full_width: bool,
}

impl SegmentedOptions {
    #[must_use]
    pub const fn new() -> Self {
        Self { hide_label: false, full_width: false }
    }

    #[must_use]
    pub const fn with_hide_label(mut self, hide_label: bool) -> Self {
        self.hide_label = hide_label;
        self
    }

    #[must_use]
    pub const fn with_full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }
}

/// Renders a [`ui_sdk::SegmentedControl`] with a labelled `Field` wrapper and compact fit width.
#[must_use]
pub fn segmented_control<S: 'static>(model: &SegmentedControl, kit: &Kit) -> El {
    segmented_control_with_options::<S>(model, kit, SegmentedOptions::new())
}

/// Renders a [`ui_sdk::SegmentedControl`] with configurable label visibility and width behavior,
/// using a recessed track and an elevated active pill in both light and dark modes.
#[must_use]
pub fn segmented_control_with_options<S: 'static>(model: &SegmentedControl, kit: &Kit, options: SegmentedOptions) -> El {
    let snap = model.inspect();
    let id = snap.id;
    let label = snap.label.unwrap_or_else(|| "Mode".to_owned());
    let disabled = snap.disabled;
    let items = model.items();
    let current = model.value();

    let n = items.len().max(1);
    let selected = current.as_deref().and_then(|v| items.iter().position(|it| it.value == v));
    let palette = chrome::segmented_palette(kit);
    let custom_metrics = kit.metrics.segmented;
    let height = custom_metrics.map_or(30.0, |m| if m.height.is_finite() && m.height > 0.0 { m.height } else { 30.0 });
    let padding_x = custom_metrics.map_or_else(|| SegmentedMetrics::kit(kit).padding_x, |m| m.padding_x.max(6.0));
    let inset = custom_metrics.map_or(3.0, |m| if m.inset > 0.0 { m.inset } else { 3.0 }).min(height * 0.25);
    let gap = custom_metrics.map_or(2.0, |m| if m.gap > 0.0 { m.gap } else { 2.0 });
    let outer_radius = custom_metrics.map_or(kit.radius.md + 2.0, |m| m.radius);
    let inner_h = (height - 2.0 * inset).max(16.0);
    let inner_r = (outer_radius - inset).max(3.0);

    let mut track = row()
        .role("radiogroup")
        .label(label.clone())
        .focus_group()
        .h(height)
        .center_y()
        .padding(inset)
        .gap(gap)
        .radius(outer_radius)
        .fill(palette.track_fill)
        .border(1.0, palette.track_border)
        .equal_columns(n);

    if options.full_width {
        track = track.w_full().shrink().min_w(0.0);
    }

    if let Some(sel) = selected {
        let indicator = el()
            .key("indicator")
            .grid_cell(sel)
            .w_full()
            .h(inner_h)
            .radius(inner_r)
            .fill(palette.active_fill)
            .border(1.0, palette.active_border)
            .box_shadow(palette.active_shadow)
            .token_motion(kit.motion.control)
            .a11y_hidden();
        track = track.child(indicator);
    }

    let font_inactive = TextStyle { line_height: 14.0, ..kit.ty.ui };
    let font_active = TextStyle {
        line_height: 14.0,
        ..kit.ty.ui_medium
    };

    for (idx, item) in items.into_iter().enumerate() {
        let on = selected == Some(idx);
        let seg_disabled = disabled || item.disabled;
        let ink = if on { palette.active_ink } else { palette.inactive_ink };
        let font = if on { font_active } else { font_inactive };

        let mut seg = row()
            .key(format!("segment{idx}"))
            .grid_cell(idx)
            .role("radio")
            .label(item.label.clone())
            .checked(on)
            .focusable(!seg_disabled)
            .focus_selected(on)
            .disabled(seg_disabled)
            .position_in_set(idx + 1, n)
            .w_full()
            .h(inner_h)
            .px(padding_x)
            .center()
            .radius(inner_r)
            .focus_ring(2.0, -2.0, kit.c.border_focus)
            .child(text(item.label).key("label").font(font).color(ink).truncate().a11y_hidden());

        if seg_disabled {
            seg = seg.layer_opacity(0.45);
        } else {
            if !on {
                seg = seg.hover(palette.hover_overlay);
            }
            let m = model.clone();
            let val = item.value;
            seg = seg.on_press_tx(move |_s: &mut S, tx: &mut Tx| {
                let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
                let _ = m.select(&val, source);
            });
        }

        track = track.child(seg);
    }

    if options.hide_label {
        track.key(id)
    } else {
        Field::new().label(label).control(track).build(kit).shrink().min_w(0.0).key(id)
    }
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
    let tuned_kit = chrome::select_kit(kit);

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

    let trigger = sel.build(&tuned_kit, overlays).min_w(0.0);
    Field::new().label(label).control(trigger).build(kit).shrink().min_w(0.0).key(id)
}

/// Renders a [`ui_sdk::Autocomplete`] with a crisp bordered [`rune_kit::TextInput`] and dropdown
/// list of filtered options pushed onto `overlays` when open.
#[must_use]
pub fn autocomplete<S: 'static>(model: &Autocomplete, edit: &TextEdit, kit: &Kit, overlays: &mut Vec<El>, lens: impl for<'a> Fn(&'a mut S) -> &'a mut TextEdit + Copy + 'static) -> El {
    let snap = model.inspect();
    let id = snap.id;
    let label = snap.label.unwrap_or_else(|| "Search".to_owned());
    let disabled = snap.disabled;
    let open = model.is_open();
    let placeholder = snap.state.get("placeholder").and_then(Value::as_str).unwrap_or("Filter…").to_owned();

    let metrics = kit.metrics.field.unwrap_or_else(|| FieldMetrics::kit(kit));
    let height = metrics.height.max(kit.ty.ui_compact.line_px() + 12.0);
    let focused = edit.focused && !disabled;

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
        let [s1, s2] = chrome::popup_shadows(kit);
        let mut list = col()
            .key(format!("{id}-popup"))
            .w(280.0)
            .padding(4.0)
            .gap(2.0)
            .radius(kit.radius.md)
            .fill(chrome::popup_surface(kit))
            .border(1.0, chrome::popup_border(kit))
            .box_shadow(s1)
            .box_shadow(s2);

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

    let control = chrome::wrap_input_shell(
        InputShellSpec {
            key: "autocomplete-input",
            height,
            radius: metrics.radius,
            padding_x: metrics.padding_x,
            focused,
            invalid: false,
            disabled,
        },
        input.plain().height(height).build(kit),
        None,
        kit,
    );
    Field::new().label(label).control(control).build(kit).shrink().min_w(0.0).key(id)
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

#[cfg(test)]
mod tests {
    use rune::{Cx, El, Env, Runtime, col, el};
    use rune_kit::Kit;
    use ui_sdk::{OptionItem, SegmentedControl, Switch};

    use super::{SegmentedOptions, segmented_control, segmented_control_with_options, switch};
    use crate::widgets::chrome;

    struct SelectionTestState {
        sw_off: Switch,
        sw_on: Switch,
        seg_default: SegmentedControl,
        seg_headless: SegmentedControl,
        dark: bool,
    }

    fn selection_view(state: &SelectionTestState, _cx: &mut Cx<SelectionTestState>) -> El {
        let kit = Kit::neutral(state.dark);
        col()
            .w_full()
            .padding(16.0)
            .gap(12.0)
            .child(switch::<SelectionTestState>(&state.sw_off, &kit))
            .child(switch::<SelectionTestState>(&state.sw_on, &kit))
            .child(segmented_control::<SelectionTestState>(&state.seg_default, &kit))
            .child(el().key("full-width-host").w(400.0).child(segmented_control_with_options::<SelectionTestState>(
                &state.seg_headless,
                &kit,
                SegmentedOptions::new().with_hide_label(true).with_full_width(true),
            )))
    }

    #[test]
    fn switch_contrast_and_segmented_options_hide_label_and_full_width() {
        let light = Kit::neutral(false);
        let dark = Kit::neutral(true);

        // Dark OFF thumb must read cleanly against the dark OFF track while staying clearly muted vs crisp white ON thumb.
        let dark_off = chrome::switch_palette(&dark, false);
        let dark_on = chrome::switch_palette(&dark, true);
        let dark_off_thumb_l = dark_off.thumb_fill.to_oklab()[0];
        let dark_off_track_l = dark_off.track_fill.to_oklab()[0];
        assert!(
            (0.82..0.90).contains(&dark_off_thumb_l),
            "dark OFF thumb must be a crisp light-neutral knob just below the white ON thumb (L={dark_off_thumb_l:.3}): {:?}",
            dark_off.thumb_fill
        );
        assert!(
            dark_off_thumb_l - dark_off_track_l >= 0.55,
            "dark OFF thumb (L={dark_off_thumb_l:.3}) must contrast clearly against track (L={dark_off_track_l:.3})"
        );
        assert!(dark_on.thumb_fill.to_oklab()[0] > 0.92, "dark ON thumb must be crisp white: {:?}", dark_on.thumb_fill);
        assert_ne!(dark_off.track_fill, dark_on.track_fill);

        // Dark segmented control trough must sit lifted (not pitch-black) while active pill elevates cleanly above it.
        let dark_seg = chrome::segmented_palette(&dark);
        let dark_seg_trough_l = dark_seg.track_fill.to_oklab()[0];
        let dark_seg_active_l = dark_seg.active_fill.to_oklab()[0];
        assert!(dark_seg_trough_l >= 0.21, "dark segmented trough must not read as a pitch-black hole (L={dark_seg_trough_l:.3})");
        assert!(
            dark_seg_active_l >= dark_seg_trough_l + 0.16,
            "dark segmented active pill (L={dark_seg_active_l:.3}) must elevate clearly above trough (L={dark_seg_trough_l:.3})"
        );

        // Light OFF track must be visibly darker than white so the white thumb stands out clearly.
        let light_off = chrome::switch_palette(&light, false);
        let light_on = chrome::switch_palette(&light, true);
        assert!(
            light_off.track_fill.to_oklab()[0] < 0.90,
            "light OFF track must be clearly neutral grey, not white-on-white: {:?}",
            light_off.track_fill
        );
        assert!(light_off.thumb_fill.to_oklab()[0] > 0.97);
        assert_ne!(light_off.track_fill, light_on.track_fill);

        // SegmentedOptions builders.
        let opts = SegmentedOptions::new().with_hide_label(true).with_full_width(true);
        assert!(opts.hide_label);
        assert!(opts.full_width);

        let sw_off = Switch::new("sw-off", "Auto-buy", false);
        let sw_on = Switch::new("sw-on", "Notifications", true);
        let seg_default = SegmentedControl::new(
            "seg-default",
            "Delivery",
            vec![OptionItem::new("ship", "Shipping"), OptionItem::new("pickup", "Pickup")],
            Some("ship".to_owned()),
        );
        let seg_headless = SegmentedControl::new(
            "seg-headless",
            "View mode",
            vec![OptionItem::new("all", "All"), OptionItem::new("active", "Active"), OptionItem::new("paused", "Paused")],
            Some("active".to_owned()),
        );

        let state = SelectionTestState {
            sw_off: sw_off.clone(),
            sw_on,
            seg_default,
            seg_headless: seg_headless.clone(),
            dark: true,
        };

        let mut rt = Runtime::new(state, selection_view, (560.0, 420.0), Env::new(true, 1.0));
        rt.frame(1.0);

        // Full-width segmented control stretches to its 400pt container width.
        let Some((headless_rect, _)) = rt.presented("seg-headless") else {
            panic!("expected seg-headless presented rect");
        };
        assert!(
            (headless_rect[2] - 400.0).abs() < 1.5,
            "full_width segmented control must stretch to container width (400pt), got {}",
            headless_rect[2]
        );
        // Compact fit segmented control stays narrower than 400pt.
        let Some((default_rect, _)) = rt.presented("seg-default") else {
            panic!("expected seg-default presented rect");
        };
        assert!(
            default_rect[3] > headless_rect[3],
            "default segmented control with visible Field label should be taller than hide_label segmented control"
        );

        // Accessible radiogroup name is preserved even with hide_label: true.
        let tree = rt.accessibility_tree();
        let names: Vec<&str> = tree.nodes.iter().filter_map(|(_, n)| n.label()).collect();
        assert!(names.contains(&"View mode"), "hide_label segmented control must preserve accessible name: {names:?}");
        assert!(names.contains(&"Auto-buy"), "switch must preserve accessible name: {names:?}");

        // Clicking the OFF switch toggles it ON.
        let Some((sx, sy)) = rt.find("sw-off") else {
            panic!("expected sw-off coordinates");
        };
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.0);
        assert!(sw_off.checked(), "clicking sw-off must toggle it ON");

        // Clicking a segment in the headless full-width segmented control updates selection.
        let target_x = headless_rect[0] + headless_rect[2] * 0.85;
        let target_y = headless_rect[1] + headless_rect[3] * 0.5;
        rt.pointer_down(target_x, target_y);
        rt.pointer_up(target_x, target_y);
        rt.frame(0.0);
        assert_eq!(seg_headless.value().as_deref(), Some("paused"));
    }
}
