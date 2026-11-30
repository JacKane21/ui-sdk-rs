use rune::{Color, El, Shadow, TextStyle, Tx, el, oklch, row, text};
use rune_kit::{ButtonMetrics, ButtonVariant, ControlSize, Kit};

/// Boxed UI event handler invoked with mutable application state and a Rune transaction.
pub(crate) type TxHandler<S> = Box<dyn Fn(&mut S, &mut Tx) + 'static>;

/// Default modal backdrop blur (Gaussian sigma in points) applied under the scrim so page text
/// behind a modal softens instead of being sliced crisply at the panel edges.
pub(crate) const DIALOG_BACKDROP_BLUR: f32 = 6.0;

/// Default modal backdrop scrim tint drawn over the blurred page: lighter than a flat scrim
/// because the blur already pushes the page back.
#[must_use]
pub(crate) fn dialog_scrim(kit: &Kit) -> Color {
    if kit.dark { Color::BLACK.alpha(0.60) } else { oklch(0.22, 0.01, 265.0).alpha(0.30) }
}

/// Interpolates `t` of the way from `a` to `b` in Oklab (perceptually even blend).
#[must_use]
pub(crate) fn mix_oklab(a: Color, b: Color, t: f32) -> Color {
    let [la, aa, ba, xa] = a.to_oklab();
    let [lb, ab, bb, xb] = b.to_oklab();
    let m = |x: f32, y: f32| x + (y - x) * t;
    Color::from_oklab([m(la, lb), m(aa, ab), m(ba, bb), m(xa, xb)])
}

/// Modal card fill: crisp white in light mode; clearly lifted surface above `kit.c.page` in dark mode.
#[must_use]
pub(crate) fn dialog_surface(kit: &Kit) -> Color {
    if !kit.dark {
        return if kit.c.bg_base.luminance() >= 0.90 { kit.c.bg_base } else { Color::WHITE };
    }
    let [lp, _, _, _] = kit.c.page.to_oklab();
    let [ls, a_s, b_s, _] = kit.c.layer_01.to_oklab();
    let [lb, _, _, _] = kit.c.bg_base.to_oklab();
    let l = ls.max(lb).max(lp + 0.085).clamp(0.26, 0.35);
    Color::from_oklab([l, a_s.clamp(-0.005, 0.005), b_s.clamp(-0.005, 0.005), 1.0])
}

/// Crisp 1px modal panel border in both light and dark modes.
#[must_use]
pub(crate) fn dialog_border(kit: &Kit) -> Color {
    if kit.dark { Color::WHITE.alpha(0.18) } else { Color::BLACK.alpha(0.12) }
}

/// Full-bleed hairline divider rule between modal header, body, and footer.
#[must_use]
pub(crate) fn dialog_divider(kit: &Kit) -> Color {
    if kit.dark { Color::WHITE.alpha(0.11) } else { Color::BLACK.alpha(0.09) }
}

/// Layered drop shadows (deep ambient, mid key, tight contact) that lift dialogs cleanly off
/// the blurred, dimmed backdrop.
#[must_use]
pub(crate) fn dialog_shadows(kit: &Kit) -> [Shadow; 3] {
    let sh = |y: f32, blur: f32, spread: f32, a: f32| Shadow {
        x: 0.0,
        y,
        blur,
        spread,
        color: Color::BLACK.alpha(a),
        inset: false,
    };
    if kit.dark {
        [sh(24.0, 56.0, -6.0, 0.70), sh(8.0, 20.0, -4.0, 0.48), sh(1.0, 3.0, 0.0, 0.40)]
    } else {
        [sh(24.0, 48.0, -8.0, 0.20), sh(8.0, 16.0, -4.0, 0.10), sh(1.0, 3.0, 0.0, 0.08)]
    }
}

/// Default modal title typography: crisp 16pt semibold, honoring explicit `kit.metrics.dialog.title`.
#[must_use]
pub(crate) fn dialog_title_style(kit: &Kit) -> TextStyle {
    kit.metrics.dialog.and_then(|m| m.title).unwrap_or_else(|| TextStyle {
        size: 16.0,
        weight: 600.0,
        line_height: 22.0,
        tracking: -0.2,
        ..kit.ty.ui_medium
    })
}

