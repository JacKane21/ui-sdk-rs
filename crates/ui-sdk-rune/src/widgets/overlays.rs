use std::fmt;

use rune::{Color, El, Tx, col, el, row, text};
use rune_kit::{
    ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit, Menu as KitMenu, MenuItem as KitMenuItem, Popover as KitPopover, State, Toast as KitToast, ToastRegion as KitToastRegion,
    Tooltip as KitTooltip,
};
use ui_sdk::{ChangeSource, ComponentAdapter, ConfirmController, Dialog, Menu, Popover, ToastQueue};

use super::chrome::{self, TxHandler, button_label_text, render_styled_button};

const DEFAULT_DIALOG_WIDTH: f32 = 480.0;
const DEFAULT_DIALOG_PADDING: f32 = 20.0;

type DialogSubmitHandler<S> = Box<dyn Fn(&mut S, &mut Tx) + 'static>;

/// Configurable width, header visibility, body padding, backdrop scrim, and Enter-to-submit
/// options for [`dialog_with_options`].
pub struct DialogOptions<S = ()> {
    /// Maximum width of the dialog panel in points (`None` keeps the 480 pt default).
    pub max_width: Option<f32>,
    /// Omits the built-in title/description/close header row so dialogs with bespoke headers
    /// do not render a redundant title band above their own header.
    pub hide_header: bool,
    /// Optional uniform body padding in points (`None` uses the dialog padding; `Some(0.0)`
    /// allows full-bleed custom headers and content).
    pub body_padding: Option<f32>,
    /// Optional backdrop scrim color (`None` uses a clean subtle light scrim or darkened dark
    /// scrim automatically matched to `kit.dark`).
    pub scrim: Option<Color>,
    /// Optional backdrop blur sigma in points under the scrim (`None` uses the 6 pt default;
    /// `Some(0.0)` turns blur off).
    pub backdrop_blur: Option<f32>,
    /// When `true` (default), pressing Enter submits the dialog via `on_submit` (if set) or the
    /// primary enabled footer button unless a focused input intercepts Enter with its own handler.
    pub submit_on_enter: bool,
    on_submit: Option<DialogSubmitHandler<S>>,
}

impl<S> Default for DialogOptions<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> fmt::Debug for DialogOptions<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DialogOptions")
            .field("max_width", &self.max_width)
            .field("hide_header", &self.hide_header)
            .field("body_padding", &self.body_padding)
            .field("scrim", &self.scrim)
            .field("backdrop_blur", &self.backdrop_blur)
            .field("submit_on_enter", &self.submit_on_enter)
            .field("has_on_submit", &self.on_submit.is_some())
            .finish()
    }
}

impl<S> DialogOptions<S> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            max_width: None,
            hide_header: false,
            body_padding: None,
            scrim: None,
            backdrop_blur: None,
            submit_on_enter: true,
            on_submit: None,
        }
    }

    #[must_use]
    pub fn with_max_width(mut self, max_width: f32) -> Self {
        self.max_width = Some(max_width);
        self
    }

    #[must_use]
    pub const fn with_hide_header(mut self, hide_header: bool) -> Self {
        self.hide_header = hide_header;
        self
    }

    #[must_use]
    pub fn with_body_padding(mut self, padding: f32) -> Self {
        self.body_padding = Some(padding);
        self
    }

    /// Overrides the modal backdrop scrim color.
    #[must_use]
    pub const fn with_scrim(mut self, scrim: Color) -> Self {
        self.scrim = Some(scrim);
        self
    }

    #[must_use]
    pub const fn scrim(&self) -> Option<Color> {
        self.scrim
    }

    /// Overrides the modal backdrop blur sigma in points (`0.0` disables it; negative or
    /// non-finite values clamp to `0.0`).
    #[must_use]
    pub fn with_backdrop_blur(mut self, sigma: f32) -> Self {
        self.backdrop_blur = Some(if sigma.is_finite() { sigma.max(0.0) } else { 0.0 });
        self
    }

    #[must_use]
    pub const fn with_submit_on_enter(mut self, submit_on_enter: bool) -> Self {
        self.submit_on_enter = submit_on_enter;
        self
    }

    /// Sets a custom Enter-to-submit handler for the dialog (e.g. when the dialog renders its own
    /// footer controls rather than [`ui_sdk::DialogButton`] entries). Also enables `submit_on_enter`.
    #[must_use]
    pub fn with_on_submit(mut self, handler: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.submit_on_enter = true;
        self.on_submit = Some(Box::new(handler));
        self
    }

    #[must_use]
    pub fn has_on_submit(&self) -> bool {
        self.on_submit.is_some()
    }
}

