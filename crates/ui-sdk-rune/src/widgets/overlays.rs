use rune::{El, col, row, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog as KitDialog, Kit, Menu as KitMenu, MenuItem as KitMenuItem, Popover as KitPopover, State, Toast as KitToast, ToastRegion as KitToastRegion,
    Tooltip as KitTooltip,
};
use ui_sdk::{ChangeSource, ComponentAdapter, ConfirmController, Dialog, Menu, Popover, ToastQueue};

/// Renders an active [`ui_sdk::ConfirmController`] request as a modal [`rune_kit::Dialog`],
/// pushing its scrim and panel into `overlays`.
pub fn confirm_dialog<S: 'static>(controller: &ConfirmController, kit: &Kit, overlays: &mut Vec<El>) {
    let Some(req) = controller.current() else {
        return;
    };
    let snap = controller.inspect();
    let id = snap.id;

    let c_close = controller.clone();
    let c_cancel = controller.clone();
    let c_accept = controller.clone();

    let cancel_btn = Button::new(req.cancel_label)
        .variant(ButtonVariant::Neutral)
        .control_size(ControlSize::Large)
        .on_press(move |_s: &mut S| {
            c_cancel.cancel_with_source(ChangeSource::Mouse);
        })
        .build(kit)
        .key("confirm-cancel");

    let accept_btn = Button::new(req.confirm_label)
        .variant(ButtonVariant::Contrast)
        .control_size(ControlSize::Large)
        .on_press(move |_s: &mut S| {
            c_accept.accept_with_source(ChangeSource::Mouse);
        })
        .build(kit)
        .key("confirm-accept");

    let mut body = col().w_full().px(16.0).pb(16.0).gap(12.0);
    if let Some(confirm_note) = req.confirm {
        body = body.child(text(confirm_note).font(kit.ty.small).color(kit.c.warning.fg));
    }
    body = body.child(row().w_full().gap(8.0).justify_end().child(cancel_btn).child(accept_btn));

    let mut dialog = KitDialog::new(id, req.title).open(true).fit().on_close(move |_s: &mut S| {
        c_close.cancel_with_source(ChangeSource::Mouse);
    });
    if let Some(desc) = req.description {
        dialog = dialog.description(desc);
    }
    dialog.child(body).build(kit, overlays);
}

/// Renders a controlled [`ui_sdk::Dialog`] with focus trap, Escape dismiss, body content, and footer buttons.
pub fn dialog<S: 'static>(model: &Dialog, kit: &Kit, overlays: &mut Vec<El>, content: impl FnOnce(&Kit) -> El) {
    if !model.is_open() {
        return;
    }

    let id = model.id();
    let title = model.title();
    let description = model.description();
    let dismissible = model.is_dismissible();
    let buttons = model.buttons();

    let mut body = col().w_full().px(16.0).pb(16.0).gap(12.0).child(content(kit));

    if !buttons.is_empty() {
        let mut footer = row().w_full().gap(8.0).justify_end();
        for (idx, btn_def) in buttons.into_iter().enumerate() {
            let variant = if btn_def.danger || btn_def.primary { ButtonVariant::Contrast } else { ButtonVariant::Neutral };
            let mut btn = Button::new(btn_def.label.clone()).variant(variant).control_size(ControlSize::Large);
            if btn_def.disabled {
                btn = btn.state(State::Disabled);
            } else {
                let m = model.clone();
                let label = btn_def.label;
                btn = btn.on_press(move |_s: &mut S| {
                    let _ = m.press_button(&label, ChangeSource::Mouse);
                });
            }
            footer = footer.child(btn.build(kit).key(format!("dlg-btn-{idx}")));
        }
        body = body.child(footer);
    }

    let mut dlg = KitDialog::new(id, title).open(true).fit().close_disabled(!dismissible);
    if let Some(desc) = description {
        dlg = dlg.description(desc);
    }
    if dismissible {
        let m_close = model.clone();
        dlg = dlg.on_close(move |_s: &mut S| {
            m_close.close(ChangeSource::Mouse);
        });
    }
    dlg.child(body).build(kit, overlays);
}