/// Distinct editable input surface in both light and dark modes.
#[must_use]
pub(crate) fn input_surface(kit: &Kit) -> Color {
    if !kit.dark {
        return Color::WHITE;
    }
    let [_, a, b, _] = kit.c.page.to_oklab();
    Color::from_oklab([0.205, a.clamp(-0.004, 0.004), b.clamp(-0.004, 0.004), 1.0])
}

/// Clear 1px neutral input border that stays visible in dark mode and neutral in light mode.
#[must_use]
pub(crate) fn input_border(kit: &Kit) -> Color {
    if kit.dark { Color::WHITE.alpha(0.18) } else { Color::BLACK.alpha(0.16) }
}

/// Muted surface for disabled inputs.
#[must_use]
pub(crate) fn input_disabled_surface(kit: &Kit) -> Color {
    if kit.dark { oklch(0.185, 0.0, 0.0) } else { oklch(0.955, 0.0, 0.0) }
}

/// Subtle border for disabled inputs.
#[must_use]
pub(crate) fn input_disabled_border(kit: &Kit) -> Color {
    if kit.dark { Color::WHITE.alpha(0.10) } else { Color::BLACK.alpha(0.10) }
}

/// Subtle neutral hover wash for inputs.
#[must_use]
pub(crate) fn input_hover_overlay(kit: &Kit) -> Color {
    if kit.dark { Color::WHITE.alpha(0.04) } else { Color::BLACK.alpha(0.025) }
}

/// Elevated popup/listbox surface for selects and autocomplete menus.
#[must_use]
pub(crate) fn popup_surface(kit: &Kit) -> Color {
    dialog_surface(kit)
}

/// Crisp 1px border for popups and listboxes.
#[must_use]
pub(crate) fn popup_border(kit: &Kit) -> Color {
    dialog_border(kit)
}

/// Floating shadow for dropdowns and popups.
#[must_use]
pub(crate) fn popup_shadows(kit: &Kit) -> [Shadow; 2] {
    if kit.dark {
        [
            Shadow {
                x: 0.0,
                y: 10.0,
                blur: 24.0,
                spread: -2.0,
                color: Color::BLACK.alpha(0.55),
                inset: false,
            },
            Shadow {
                x: 0.0,
                y: 2.0,
                blur: 6.0,
                spread: 0.0,
                color: Color::BLACK.alpha(0.35),
                inset: false,
            },
        ]
    } else {
        [
            Shadow {
                x: 0.0,
                y: 8.0,
                blur: 20.0,
                spread: -4.0,
                color: Color::BLACK.alpha(0.12),
                inset: false,
            },
            Shadow {
                x: 0.0,
                y: 2.0,
                blur: 6.0,
                spread: -1.0,
                color: Color::BLACK.alpha(0.06),
                inset: false,
            },
        ]
    }
}

/// Clones `kit` with crisp inset 1px input borders, distinct dark-mode input fill, and lifted
/// dropdown surface so [`rune_kit::Select`] renders cleanly without clipping right edges.
#[must_use]
pub(crate) fn select_kit(kit: &Kit) -> Kit {
    let mut k = kit.clone();
    k.c.bg_base = input_surface(kit);
    k.c.layer_01 = popup_surface(kit);
    k.c.hover = input_hover_overlay(kit);
    k.ring = None;
    let border_ring = Shadow {
        x: 0.0,
        y: 0.0,
        blur: 0.0,
        spread: 1.0,
        color: input_border(kit),
        inset: true,
    };
    k.elevation = k.elevation.with_input(vec![border_ring]);
    let [s1, s2] = popup_shadows(kit);
    let popup_ring = Shadow {
        x: 0.0,
        y: 0.0,
        blur: 0.0,
        spread: 1.0,
        color: popup_border(kit),
        inset: true,
    };
    k.elevation.floating = vec![s1, s2, popup_ring];
    k
}

/// Resolved solid-fill colors for [`crate::switch`] (no gradients, unmistakable OFF vs ON).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SwitchPalette {
    pub track_fill: Color,
    pub track_border: Color,
    pub thumb_fill: Color,
    pub thumb_border: Option<Color>,
    pub thumb_shadow: Option<Shadow>,
    pub hover_overlay: Color,
}

