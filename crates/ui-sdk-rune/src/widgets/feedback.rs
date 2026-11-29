use rune::{El, col, row, spacer, text};
use rune_kit::{Kit, Progress as KitProgress};
use ui_sdk::{Meter, Progress};

/// Renders a [`ui_sdk::Meter`] gauge with its label, optional level words, and progress track.
#[must_use]
pub fn meter(model: &Meter, kit: &Kit) -> El {
    let id = model.id();
    let label = model.label();
    let frac = model.fraction();
    let words = model.words();

    let mut header = row().w_full().center_y().gap(8.0).child(text(label.clone()).font(kit.ty.small).color(kit.c.text_base)).child(spacer());
    if let Some(words_text) = &words {
        header = header.child(text(words_text.clone()).font(kit.ty.small).color(kit.c.text_muted));
    }

    let bar = KitProgress::new(Some(frac)).build(kit);

    let mut root = col().key(id).role("meter").label(label).w_full().gap(4.0).child(header).child(bar);
    if let Some(words_text) = words {
        root = root.a11y_value(words_text);
    }
    root
}

/// Renders a [`ui_sdk::Progress`] bar (determinate or indeterminate) using [`rune_kit::Progress`].
#[must_use]
pub fn progress(model: &Progress, kit: &Kit) -> El {
    let id = model.id();
    let label = model.label();
    let frac = model.value().map(|v| v.clamp(0.0, 1.0) as f32);
    let show_val = model.shows_value();
    let status = model.status_text();

    let mut bar = KitProgress::new(frac).label(label);
    if show_val {
        bar = bar.show_value();
    }

    let bar_el = bar.build(kit);
    if let Some(status_text) = status {
        col().key(id).w_full().gap(4.0).child(bar_el).child(text(status_text).font(kit.ty.small).color(kit.c.text_muted))
    } else {
        bar_el.key(id)
    }
}