/// Renders a [`ui_sdk::Menu`] (`MoreMenu`) using [`rune_kit::Menu`], pushing open popups into `overlays`.
#[must_use]
pub fn menu<S: 'static>(model: &Menu, kit: &Kit, overlays: &mut Vec<El>, custom_trigger: Option<El>) -> El {
    let id = model.id();
    let label = model.label();
    let heading = model.heading();
    let open = model.is_open();
    let disabled = model.is_disabled();
    let items = model.items();

    let trigger_el = if let Some(custom) = custom_trigger {
        custom
    } else {
        let mut trig = Button::new("⋯").variant(ButtonVariant::GhostMuted).control_size(ControlSize::Regular);
        if disabled {
            trig = trig.state(State::Disabled);
        } else {
            let m_trig = model.clone();
            trig = trig.on_press(move |_s: &mut S| {
                m_trig.toggle(ChangeSource::Mouse);
            });
        }
        trig.build(kit).label(label.clone())
    };

    let m_close = model.clone();
    let mut km = KitMenu::new(id.clone()).label(label).trigger(trigger_el).open(open && !disabled).on_close(move |_s: &mut S| {
        m_close.set_open(false, ChangeSource::Mouse);
    });

    if let Some(head) = heading {
        km = km.group_label(head).separator();
    }

    for item in items {
        let mut ki = KitMenuItem::new(item.label).key(item.value.clone()).danger(item.danger);
        if let Some(desc) = item.description {
            ki = ki.description(desc);
        }
        if item.disabled {
            ki = ki.state(State::Disabled);
        } else {
            let m_act = model.clone();
            let val = item.value;
            ki = ki.on_select(move |_s: &mut S| {
                let _ = m_act.trigger_item(&val, ChangeSource::Mouse);
            });
        }
        km = km.item(ki);
    }

    km.build(kit, overlays).key(id)
}

/// Renders a [`ui_sdk::Popover`] using [`rune_kit::Popover`], pushing open content into `overlays`.
#[must_use]
pub fn popover<S: 'static>(model: &Popover, kit: &Kit, overlays: &mut Vec<El>, trigger: El, content: impl FnOnce(&Kit) -> El) -> El {
    let id = model.id();
    let label = model.label();
    let title = model.title();
    let description = model.description();
    let open = model.is_open() && !model.is_disabled();

    let m_close = model.clone();
    let mut pop = KitPopover::new(id.clone()).label(label).trigger(trigger).open(open).on_close(move |_s: &mut S| {
        m_close.close(ChangeSource::Mouse);
    });

    if let Some(t) = title {
        pop = pop.title(t);
    }
    if let Some(d) = description {
        pop = pop.description(d);
    }
    if open {
        pop = pop.child(content(kit));
    }

    pop.build(kit, overlays).key(id)
}

/// Wraps `trigger` with a tooltip (`Tip`), supporting both native hover/focus help text and controlled `open`.
#[must_use]
pub fn tooltip(key: impl Into<String>, tip: impl Into<String>, trigger: El, open: bool, kit: &Kit, overlays: &mut Vec<El>) -> El {
    let tip_str = tip.into();
    let trigger_with_help = trigger.help(tip_str.clone());
    KitTooltip::new(key).trigger(trigger_with_help).text(kit, tip_str).open(open).build(kit, overlays)
}

/// Renders all active [`ui_sdk::ToastQueue`] notifications into `overlays` via [`rune_kit::ToastRegion`].
pub fn toast_region<S: 'static>(queue: &ToastQueue, kit: &Kit, overlays: &mut Vec<El>) {
    let items = queue.items();
    if items.is_empty() {
        return;
    }

    let mut region = KitToastRegion::new();
    for item in items {
        let q = queue.clone();
        let toast_id = item.id;
        let mut toast = KitToast::new(format!("toast-{toast_id}"), item.title).on_close(move |_s: &mut S| {
            q.dismiss(toast_id, ChangeSource::Mouse);
        });
        if let Some(desc) = item.description {
            toast = toast.description(desc);
        }
        region = region.toast(toast.build(kit));
    }
    overlays.push(region.build(kit));
}