#[must_use]
pub(crate) fn switch_palette(kit: &Kit, checked: bool) -> SwitchPalette {
    if checked {
        let accent = kit.c.bg_accent;
        let thumb_fill = if accent.luminance() > 0.72 { kit.c.text_contrast } else { Color::WHITE };
        SwitchPalette {
            track_fill: accent,
            track_border: if kit.dark { Color::WHITE.alpha(0.14) } else { Color::BLACK.alpha(0.10) },
            thumb_fill,
            thumb_border: None,
            thumb_shadow: Some(Shadow {
                x: 0.0,
                y: 1.0,
                blur: 2.0,
                spread: 0.0,
                color: Color::BLACK.alpha(if kit.dark { 0.32 } else { 0.18 }),
                inset: false,
            }),
            hover_overlay: if accent.luminance() > 0.55 { Color::BLACK.alpha(0.08) } else { Color::WHITE.alpha(0.10) },
        }
    } else if kit.dark {
        // Dark OFF: clearly recessed dark track + crisp light-neutral knob (just below the white ON thumb).
        SwitchPalette {
            track_fill: oklch(0.205, 0.0, 0.0),
            track_border: Color::WHITE.alpha(0.20),
            thumb_fill: oklch(0.86, 0.0, 0.0),
            thumb_border: None,
            thumb_shadow: Some(Shadow {
                x: 0.0,
                y: 1.0,
                blur: 2.0,
                spread: 0.0,
                color: Color::BLACK.alpha(0.50),
                inset: false,
            }),
            hover_overlay: Color::WHITE.alpha(0.06),
        }
    } else {
        // Light OFF: muted cool-neutral track + crisp solid white thumb (zero gradient smear).
        SwitchPalette {
            track_fill: oklch(0.84, 0.004, 265.0),
            track_border: Color::BLACK.alpha(0.10),
            thumb_fill: Color::WHITE,
            thumb_border: Some(Color::BLACK.alpha(0.10)),
            thumb_shadow: Some(Shadow {
                x: 0.0,
                y: 1.0,
                blur: 2.0,
                spread: 0.0,
                color: Color::BLACK.alpha(0.14),
                inset: false,
            }),
            hover_overlay: Color::BLACK.alpha(0.05),
        }
    }
}

/// Resolved colors for [`crate::segmented_control_with_options`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct SegmentedPalette {
    pub track_fill: Color,
    pub track_border: Color,
    pub active_fill: Color,
    pub active_border: Color,
    pub active_shadow: Shadow,
    pub active_ink: Color,
    pub inactive_ink: Color,
    pub hover_overlay: Color,
}

#[must_use]
pub(crate) fn segmented_palette(kit: &Kit) -> SegmentedPalette {
    if kit.dark {
        let [lp, _, _, _] = kit.c.page.to_oklab();
        let trough_l = (lp + 0.025).clamp(0.205, 0.235);
        let active_l = (trough_l + 0.19).clamp(0.40, 0.43);
        SegmentedPalette {
            track_fill: oklch(trough_l, 0.003, 265.0),
            track_border: Color::WHITE.alpha(0.12),
            active_fill: oklch(active_l, 0.004, 265.0),
            active_border: Color::WHITE.alpha(0.24),
            active_shadow: Shadow {
                x: 0.0,
                y: 1.0,
                blur: 3.0,
                spread: 0.0,
                color: Color::BLACK.alpha(0.50),
                inset: false,
            },
            active_ink: kit.c.text_base,
            inactive_ink: kit.c.text_muted,
            hover_overlay: Color::WHITE.alpha(0.06),
        }
    } else {
        SegmentedPalette {
            track_fill: oklch(0.935, 0.004, 265.0),
            track_border: Color::BLACK.alpha(0.09),
            active_fill: Color::WHITE,
            active_border: Color::BLACK.alpha(0.12),
            active_shadow: Shadow {
                x: 0.0,
                y: 1.0,
                blur: 2.0,
                spread: 0.0,
                color: Color::BLACK.alpha(0.10),
                inset: false,
            },
            active_ink: kit.c.text_base,
            inactive_ink: kit.c.text_muted,
            hover_overlay: Color::BLACK.alpha(0.045),
        }
    }
}

