use std::sync::Arc;

use parking_lot::Mutex;
use rune::{El, Tx, col, row, text};
use rune_kit::{ButtonVariant, ControlSize, Kit, Spinner};
use serde_json::Value;
use ui_sdk::{AgentPolicy, ChangeSource, ComponentAdapter, ComponentHandle, ComponentKind, ComponentRef, ComponentSnapshot, Registry, SdkError, WorkAction};

use super::Binding;
use super::chrome::{TxHandler, button_label_text, render_styled_button};

type PressHandler = Arc<dyn Fn(ChangeSource) -> Result<Value, SdkError> + Send + Sync>;

struct ButtonState {
    id: String,
    label: String,
    display_label: Option<String>,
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
                display_label: None,
                row: None,
                disabled: false,
                policy: AgentPolicy::default(),
                press_count: 0,
                on_press: None,
                binding: None,
            })),
        }
    }

    /// Sets concise visible text rendered on screen while keeping [`Self::label`] as the
    /// accessible and agent-bridge name.
    #[must_use]
    pub fn with_display_label(self, display_label: impl Into<String>) -> Self {
        self.inner.lock().display_label = Some(display_label.into());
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

    /// Optional concise visible text rendered on screen instead of [`Self::label`].
    #[must_use]
    pub fn display_label(&self) -> Option<String> {
        self.inner.lock().display_label.clone()
    }

    /// Updates or clears the concise visible text rendered on screen.
    pub fn set_display_label(&self, display_label: Option<String>) {
        self.inner.lock().display_label = display_label;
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
///
/// If [`ButtonModel::display_label`] is set to a non-empty string, it is rendered visibly while
/// [`ButtonModel::label`] stays the accessible and agent-bridge name.
#[must_use]
pub fn button<S: 'static>(model: &ButtonModel, kit: &Kit, variant: ButtonVariant) -> El {
    render_button::<S>(model, None, kit, variant)
}

/// Renders a [`ButtonModel`] with explicit concise visible text while keeping
/// [`ButtonModel::label`] as the accessible and agent-bridge name.
#[must_use]
pub fn button_with_text<S: 'static>(model: &ButtonModel, display_text: impl Into<String>, kit: &Kit, variant: ButtonVariant) -> El {
    render_button::<S>(model, Some(display_text.into()), kit, variant)
}

fn render_button<S: 'static>(model: &ButtonModel, visible_override: Option<String>, kit: &Kit, variant: ButtonVariant) -> El {
    let id = model.id();
    let accessible_label = model.label();
    let visible_label = visible_override.or_else(|| model.display_label()).filter(|s| !s.is_empty()).unwrap_or_else(|| accessible_label.clone());
    let disabled = model.is_disabled();
    let m = model.clone();

    let on_press: Option<TxHandler<S>> = if disabled {
        None
    } else {
        Some(Box::new(move |_s: &mut S, tx: &mut Tx| {
            let source = if tx.by_keys() { ChangeSource::Keyboard } else { ChangeSource::Mouse };
            let _ = m.press(source);
        }))
    };

    render_styled_button::<S>(
        accessible_label,
        move |font, ink| button_label_text(visible_label, font, ink),
        kit,
        variant,
        ControlSize::Large,
        disabled,
        on_press,
    )
    .key(id)
}

/// Renders a [`WorkAction`] using a flat styled button with pending spinner, disabled lock,
/// and inline error text.
#[must_use]
pub fn work_button<S: 'static>(action: &WorkAction, kit: &Kit, variant: ButtonVariant, on_user_press: impl Fn(&mut S, &mut Tx) + 'static) -> El {
    render_work_button(action, None, kit, variant, on_user_press)
}

/// Renders a [`WorkAction`] with explicit concise visible button text while keeping the action's
/// registered label as the accessible and agent-bridge name.
#[must_use]
pub fn work_button_with_text<S: 'static>(action: &WorkAction, display_text: impl Into<String>, kit: &Kit, variant: ButtonVariant, on_user_press: impl Fn(&mut S, &mut Tx) + 'static) -> El {
    render_work_button(action, Some(display_text.into()), kit, variant, on_user_press)
}

