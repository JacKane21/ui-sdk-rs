pub mod actions;
pub(crate) mod chrome;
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

pub use actions::{ButtonModel, button, button_with_text, work_button, work_button_with_text};
pub use feedback::{meter, progress};
pub use inputs::{PasswordFieldModel, TextFieldModel, TextInputOptions, field, number_input, otp_input, password_input, password_input_with_options, text_input, text_input_with_options};
pub use navigation::{collapsible, scroll_area, separator, tabs, virtual_list};
pub use overlays::{DialogOptions, MenuOptions, confirm_dialog, dialog, dialog_with_options, menu, menu_with_options, popover, toast_region, tooltip};
pub use selection::{CheckboxModel, SegmentedOptions, ToggleChipsLook, autocomplete, checkbox, radio_group, segmented_control, segmented_control_with_options, select, switch, toggle_chips};