/// Visual chrome for a flat, strictly-neutral-or-primary button with crisp borders and
/// unmistakable disabled styling.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ButtonChrome {
    pub fill: Color,
    pub border: Option<Color>,
    pub shadow: Option<Shadow>,
    pub hover: Color,
    pub pressed: Color,
    pub ink: Color,
}

#[must_use]
pub(crate) fn button_chrome(kit: &Kit, variant: ButtonVariant, disabled: bool) -> ButtonChrome {
    if disabled {
        return match variant {
            ButtonVariant::Contrast | ButtonVariant::Submit => disabled_primary_chrome(kit, variant),
            ButtonVariant::Loading => {
                if kit.dark {
                    ButtonChrome {
                        fill: oklch(0.24, 0.0, 0.0),
                        border: Some(Color::WHITE.alpha(0.12)),
                        shadow: None,
                        hover: Color::TRANSPARENT,
                        pressed: Color::TRANSPARENT,
                        ink: kit.c.text_muted,
                    }
                } else {
                    ButtonChrome {
                        fill: oklch(0.94, 0.0, 0.0),
                        border: Some(Color::BLACK.alpha(0.10)),
                        shadow: None,
                        hover: Color::TRANSPARENT,
                        pressed: Color::TRANSPARENT,
                        ink: kit.c.text_muted,
                    }
                }
            }
            ButtonVariant::Ghost | ButtonVariant::GhostMuted | ButtonVariant::GhostFaint => {
                if kit.dark {
                    ButtonChrome {
                        fill: Color::TRANSPARENT,
                        border: Some(Color::WHITE.alpha(0.07)),
                        shadow: None,
                        hover: Color::TRANSPARENT,
                        pressed: Color::TRANSPARENT,
                        ink: oklch(0.46, 0.0, 0.0),
                    }
                } else {
                    ButtonChrome {
                        fill: Color::TRANSPARENT,
                        border: Some(Color::BLACK.alpha(0.07)),
                        shadow: None,
                        hover: Color::TRANSPARENT,
                        pressed: Color::TRANSPARENT,
                        ink: oklch(0.62, 0.0, 0.0),
                    }
                }
            }
            ButtonVariant::Neutral | ButtonVariant::Outline | ButtonVariant::Danger | ButtonVariant::Warning => {
                if kit.dark {
                    ButtonChrome {
                        fill: oklch(0.215, 0.0, 0.0),
                        border: Some(Color::WHITE.alpha(0.09)),
                        shadow: None,
                        hover: Color::TRANSPARENT,
                        pressed: Color::TRANSPARENT,
                        ink: oklch(0.50, 0.0, 0.0),
                    }
                } else {
                    ButtonChrome {
                        fill: oklch(0.955, 0.0, 0.0),
                        border: Some(Color::BLACK.alpha(0.09)),
                        shadow: None,
                        hover: Color::TRANSPARENT,
                        pressed: Color::TRANSPARENT,
                        ink: oklch(0.58, 0.0, 0.0),
                    }
                }
            }
        };
    }

    let neutral_secondary = |ink: Color| -> ButtonChrome {
        if kit.dark {
            ButtonChrome {
                fill: Color::WHITE.alpha(0.05),
                border: Some(Color::WHITE.alpha(0.11)),
                shadow: None,
                hover: Color::WHITE.alpha(0.08),
                pressed: Color::WHITE.alpha(0.13),
                ink,
            }
        } else {
            ButtonChrome {
                fill: Color::WHITE,
                border: Some(Color::BLACK.alpha(0.15)),
                shadow: Some(Shadow {
                    x: 0.0,
                    y: 1.0,
                    blur: 1.5,
                    spread: 0.0,
                    color: Color::BLACK.alpha(0.05),
                    inset: false,
                }),
                hover: Color::BLACK.alpha(0.04),
                pressed: Color::BLACK.alpha(0.08),
                ink,
            }
        }
    };

    match variant {
        ButtonVariant::Contrast | ButtonVariant::Submit => {
            let (fill, ink) = if variant == ButtonVariant::Submit {
                (kit.c.bg_icon_button_contrast, kit.c.submit_fg)
            } else {
                (kit.c.bg_contrast, kit.c.text_contrast)
            };
            let light_fill = fill.luminance() > 0.5;
            ButtonChrome {
                fill,
                border: None,
                shadow: None,
                hover: if light_fill { Color::BLACK.alpha(0.08) } else { Color::WHITE.alpha(0.10) },
                pressed: if light_fill { Color::BLACK.alpha(0.15) } else { Color::WHITE.alpha(0.18) },
                ink,
            }
        }
        ButtonVariant::Neutral => neutral_secondary(kit.c.text_base),
        ButtonVariant::Danger => neutral_secondary(kit.c.danger.fg),
        ButtonVariant::Warning => neutral_secondary(kit.c.warning.fg),
        ButtonVariant::Outline => {
            if kit.dark {
                ButtonChrome {
                    fill: Color::WHITE.alpha(0.04),
                    border: Some(Color::WHITE.alpha(0.12)),
                    shadow: None,
                    hover: Color::WHITE.alpha(0.08),
                    pressed: Color::WHITE.alpha(0.13),
                    ink: kit.c.text_base,
                }
            } else {
                ButtonChrome {
                    fill: Color::WHITE,
                    border: Some(Color::BLACK.alpha(0.16)),
                    shadow: None,
                    hover: Color::BLACK.alpha(0.04),
                    pressed: Color::BLACK.alpha(0.08),
                    ink: kit.c.text_base,
                }
            }
        }
        ButtonVariant::Ghost => {
            if kit.dark {
                ButtonChrome {
                    fill: Color::WHITE.alpha(0.03),
                    border: Some(Color::WHITE.alpha(0.11)),
                    shadow: None,
                    hover: Color::WHITE.alpha(0.07),
                    pressed: Color::WHITE.alpha(0.12),
                    ink: kit.c.text_base,
                }
            } else {
                ButtonChrome {
                    fill: Color::BLACK.alpha(0.025),
                    border: Some(Color::BLACK.alpha(0.11)),
                    shadow: None,
                    hover: Color::BLACK.alpha(0.06),
                    pressed: Color::BLACK.alpha(0.10),
                    ink: kit.c.text_base,
                }
            }
        }
        ButtonVariant::GhostMuted | ButtonVariant::GhostFaint => {
            let ink = if variant == ButtonVariant::GhostFaint { kit.c.text_faint } else { kit.c.text_muted };
            if kit.dark {
                ButtonChrome {
                    fill: Color::TRANSPARENT,
                    border: Some(Color::WHITE.alpha(0.10)),
                    shadow: None,
                    hover: Color::WHITE.alpha(0.07),
                    pressed: Color::WHITE.alpha(0.12),
                    ink,
                }
            } else {
                ButtonChrome {
                    fill: Color::TRANSPARENT,
                    border: Some(Color::BLACK.alpha(0.09)),
                    shadow: None,
                    hover: Color::BLACK.alpha(0.05),
                    pressed: Color::BLACK.alpha(0.09),
                    ink,
                }
            }
        }
        ButtonVariant::Loading => button_chrome(kit, ButtonVariant::Loading, true),
    }
}

