pub mod collapsible;
pub mod confirm;
pub mod dialog;
pub mod menu;
pub mod meter;
pub mod number;
pub mod otp;
pub mod popover;
pub mod radio;
pub mod segmented;
pub mod select;
pub mod switch;
pub mod tabs;
pub mod toast;
pub mod toggle_group;
pub mod virtual_list;
pub mod work_action;

pub use collapsible::Collapsible;
pub use confirm::{ConfirmController, ConfirmRequest};
pub use dialog::{Dialog, DialogButton};
pub use menu::{Menu, MenuActionItem};
pub use meter::{Meter, Progress};
pub use number::NumberInput;
pub use otp::OtpInput;
pub use popover::Popover;
pub use radio::{RadioGroup, RadioOption};
pub use segmented::SegmentedControl;
pub use select::{Autocomplete, Select};
pub use switch::Switch;
pub use tabs::{TabItem, Tabs};
pub use toast::{ToastMessage, ToastQueue, ToastTone};
pub use toggle_group::{ToggleGroup, ToggleOption};
pub use virtual_list::VirtualList;
pub use work_action::{WorkAction, WorkState};

use crate::registry::Registry;
use crate::types::{ChangeSource, ComponentRef};
use serde_json::Value;

#[derive(Clone)]
pub(crate) struct RegistryBinding {
    pub registry: Registry,
    pub r#ref: ComponentRef,
}

impl RegistryBinding {
    pub fn emit(&self, key: &str, value: Value, previous: Value, reason: &str, source: ChangeSource) {
        self.registry.report_change(&self.r#ref, key, value, previous, reason, source);
    }
}
