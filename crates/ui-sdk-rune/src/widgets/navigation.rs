use rune::{El, ScrollSpec, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Collapsible as KitCollapsible, ControlSize, Divider, Kit, State};
use ui_sdk::{ChangeSource, Collapsible, ComponentAdapter, Orientation, Tabs, VirtualList};

/// Renders a [`ui_sdk::Tabs`] bar (horizontal or vertical) paired with its active tab panel.
#[must_use]
pub fn tabs<S: 'static>(model: &Tabs, kit: &Kit, render_panel: impl FnOnce(&str, &Kit) -> El) -> El {
    let id = model.id();
    let label = model.label();
    let orientation = model.orientation();
    let disabled = model.inspect().disabled;
    let items = model.items();
    let active = model.value();

    let vertical = orientation == Orientation::Vertical;
    let mut tab_list = if vertical {
        col().key("tab-list").role("tablist").label(label).w(176.0).gap(4.0).pr(8.0)
    } else {
        row().key("tab-list").role("tablist").label(label).w_full().gap(4.0).pb(8.0)
    };

    for item in items {
        let selected = active.as_deref() == Some(item.value.as_str());
        let tab_disabled = disabled || item.disabled;
        let fill = if selected { kit.c.layer_02 } else { kit.c.bg_base.alpha(0.0) };
        let fg = if tab_disabled {
            kit.c.text_faint
        } else if selected {
            kit.c.text_base
        } else {
            kit.c.text_muted
        };

        let mut tab_row = row()
            .key(format!("tab-{}", item.value))
            .role("tab")
            .label(item.label.clone())
            .h(if vertical { 32.0 } else { 28.0 })
            .px(10.0)
            .gap(6.0)
            .center_y()
            .radius(kit.radius.sm)
            .fill(fill)
            .focusable(!tab_disabled)
            .disabled(tab_disabled)
            .child(text(item.label).font(if selected { kit.ty.ui_medium } else { kit.ty.ui }).color(fg));

        if vertical {
            tab_row = tab_row.w_full();
        }
        if let Some(count) = item.count {
            tab_row = tab_row.child(text(count.to_string()).font(kit.ty.small).color(kit.c.text_muted));
        }

        if tab_disabled {
            tab_row = tab_row.opacity(0.5);
        } else {
            let m = model.clone();
            let val = item.value;
            tab_row = tab_row.hover(kit.c.hover).on_press(move |_s: &mut S| {
                let _ = m.select(&val, ChangeSource::Mouse);
            });
        }

        tab_list = tab_list.child(tab_row);
    }

    let panel_el = if let Some(current) = active.as_deref() {
        col().key(format!("panel-{current}")).role("tabpanel").grow(1.0).shrink().w_full().child(render_panel(current, kit))
    } else {
        col().key("panel-empty").role("tabpanel").grow(1.0).shrink().w_full()
    };

    if vertical {
        row().key(id).w_full().gap(12.0).items_start().child(tab_list).child(Divider::vertical().build(kit)).child(panel_el)
    } else {
        col().key(id).w_full().gap(8.0).child(tab_list).child(Divider::horizontal().build(kit)).child(panel_el)
    }
}

/// Renders a [`ui_sdk::Collapsible`] disclosure using [`rune_kit::Collapsible`].
#[must_use]
pub fn collapsible<S: 'static>(model: &Collapsible, kit: &Kit, content: impl FnOnce(&Kit) -> El) -> El {
    let id = model.id();
    let title = model.title();
    let open = model.is_open();
    let disabled = model.is_disabled();

    let mut disc = KitCollapsible::new(title, open).arrow_always().arrow_end();
    if disabled {
        disc = disc.state(State::Disabled);
    } else {
        let m = model.clone();
        disc = disc.on_toggle(move |_s: &mut S| {
            m.toggle(ChangeSource::Mouse);
        });
    }
    if open {
        disc = disc.child(content(kit));
    }
    disc.build(kit).key(id)
}

/// Renders a labelled scrollable container (`ScrollArea`).
#[must_use]
pub fn scroll_area(key: impl Into<String>, label: impl Into<String>, content: El) -> El {
    col().key(key).role("region").label(label).w_full().min_h(0.0).shrink().scroll(ScrollSpec::default()).child(content)
}

/// Renders a horizontal or vertical [`rune_kit::Divider`], with optional centered label words.
#[must_use]
pub fn separator(words: Option<&str>, vertical: bool, kit: &Kit) -> El {
    if vertical {
        return Divider::vertical().build(kit);
    }
    if let Some(words_text) = words
        && !words_text.is_empty()
    {
        return row()
            .w_full()
            .center_y()
            .gap(10.0)
            .child(el().grow(1.0).child(Divider::horizontal().build(kit)))
            .child(text(words_text.to_owned()).font(kit.ty.small).color(kit.c.text_muted))
            .child(el().grow(1.0).child(Divider::horizontal().build(kit)));
    }
    Divider::horizontal().build(kit)
}

/// Renders a [`ui_sdk::VirtualList`] constructing ONLY the currently visible window of rows.
#[must_use]
pub fn virtual_list<S: 'static>(model: &VirtualList, kit: &Kit, row_height: f32, mut render_row: impl FnMut(usize, &Kit) -> El) -> El {
    let snap = model.inspect();
    let id = snap.id;
    let label = snap.label.unwrap_or_else(|| "List".to_owned());
    let range = model.visible_range();
    let total = model.item_count();
    let viewport_h = (model.viewport_height() as f32).max(row_height);
    let offset = model.viewport_offset();
    let step_px = (viewport_h * 0.75).max(f64::from(row_height) as f32);

    let m_up = model.clone();
    let up_btn = Button::new("Up")
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .on_press(move |_s: &mut S| {
            m_up.scroll_to_offset((m_up.viewport_offset() - f64::from(step_px)).max(0.0), ChangeSource::Mouse);
        })
        .build(kit)
        .key("vl-up");

    let m_down = model.clone();
    let down_btn = Button::new("Down")
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .on_press(move |_s: &mut S| {
            m_down.scroll_to_offset(m_down.viewport_offset() + f64::from(step_px), ChangeSource::Mouse);
        })
        .build(kit)
        .key("vl-down");

    let status = format!("Showing {}..{} of {total}", range.start, range.end);
    let header = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(text(label).font(kit.ty.ui_medium).color(kit.c.text_base))
        .child(row().gap(6.0).center_y().child(text(status).font(kit.ty.small).color(kit.c.text_muted)).child(up_btn).child(down_btn));

    let mut rows_col = col().w_full();
    for idx in range.clone() {
        let row_el = render_row(idx, kit).key(format!("row-{idx}")).h(row_height);
        rows_col = rows_col.child(row_el);
    }

    let top_shift = (range.start as f32) * row_height - (offset as f32);
    let viewport = el()
        .key("viewport")
        .w_full()
        .h(viewport_h)
        .clip_rounded(kit.radius.md)
        .radius(kit.radius.md)
        .fill(kit.c.bg_base)
        .border(1.0, kit.c.border_base)
        .child(rows_col.mt(top_shift));

    col().key(id).w_full().gap(6.0).child(header).child(viewport)
}