/// Fraction of the enabled primary fill blended into the surface for a disabled primary button.
pub(crate) const DISABLED_PRIMARY_TINT: f32 = 0.34;

fn contrast_ratio(a: Color, b: Color) -> f32 {
    let (la, lb) = (a.luminance(), b.luminance());
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Disabled primary: the primary fill blended ~34% into the surface it sits on, borderless, with
/// whichever accent-tinted label (deep accent or softened enabled ink) reads better on it. It
/// stays recognisably the primary action without ever looking pressable.
fn disabled_primary_chrome(kit: &Kit, variant: ButtonVariant) -> ButtonChrome {
    let enabled = button_chrome(kit, variant, false);
    let surface = dialog_surface(kit);
    let fill = mix_oklab(surface, enabled.fill, DISABLED_PRIMARY_TINT);
    let deep = mix_oklab(surface, enabled.fill, if kit.dark { 0.92 } else { 0.96 });
    let soft = mix_oklab(fill, enabled.ink, 0.62);
    let ink = if contrast_ratio(deep, fill) >= contrast_ratio(soft, fill) { deep } else { soft };
    ButtonChrome {
        fill,
        border: None,
        shadow: None,
        hover: Color::TRANSPARENT,
        pressed: Color::TRANSPARENT,
        ink,
    }
}

/// Renders a flat, cleanly bordered button with preserved accessibility semantics.
#[must_use]
pub(crate) fn render_styled_button<S: 'static>(
    accessible_label: String,
    content: impl FnOnce(TextStyle, Color) -> El,
    kit: &Kit,
    variant: ButtonVariant,
    size: ControlSize,
    disabled: bool,
    on_press: Option<TxHandler<S>>,
) -> El {
    let metrics = kit.metrics.button.unwrap_or_else(|| ButtonMetrics::kit(kit)).get(size);
    let gap = if size == ControlSize::Mini { 4.0 } else { 6.0 };
    let mut font = if variant == ButtonVariant::GhostMuted { kit.ty.ui } else { kit.ty.ui_medium };
    let small = if variant == ButtonVariant::GhostMuted { kit.ty.small } else { kit.ty.small_medium };
    match size {
        ControlSize::Small => font = small,
        ControlSize::Mini => font = TextStyle { size: 9.0, ..small },
        _ => {}
    }

    let interactive = variant != ButtonVariant::Loading;
    let enabled = !disabled && interactive;
    let chrome = button_chrome(kit, variant, !enabled);

    let mut btn = row()
        .role("button")
        .label(accessible_label)
        .h(metrics.height)
        .px(metrics.padding_x)
        .gap(gap)
        .center()
        .radius(metrics.radius)
        .fill(chrome.fill)
        .focusable(enabled)
        .disabled(!enabled)
        .focus_ring(2.0, 2.0, kit.c.border_focus)
        .child(content(font, chrome.ink).a11y_hidden());

    if let Some(border) = chrome.border {
        btn = btn.border(1.0, border);
    }
    if let Some(shadow) = chrome.shadow {
        btn = btn.box_shadow(shadow);
    }
    if enabled {
        btn = kit.interactive_with(btn, chrome.hover, chrome.pressed);
        if let Some(handler) = on_press {
            btn = btn.on_press_tx(move |s: &mut S, tx: &mut Tx| handler(s, tx));
        }
    }
    btn
}