struct ModalHeaderSpec<S> {
    title: String,
    description: Option<String>,
    pad_x: f32,
    on_close: Option<TxHandler<S>>,
}

fn build_modal_header<S: 'static>(spec: ModalHeaderSpec<S>, kit: &Kit) -> El {
    let mut title_col = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(4.0)
        .child(text(spec.title).key("dialog-title").font(chrome::dialog_title_style(kit)).color(kit.c.text_base));
    if let Some(desc) = spec.description {
        title_col = title_col.child(text(desc).key("dialog-description").font(kit.ty.ui.lh(20.0)).color(kit.c.text_muted).wrap().w_full());
    }
    let mut header = row().key("header").w_full().px(spec.pad_x).py(16.0).gap(12.0).items_start().child(title_col);
    if let Some(close_handler) = spec.on_close {
        let close_btn = IconButton::new(kit.glyph.close)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Regular)
            .label("Close")
            .on_press_tx(move |s: &mut S, tx: &mut Tx| close_handler(s, tx))
            .build(kit)
            .key("close");
        header = header.child(close_btn);
    }
    header
}

fn dialog_divider(key: &'static str, kit: &Kit) -> El {
    el().key(key).w_full().h(1.0).fill(chrome::dialog_divider(kit)).a11y_hidden()
}

fn elevate_modal_panel(panel: El, kit: &Kit) -> El {
    let [shadow_deep, shadow_mid, shadow_contact] = chrome::dialog_shadows(kit);
    panel
        .fill(chrome::dialog_surface(kit))
        .border(1.0, chrome::dialog_border(kit))
        .box_shadow(shadow_deep)
        .box_shadow(shadow_mid)
        .box_shadow(shadow_contact)
        .token_motion(kit.motion.overlay)
}