fn render_work_button<S: 'static>(action: &WorkAction, visible_override: Option<String>, kit: &Kit, variant: ButtonVariant, on_user_press: impl Fn(&mut S, &mut Tx) + 'static) -> El {
    let snap = action.inspect();
    let accessible_label = snap.label.unwrap_or_else(|| snap.id.clone());
    let visible_label = visible_override.filter(|s| !s.is_empty()).unwrap_or_else(|| accessible_label.clone());
    let pending = snap.pending;
    let disabled = snap.disabled || pending;
    let error = snap.error;
    let key = snap.id;

    let btn_el = if pending {
        let spinner = Spinner::new().size(14.0).color(kit.c.text_muted).build(kit);
        let text_label = format!("{visible_label}…");
        render_styled_button::<S>(
            accessible_label,
            move |font, ink| row().gap(6.0).center_y().child(spinner).child(text(text_label).font(font).color(ink)),
            kit,
            ButtonVariant::Loading,
            ControlSize::Large,
            true,
            None,
        )
    } else {
        let on_press: Option<TxHandler<S>> = if disabled { None } else { Some(Box::new(on_user_press)) };
        render_styled_button::<S>(
            accessible_label,
            move |font, ink| button_label_text(visible_label, font, ink),
            kit,
            variant,
            ControlSize::Large,
            disabled,
            on_press,
        )
    };

    let mut container = col().key(key).gap(4.0).items_start().child(btn_el);
    if let Some(err) = error {
        container = container.child(text(err).font(kit.ty.small).color(kit.c.danger.fg));
    }
    container
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rune::{Cx, El, Env, Runtime, row};
    use rune_kit::{ButtonVariant, Kit};
    use serde_json::json;
    use ui_sdk::{AgentBridge, AgentStep, ChangeSource, Registry, WorkAction};

    use super::{ButtonModel, button, button_with_text, work_button_with_text};

    #[derive(Clone)]
    struct ActionTestState {
        full_btn: ButtonModel,
        short_btn: ButtonModel,
        override_btn: ButtonModel,
        work: WorkAction,
        work_clicks: Arc<AtomicUsize>,
    }

    fn action_view(state: &ActionTestState, _cx: &mut Cx<ActionTestState>) -> El {
        let kit = Kit::neutral(true);
        let clicks = Arc::clone(&state.work_clicks);
        row()
            .gap(8.0)
            .items_start()
            .child(button::<ActionTestState>(&state.full_btn, &kit, ButtonVariant::Neutral))
            .child(button::<ActionTestState>(&state.short_btn, &kit, ButtonVariant::Neutral))
            .child(button_with_text::<ActionTestState>(&state.override_btn, "Watch", &kit, ButtonVariant::Contrast))
            .child(work_button_with_text::<ActionTestState>(&state.work, "Clear", &kit, ButtonVariant::Outline, move |_, _| {
                clicks.fetch_add(1, Ordering::Relaxed);
            }))
    }

    #[tokio::test]
    async fn display_labels_keep_accessible_and_agent_names_while_rendering_concise_text() {
        let registry = Registry::new();
        let full_btn = ButtonModel::new("show-full", "Show browser window");
        let short_btn = ButtonModel::new("show-short", "Show browser window").with_display_label("Show");
        let override_btn = ButtonModel::new("watch-item", "Watch iPhone 16");
        let work = WorkAction::new("clear-amazon", "Clear Amazon: stopped").on_press(|_| Ok(json!("cleared")));

        assert_eq!(short_btn.display_label().as_deref(), Some("Show"));
        let _handles = [full_btn.register(&registry), short_btn.register(&registry), override_btn.register(&registry), work.register(&registry)];

        // Agent bridge resolves controls by their full accessible labels.
        let bridge = AgentBridge::new(registry);
        let snap = bridge.snapshot();
        assert_eq!(snap.iter().filter(|c| c.label.as_deref() == Some("Show browser window")).count(), 2);
        assert!(snap.iter().any(|c| c.label.as_deref() == Some("Watch iPhone 16")));
        assert!(snap.iter().any(|c| c.label.as_deref() == Some("Clear Amazon: stopped")));

        let res = bridge.act(vec![AgentStep::new("Watch iPhone 16", "press"), AgentStep::new("Clear Amazon: stopped", "press")]).await;
        assert!(res.ok, "expected agent press by accessible name to succeed: {:?}", res.error);
        assert_eq!(override_btn.press_count(), 1);

        // Render in headless Rune runtime: verify concise visible width + preserved AccessKit names.
        let work_clicks = Arc::new(AtomicUsize::new(0));
        let state = ActionTestState {
            full_btn,
            short_btn: short_btn.clone(),
            override_btn: override_btn.clone(),
            work: work.clone(),
            work_clicks: Arc::clone(&work_clicks),
        };
        let mut rt = Runtime::new(state, action_view, (800.0, 200.0), Env::new(true, 1.0));
        rt.frame(0.0);

        let full_rect = rt.presented("show-full").map(|(r, _)| r);
        let short_rect = rt.presented("show-short").map(|(r, _)| r);
        let (Some(full_r), Some(short_r)) = (full_rect, short_rect) else {
            panic!("expected both show-full and show-short buttons to be laid out");
        };
        let full_w = full_r[2];
        let short_w = short_r[2];
        assert!(
            short_w < full_w,
            "concise display label 'Show' ({short_w}pt) should render narrower than 'Show browser window' ({full_w}pt)"
        );

        let tree = rt.accessibility_tree();
        let names: Vec<&str> = tree.nodes.iter().filter_map(|(_, node)| node.label()).collect();
        assert!(names.contains(&"Show browser window"), "missing accessible label in a11y tree: {names:?}");
        assert!(names.contains(&"Watch iPhone 16"), "missing accessible label in a11y tree: {names:?}");
        assert!(names.contains(&"Clear Amazon: stopped"), "missing accessible label in a11y tree: {names:?}");

        // Clicking rendered buttons triggers their handlers.
        if let Some((x, y)) = rt.find("show-short") {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        }
        assert_eq!(short_btn.press_count(), 1);

        if let Some((x, y)) = rt.find("clear-amazon") {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.0);
        }
        assert_eq!(work_clicks.load(Ordering::Relaxed), 1);

        // Pending work button keeps its accessible name while displaying concise "Clear…".
        assert!(work.try_start(ChangeSource::Mouse));
        rt.invalidate();
        rt.frame(0.0);
        let pending_tree = rt.accessibility_tree();
        let pending_names: Vec<&str> = pending_tree.nodes.iter().filter_map(|(_, node)| node.label()).collect();
        assert!(pending_names.contains(&"Clear Amazon: stopped"));

        short_btn.set_display_label(None);
        assert_eq!(short_btn.display_label(), None);
    }

    #[test]
    fn button_chrome_keeps_secondary_strictly_neutral_and_disabled_primary_distinct() {
        use rune::oklch;

        use crate::widgets::chrome;

        for dark in [false, true] {
            let mut kit = Kit::neutral(dark);
            // Simulate a green-accented brand theme (like 3BG).
            kit.c.bg_accent = oklch(0.60, 0.16, 150.0);
            kit.c.bg_contrast = oklch(0.60, 0.16, 150.0);
            kit.c.text_contrast = rune::Color::WHITE;

            // Secondary variants must be strictly neutral (zero chroma) with visible 1px border.
            for variant in [ButtonVariant::Neutral, ButtonVariant::Outline, ButtonVariant::Ghost] {
                let c = chrome::button_chrome(&kit, variant, false);
                let fill_lab = c.fill.to_oklab();
                let chroma = fill_lab[1].hypot(fill_lab[2]);
                assert!(chroma < 0.005, "secondary {variant:?} (dark={dark}) must be neutral, got chroma={chroma}");
                let border = c.border.expect("secondary button must carry a visible border");
                assert!(border.a >= 0.10, "secondary {variant:?} (dark={dark}) border alpha must be visible, got {}", border.a);
            }

            // Primary solid buttons carry no outer border ring.
            for primary_variant in [ButtonVariant::Contrast, ButtonVariant::Submit] {
                let primary = chrome::button_chrome(&kit, primary_variant, false);
                assert!(primary.border.is_none(), "primary {primary_variant:?} (dark={dark}) must not draw an outer border ring");
            }

            // Disabled primary: muted accent tint (still reads as the primary), borderless, clearly
            // weaker than enabled, legible label, and never fainter than a secondary Cancel.
            let enabled_primary = chrome::button_chrome(&kit, ButtonVariant::Contrast, false);
            let disabled_primary = chrome::button_chrome(&kit, ButtonVariant::Contrast, true);
            let en_lab = enabled_primary.fill.to_oklab();
            let dis_lab = disabled_primary.fill.to_oklab();
            let en_chroma = en_lab[1].hypot(en_lab[2]);
            let dis_chroma = dis_lab[1].hypot(dis_lab[2]);
            assert!(disabled_primary.border.is_none(), "disabled primary (dark={dark}) must not draw a grey border");
            assert!(
                dis_chroma > 0.03 && dis_chroma < en_chroma * 0.7,
                "disabled primary (dark={dark}) must be a muted accent tint: chroma={dis_chroma:.3} vs enabled {en_chroma:.3}"
            );
            let hue = |l: [f32; 4]| l[2].atan2(l[1]);
            assert!((hue(dis_lab) - hue(en_lab)).abs() < 0.2, "disabled primary (dark={dark}) must keep the accent hue");
            let ink_delta = (disabled_primary.ink.to_oklab()[0] - dis_lab[0]).abs();
            assert!(ink_delta >= 0.22, "disabled primary text must remain legible (dark={dark}): delta={ink_delta:.3}");
            let surface_l = chrome::dialog_surface(&kit).to_oklab()[0];
            let off_surface = (dis_lab[0] - surface_l).abs();
            assert!(
                off_surface >= 0.08,
                "disabled primary (dark={dark}) must stand clearly off the surface, not vanish into it: dL={off_surface:.3}"
            );

            // Neutral-themed kit: disabled primary still differs from enabled and stays legible.
            let neutral = Kit::neutral(dark);
            let n_en = chrome::button_chrome(&neutral, ButtonVariant::Contrast, false);
            let n_dis = chrome::button_chrome(&neutral, ButtonVariant::Contrast, true);
            assert_ne!(n_en.fill, n_dis.fill);
            let n_delta = (n_dis.ink.to_oklab()[0] - n_dis.fill.to_oklab()[0]).abs();
            assert!(n_delta >= 0.22, "neutral disabled primary text must remain legible (dark={dark}): delta={n_delta:.3}");

            if dark {
                for sec_variant in [ButtonVariant::Neutral, ButtonVariant::Outline] {
                    let sec = chrome::button_chrome(&kit, sec_variant, false);
                    let border = sec.border.expect("dark secondary button must carry a subtle hairline border");
                    assert!(border.a <= 0.12, "dark secondary {sec_variant:?} border must stay subtle (<= 0.12), got {}", border.a);
                }
            }
        }
    }
}