/// Layout and state metadata for [`wrap_input_shell`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct InputShellSpec {
    pub key: &'static str,
    pub height: f32,
    pub radius: f32,
    pub padding_x: f32,
    pub focused: bool,
    pub invalid: bool,
    pub disabled: bool,
}

/// Wraps a plain [`rune_kit::TextInput`] in a crisp 1px-bordered, shrinkable input shell that
/// never clips its right edge inside flex rows and stays legible in dark mode.
#[must_use]
pub(crate) fn wrap_input_shell(spec: InputShellSpec, inner: El, prefix: Option<El>, kit: &Kit) -> El {
    let mut shell = row()
        .key(spec.key)
        .w_full()
        .shrink()
        .min_w(0.0)
        .h(spec.height)
        .center_y()
        .radius(spec.radius)
        .fill(if spec.disabled { input_disabled_surface(kit) } else { input_surface(kit) })
        .token_motion(kit.motion.control);

    if let Some(pfx) = prefix {
        shell = shell.role("textbox").pl(spec.padding_x).child(pfx);
    }
    shell = shell.child(el().grow(1.0).shrink().min_w(0.0).child(inner));

    if spec.disabled {
        shell.border(1.0, input_disabled_border(kit))
    } else if let Some(highlight) = kit.forced {
        let bordered = if spec.invalid {
            shell.border(2.0, kit.c.text_base).border_dash(4.0, 3.0)
        } else {
            shell.border(1.0, kit.c.text_base)
        };
        if spec.focused { bordered.outline(2.0, 2.0, highlight) } else { bordered }
    } else if spec.invalid {
        shell.border(1.5, kit.c.danger.fg)
    } else if spec.focused {
        shell.border(1.5, kit.c.border_focus)
    } else {
        shell.border(1.0, input_border(kit)).hover(input_hover_overlay(kit))
    }
}

/// Helper to create a clean text label node inside buttons.
#[must_use]
pub(crate) fn button_label_text(visible: String, font: TextStyle, ink: Color) -> El {
    text(visible).key("label").font(font).color(ink)
}