/// Renders an active [`ui_sdk::ConfirmController`] request as a modal dialog,
/// pushing its scrim and elevated card panel into `overlays`.
pub fn confirm_dialog<S: 'static>(controller: &ConfirmController, kit: &Kit, overlays: &mut Vec<El>) {
    let Some(req) = controller.current() else {
        return;
    };
    let snap = controller.inspect();
    let id = snap.id;
    let default_pad = kit.metrics.dialog.map(|m| m.padding).filter(|p| p.is_finite() && *p >= 0.0).unwrap_or(DEFAULT_DIALOG_PADDING);
    let radius = kit.metrics.dialog.map(|m| m.radius).filter(|r| r.is_finite() && *r >= 0.0).unwrap_or_else(|| kit.radius.lg.max(10.0));

    let c_close_btn = controller.clone();
    let c_close_modal = controller.clone();
    let c_cancel = controller.clone();
    let c_accept = controller.clone();

    let cancel_label = req.cancel_label;
    let cancel_btn = render_styled_button::<S>(
        cancel_label.clone(),
        move |font, ink| button_label_text(cancel_label, font, ink),
        kit,
        ButtonVariant::Neutral,
        ControlSize::Large,
        false,
        Some(Box::new(move |_s: &mut S, tx: &mut Tx| {
            let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
            c_cancel.cancel_with_source(source);
        })),
    )
    .key("confirm-cancel");

    let confirm_label = req.confirm_label;
    let accept_btn = render_styled_button::<S>(
        confirm_label.clone(),
        move |font, ink| button_label_text(confirm_label, font, ink),
        kit,
        ButtonVariant::Contrast,
        ControlSize::Large,
        false,
        Some(Box::new(move |_s: &mut S, tx: &mut Tx| {
            let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
            c_accept.accept_with_source(source);
        })),
    )
    .key("confirm-accept")
    .default_button();

    let header = build_modal_header::<S>(
        ModalHeaderSpec {
            title: req.title.clone(),
            description: req.description.clone(),
            pad_x: default_pad,
            on_close: Some(Box::new(move |_s: &mut S, tx: &mut Tx| {
                let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
                c_close_btn.cancel_with_source(source);
            })),
        },
        kit,
    );

    let mut panel = col()
        .key(format!("{id}-dialog"))
        .role("dialog")
        .label(req.title)
        .description(req.description.unwrap_or_default())
        .w_full()
        .max_w(DEFAULT_DIALOG_WIDTH)
        .shrink()
        .min_h(0.0)
        .radius(radius)
        .child(header);

    if let Some(confirm_note) = req.confirm {
        panel = panel.child(dialog_divider("header-divider", kit)).child(
            col()
                .key("body")
                .w_full()
                .shrink()
                .min_h(0.0)
                .px(default_pad)
                .py(16.0)
                .child(text(confirm_note).font(kit.ty.small).color(kit.c.warning.fg)),
        );
    }

    let footer = row().key("footer").w_full().px(default_pad).py(14.0).gap(8.0).justify_end().child(cancel_btn).child(accept_btn);

    let panel = elevate_modal_panel(panel.child(dialog_divider("footer-divider", kit)).child(footer), kit).modal_tx(true, move |_s: &mut S, tx: &mut Tx| {
        let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
        c_close_modal.cancel_with_source(source);
    });

    overlays.push(
        el().key(format!("{id}-scrim"))
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .backdrop_blur(chrome::DIALOG_BACKDROP_BLUR)
            .fill(chrome::dialog_scrim(kit))
            .token_motion(kit.motion.overlay)
            .a11y_hidden(),
    );
    overlays.push(col().key(format!("{id}-layer")).absolute(0.0, 0.0).w_full().h_full().padding(16.0).center().child(panel));
}

/// Renders a controlled [`ui_sdk::Dialog`] with focus trap, Escape dismiss, body content,
/// footer buttons, and Enter-to-submit on its primary button.
pub fn dialog<S: 'static>(model: &Dialog, kit: &Kit, overlays: &mut Vec<El>, content: impl FnOnce(&Kit) -> El) {
    dialog_with_options::<S>(model, kit, overlays, DialogOptions::new(), content);
}

