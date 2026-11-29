pub mod actions;
pub mod feedback;
pub mod inputs;
pub mod navigation;
pub mod overlays;
pub mod selection;

use serde_json::Value;
use ui_sdk::{ChangeSource, ComponentRef, Registry};

#[derive(Clone)]
pub(crate) struct Binding {
    pub registry: Registry,
    pub r#ref: ComponentRef,
}

impl Binding {
    pub fn emit(&self, key: &str, value: Value, previous: Value, reason: &str, source: ChangeSource) {
        self.registry.report_change(&self.r#ref, key, value, previous, reason, source);
    }
}

pub use actions::{ButtonModel, button, work_button};
pub use feedback::{meter, progress};
pub use inputs::{PasswordFieldModel, TextFieldModel, field, number_input, otp_input, password_input, text_input};
pub use navigation::{collapsible, scroll_area, separator, tabs, virtual_list};
pub use overlays::{confirm_dialog, dialog, menu, popover, toast_region, tooltip};
pub use selection::{CheckboxModel, ToggleChipsLook, autocomplete, checkbox, radio_group, segmented_control, select, switch, toggle_chips};