/// Renders a controlled [`ui_sdk::Dialog`] with configurable width, optional hidden header,
/// custom body padding, custom scrim, and Enter-to-submit behavior.
pub fn dialog_with_options<S: 'static>(model: &Dialog, kit: &Kit, overlays: &mut Vec<El>, options: DialogOptions<S>, content: impl FnOnce(&Kit) -> El) {
    if !model.is_open() {
        return;
    }

    let id = model.id();
    let title = model.title();
    let description = model.description();
    let dismissible = model.is_dismissible();
    let buttons = model.buttons();

    let default_pad = kit.metrics.dialog.map(|m| m.padding).filter(|p| p.is_finite() && *p >= 0.0).unwrap_or(DEFAULT_DIALOG_PADDING);
    let radius = kit.metrics.dialog.map(|m| m.radius).filter(|r| r.is_finite() && *r >= 0.0).unwrap_or_else(|| kit.radius.lg.max(10.0));
    let width = options.max_width.filter(|w| w.is_finite() && *w > 0.0).unwrap_or(DEFAULT_DIALOG_WIDTH);
    let scrim_color = options.scrim.unwrap_or_else(|| chrome::dialog_scrim(kit));
    let backdrop_blur = options.backdrop_blur.unwrap_or(chrome::DIALOG_BACKDROP_BLUR);
    let explicit_pad = options.body_padding.filter(|p| p.is_finite() && *p >= 0.0);
    let chrome_pad_x = explicit_pad.filter(|p| *p > 0.0).unwrap_or(default_pad);
    let custom_submit = if options.submit_on_enter { options.on_submit } else { None };
    let mark_primary_default = options.submit_on_enter && custom_submit.is_none();

    let mut body = match explicit_pad {
        Some(0.0) => col().w_full().gap(12.0),
        Some(pad) => col().w_full().px(pad).py(pad).gap(12.0),
        None if options.hide_header => col().w_full().padding(default_pad).gap(12.0),
        None => col().w_full().px(default_pad).py(16.0).gap(12.0),
    };

    if let Some(submit_handler) = custom_submit {
        body = body.child(
            el().key("dlg-default-submit")
                .absolute(0.0, 0.0)
                .size(1.0, 1.0)
                .a11y_hidden()
                .default_button()
                .on_press_tx(move |s: &mut S, tx: &mut Tx| submit_handler(s, tx)),
        );
    }
    body = body.child(content(kit));

    let body_slot = col().key("body").w_full().shrink().min_h(0.0).child(body);
    let mut panel = col()
        .key(format!("{id}-dialog"))
        .role("dialog")
        .label(title.clone())
        .description(description.clone().unwrap_or_default())
        .w_full()
        .max_w(width)
        .shrink()
        .min_h(0.0)
        .radius(radius);

    if !options.hide_header {
        let close_cb: Option<TxHandler<S>> = if dismissible {
            let m_close = model.clone();
            Some(Box::new(move |_s: &mut S, tx: &mut Tx| {
                let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
                m_close.close(source);
            }))
        } else {
            None
        };
        let header = build_modal_header::<S>(
            ModalHeaderSpec {
                title,
                description,
                pad_x: chrome_pad_x,
                on_close: close_cb,
            },
            kit,
        );
        panel = panel.child(header).child(dialog_divider("header-divider", kit));
    }

    panel = panel.child(body_slot);

    if !buttons.is_empty() {
        let mut footer = row().key("footer").w_full().px(chrome_pad_x).py(14.0).gap(8.0).justify_end();
        let mut assigned_default = false;
        for (idx, btn_def) in buttons.into_iter().enumerate() {
            let variant = if btn_def.danger || btn_def.primary { ButtonVariant::Contrast } else { ButtonVariant::Neutral };
            let visible_label = btn_def.label.clone();
            let on_press: Option<TxHandler<S>> = if btn_def.disabled {
                None
            } else {
                let m = model.clone();
                let label = btn_def.label.clone();
                Some(Box::new(move |_s: &mut S, tx: &mut Tx| {
                    let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
                    let _ = m.press_button(&label, source);
                }))
            };
            let mut built = render_styled_button::<S>(
                btn_def.label,
                move |font, ink| button_label_text(visible_label, font, ink),
                kit,
                variant,
                ControlSize::Large,
                btn_def.disabled,
                on_press,
            )
            .key(format!("dlg-btn-{idx}"));
            if mark_primary_default && !assigned_default && btn_def.primary && !btn_def.disabled {
                built = built.default_button();
                assigned_default = true;
            }
            footer = footer.child(built);
        }
        panel = panel.child(dialog_divider("footer-divider", kit)).child(footer);
    }

    let panel = elevate_modal_panel(panel, kit);
    let panel = if dismissible {
        let m_close = model.clone();
        panel.modal_tx(true, move |_s: &mut S, tx: &mut Tx| {
            let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
            m_close.close(source);
        })
    } else {
        panel.modal_trap()
    };

    overlays.push(
        el().key(format!("{id}-scrim"))
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .backdrop_blur(backdrop_blur)
            .fill(scrim_color)
            .token_motion(kit.motion.overlay)
            .a11y_hidden(),
    );
    overlays.push(col().key(format!("{id}-layer")).absolute(0.0, 0.0).w_full().h_full().padding(16.0).center().child(panel));
}

/// Optional framing for [`menu_with_options`]: surface minimum width and inner padding.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MenuOptions {
    /// Minimum surface width in points (`None` keeps the kit's 160 pt minimum). The surface still
    /// grows to fit wider rows and headings such as an email address.
    pub min_width: Option<f32>,
    /// Uniform inner padding in points (`None` keeps the kit padding).
    pub padding: Option<f32>,
}

impl MenuOptions {
    #[must_use]
    pub const fn new() -> Self {
        Self { min_width: None, padding: None }
    }

    #[must_use]
    pub fn with_min_width(mut self, min_width: f32) -> Self {
        self.min_width = (min_width.is_finite() && min_width > 0.0).then_some(min_width);
        self
    }

    #[must_use]
    pub fn with_padding(mut self, padding: f32) -> Self {
        self.padding = (padding.is_finite() && padding >= 0.0).then_some(padding);
        self
    }
}

/// Renders a [`ui_sdk::Menu`] (`MoreMenu`) using [`rune_kit::Menu`], pushing open popups into `overlays`.
#[must_use]
pub fn menu<S: 'static>(model: &Menu, kit: &Kit, overlays: &mut Vec<El>, custom_trigger: Option<El>) -> El {
    menu_with_options::<S>(model, kit, overlays, custom_trigger, MenuOptions::new())
}

/// Renders a [`ui_sdk::Menu`] like [`menu`] with a caller-chosen minimum width and padding.
#[must_use]
pub fn menu_with_options<S: 'static>(model: &Menu, kit: &Kit, overlays: &mut Vec<El>, custom_trigger: Option<El>, options: MenuOptions) -> El {
    let id = model.id();
    let label = model.label();
    let heading = model.heading();
    let open = model.is_open();
    let disabled = model.is_disabled();
    let items = model.items();

    let trigger_el = if let Some(custom) = custom_trigger {
        custom
    } else {
        let on_press: Option<TxHandler<S>> = if disabled {
            None
        } else {
            let m_trig = model.clone();
            Some(Box::new(move |_s: &mut S, tx: &mut Tx| {
                let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
                m_trig.toggle(source);
            }))
        };
        render_styled_button::<S>(
            label.clone(),
            |font, ink| button_label_text("⋯".to_owned(), font, ink),
            kit,
            ButtonVariant::GhostMuted,
            ControlSize::Regular,
            disabled,
            on_press,
        )
    };

    let m_close = model.clone();
    let mut km = KitMenu::new(id.clone()).label(label).trigger(trigger_el).open(open && !disabled).on_close(move |_s: &mut S| {
        m_close.set_open(false, ChangeSource::Mouse);
    });
    if let Some(w) = options.min_width {
        km = km.min_width(w);
    }
    if let Some(p) = options.padding {
        km = km.padding(p);
    }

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

    el().key(id).child(km.build(kit, overlays))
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

    el().key(id).child(pop.build(kit, overlays))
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use parking_lot::Mutex;
    use rune::{Cx, El, Env, Key, KeyEvent, Mods, Runtime, TextEdit, col, el, text};
    use rune_kit::{Kit, root};
    use serde_json::json;
    use ui_sdk::{ChangeSource, Dialog, DialogButton};

    use super::{DialogOptions, dialog, dialog_with_options};
    use crate::widgets::inputs::{TextFieldModel, TextInputOptions, text_input, text_input_with_options};

    struct LayoutDialogState {
        dlg: Dialog,
        hide_header: bool,
        max_width: Option<f32>,
    }

    fn layout_dialog_view(state: &LayoutDialogState, _cx: &mut Cx<LayoutDialogState>) -> El {
        let kit = Kit::neutral(true);
        let mut overlays = Vec::new();
        let mut opts = DialogOptions::new().with_hide_header(state.hide_header);
        if let Some(w) = state.max_width {
            opts = opts.with_max_width(w);
        }
        dialog_with_options::<LayoutDialogState>(&state.dlg, &kit, &mut overlays, opts, |k| {
            col().w_full().child(text("Bespoke dialog header").key("bespoke-hdr").font(k.ty.body_medium).color(k.c.text_base))
        });
        root(el().w_full().h_full(), overlays)
    }

    #[test]
    fn dialog_options_configure_width_and_hide_header_while_preserving_modal_escape() {
        let dlg = Dialog::new("order-dlg", "Order details").with_description("Review item").with_open(true);
        let state = LayoutDialogState {
            dlg: dlg.clone(),
            hide_header: false,
            max_width: None,
        };
        let mut rt = Runtime::new(state, layout_dialog_view, (800.0, 600.0), Env::new(true, 1.0));
        rt.frame(0.0);

        let Some((default_rect, _)) = rt.presented("order-dlg-dialog") else {
            panic!("expected default dialog panel");
        };
        let default_w = default_rect[2];
        assert!((default_w - 480.0).abs() < 1.0, "expected default 480pt dialog width, got {default_w}");
        assert!(rt.presented("header").is_some(), "default dialog should render built-in header");

        // Switch to custom width (640pt) and hide_header: true, advancing time so overlay motion settles.
        rt.state.hide_header = true;
        rt.state.max_width = Some(640.0);
        rt.invalidate();
        rt.frame(1.0);

        let Some((wide_rect, _)) = rt.presented("order-dlg-dialog") else {
            panic!("expected custom wide dialog panel");
        };
        let wide_w = wide_rect[2];
        assert!((wide_w - 640.0).abs() < 1.0, "expected custom 640pt dialog width, got {wide_w}");
        assert!(rt.presented("header").is_none(), "hide_header: true must omit built-in header band");

        // Accessible dialog name is still preserved on the panel.
        let tree = rt.accessibility_tree();
        assert!(tree.nodes.iter().any(|(_, n)| n.label() == Some("Order details")), "headless dialog must preserve accessible title");

        // Escape still dismisses a dismissible hide_header dialog.
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert!(!dlg.is_open(), "Escape should close dismissible hide_header dialog");
    }

    struct SubmitDialogState {
        dlg: Dialog,
        name: TextFieldModel,
        name_edit: TextEdit,
        zip: TextFieldModel,
        zip_edit: TextEdit,
        zip_lookups: usize,
        custom_submits: usize,
        use_custom_on_submit: bool,
        submit_on_enter: bool,
    }

    fn submit_dialog_view(state: &SubmitDialogState, _cx: &mut Cx<SubmitDialogState>) -> El {
        let kit = Kit::neutral(true);
        let mut overlays = Vec::new();
        let body = |k: &Kit| {
            col()
                .w_full()
                .gap(8.0)
                .child(text_input(&state.name, &state.name_edit, k, |s: &mut SubmitDialogState| &mut s.name_edit))
                .child(text_input_with_options(
                    &state.zip,
                    &state.zip_edit,
                    k,
                    TextInputOptions::new().with_on_submit(|s: &mut SubmitDialogState, _| {
                        s.zip_lookups += 1;
                    }),
                    |s: &mut SubmitDialogState| &mut s.zip_edit,
                ))
        };

        if state.use_custom_on_submit {
            let opts = DialogOptions::new()
                .with_hide_header(true)
                .with_on_submit(|s: &mut SubmitDialogState, _| {
                    s.custom_submits += 1;
                })
                .with_submit_on_enter(state.submit_on_enter);
            dialog_with_options(&state.dlg, &kit, &mut overlays, opts, body);
        } else if !state.submit_on_enter {
            dialog_with_options::<SubmitDialogState>(&state.dlg, &kit, &mut overlays, DialogOptions::new().with_submit_on_enter(false), body);
        } else {
            dialog::<SubmitDialogState>(&state.dlg, &kit, &mut overlays, body);
        }
        root(el().w_full().h_full(), overlays)
    }

    #[test]
    fn enter_submits_dialog_primary_button_while_input_on_submit_intercepts() {
        let primary_presses = Arc::new(AtomicUsize::new(0));
        let last_source = Arc::new(Mutex::new(None::<ChangeSource>));
        let presses_cb = Arc::clone(&primary_presses);
        let source_cb = Arc::clone(&last_source);

        let dlg = Dialog::new("edit-profile", "Edit profile")
            .with_open(true)
            .with_button(DialogButton::new("Cancel").closes_dialog(true))
            .with_button(DialogButton::new("Save").primary(true).closes_dialog(true).on_press(move |source| {
                presses_cb.fetch_add(1, Ordering::Relaxed);
                *source_cb.lock() = Some(source);
                Ok(json!("saved"))
            }));

        let state = SubmitDialogState {
            dlg: dlg.clone(),
            name: TextFieldModel::new("profile-name", "Name").with_value("Primary"),
            name_edit: TextEdit::new("Primary"),
            zip: TextFieldModel::new("profile-zip", "ZIP code").with_value("94107"),
            zip_edit: TextEdit::new("94107"),
            zip_lookups: 0,
            custom_submits: 0,
            use_custom_on_submit: false,
            submit_on_enter: true,
        };

        let mut rt = Runtime::new(state, submit_dialog_view, (640.0, 480.0), Env::new(true, 1.0));
        rt.frame(0.0);

        // 1. Focus the ZIP field (which has its own on_submit) and press Enter:
        //    ZIP lookup runs; dialog primary button is NOT pressed and dialog stays open.
        let Some((zx, zy)) = rt.find("profile-zip") else {
            panic!("expected profile-zip coordinates");
        };
        rt.pointer_down(zx, zy);
        rt.pointer_up(zx, zy);
        rt.frame(0.0);
        assert!(rt.state.zip_edit.focused);

        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(rt.state.zip_lookups, 1, "ZIP input on_submit must intercept Enter");
        assert_eq!(primary_presses.load(Ordering::Relaxed), 0, "intercepted Enter must not press dialog primary button");
        assert!(dlg.is_open(), "dialog must stay open after ZIP input intercepts Enter");

        // 2. Focus the plain Name field (no input on_submit) and press Enter:
        //    Enter falls through to the dialog's primary button with ChangeSource::Keyboard.
        let Some((nx, ny)) = rt.find("profile-name") else {
            panic!("expected profile-name coordinates");
        };
        rt.pointer_down(nx, ny);
        rt.pointer_up(nx, ny);
        rt.frame(0.0);
        assert!(rt.state.name_edit.focused);

        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(primary_presses.load(Ordering::Relaxed), 1, "Enter in plain input should submit dialog primary button");
        assert_eq!(*last_source.lock(), Some(ChangeSource::Keyboard));
        assert!(!dlg.is_open(), "primary closes_dialog button should close dialog");

        // 3. Opting out via submit_on_enter(false) prevents Enter from pressing the primary button.
        dlg.open(ChangeSource::Programmatic);
        rt.state.submit_on_enter = false;
        rt.invalidate();
        rt.frame(0.0);
        let Some((nx2, ny2)) = rt.find("profile-name") else {
            panic!("expected profile-name after reopening dialog");
        };
        rt.pointer_down(nx2, ny2);
        rt.pointer_up(nx2, ny2);
        rt.frame(0.0);
        assert!(rt.state.name_edit.focused, "profile-name must be focused for step 3");
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(primary_presses.load(Ordering::Relaxed), 1, "submit_on_enter(false) must disable Enter submission");
        assert!(dlg.is_open());

        // 4. Custom DialogOptions::with_on_submit works even without footer buttons (e.g. bespoke footer).
        rt.state.use_custom_on_submit = true;
        rt.state.submit_on_enter = true;
        rt.invalidate();
        rt.frame(0.0);
        let Some((nx3, ny3)) = rt.find("profile-name") else {
            panic!("expected profile-name for custom on_submit step");
        };
        rt.pointer_down(nx3, ny3);
        rt.pointer_up(nx3, ny3);
        rt.frame(0.0);
        assert!(rt.state.name_edit.focused, "profile-name must be focused for step 4");
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        });
        rt.frame(0.0);
        assert_eq!(rt.state.custom_submits, 1, "DialogOptions::with_on_submit must fire on Enter");
    }

    #[test]
    fn dialog_scrim_alignment_full_bleed_dividers_and_dark_elevation() {
        use rune::Color;

        use crate::widgets::chrome;

        let light = Kit::neutral(false);
        let dark = Kit::neutral(true);

        // Default scrim tints the blurred backdrop in light mode (0.30) and dark mode (0.60).
        assert!((chrome::dialog_scrim(&light).a - 0.30).abs() < 0.01);
        assert!((chrome::dialog_scrim(&dark).a - 0.60).abs() < 0.01);
        assert_eq!(DialogOptions::<()>::new().with_backdrop_blur(-3.0).backdrop_blur, Some(0.0));

        // Dark modal surface is clearly lifted above dark page bg.
        let dark_surface = chrome::dialog_surface(&dark);
        let page_l = dark.c.page.to_oklab()[0];
        let surface_l = dark_surface.to_oklab()[0];
        assert!(surface_l >= page_l + 0.08, "dark modal surface (L={surface_l:.3}) must be clearly lifted above page (L={page_l:.3})");

        // DialogOptions::with_scrim stores custom scrim override.
        let custom_scrim = Color::BLACK.alpha(0.33);
        let opts = DialogOptions::<()>::new().with_scrim(custom_scrim);
        assert_eq!(opts.scrim(), Some(custom_scrim));

        // Verify title alignment with body content and full-bleed header/footer dividers.
        struct VisualDialogState {
            dlg: Dialog,
        }
        fn view(state: &VisualDialogState, _cx: &mut Cx<VisualDialogState>) -> El {
            let kit = Kit::neutral(true);
            let mut overlays = Vec::new();
            dialog::<VisualDialogState>(&state.dlg, &kit, &mut overlays, |k| {
                text("Body line aligned with title").key("body-copy").font(k.ty.ui).color(k.c.text_base)
            });
            root(el().w_full().h_full().fill(kit.c.page), overlays)
        }

        let dlg = Dialog::new("craft", "Configure watch")
            .with_description("Set target price and profile limits.")
            .with_open(true)
            .with_button(DialogButton::new("Cancel").closes_dialog(true))
            .with_button(DialogButton::new("Save").primary(true).closes_dialog(true));

        let mut rt = Runtime::new(VisualDialogState { dlg }, view, (720.0, 520.0), Env::new(true, 1.0));
        rt.frame(1.0);

        let scrim = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("craft-scrim"));
        let scrim_blur = scrim.map(|e| e.backdrop_blur);
        assert_eq!(scrim_blur, Some(chrome::DIALOG_BACKDROP_BLUR), "modal scrim must blur the page behind it");

        let Some((panel_rect, _)) = rt.presented("craft-dialog") else {
            panic!("expected craft-dialog panel");
        };
        let Some((title_rect, _)) = rt.presented("dialog-title") else {
            panic!("expected dialog-title");
        };
        let Some((body_rect, _)) = rt.presented("body-copy") else {
            panic!("expected body-copy");
        };
        let Some((hdr_div_rect, _)) = rt.presented("header-divider") else {
            panic!("expected header-divider");
        };
        let Some((ftr_div_rect, _)) = rt.presented("footer-divider") else {
            panic!("expected footer-divider");
        };

        assert!(
            (title_rect[0] - body_rect[0]).abs() < 0.5,
            "dialog title x ({}) must align with body content x ({})",
            title_rect[0],
            body_rect[0]
        );
        assert!(
            (hdr_div_rect[2] - panel_rect[2]).abs() <= 2.5,
            "header divider width ({}) must run full-bleed across dialog card width ({})",
            hdr_div_rect[2],
            panel_rect[2]
        );
        assert!(
            (ftr_div_rect[2] - panel_rect[2]).abs() <= 2.5,
            "footer divider width ({}) must run full-bleed across dialog card width ({})",
            ftr_div_rect[2],
            panel_rect[2]
        );
    }
}
