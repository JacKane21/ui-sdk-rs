use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Stable mounted component identifier (e.g. `"c1"`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ComponentRef(pub String);

impl ComponentRef {
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ComponentRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for ComponentRef {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<String> for ComponentRef {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for ComponentRef {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// Component kind serialized as lowercase kebab-case matching `@ui-sdk/core`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ComponentKind {
    Button,
    TextField,
    PasswordField,
    NumberInput,
    OtpInput,
    Checkbox,
    Switch,
    RadioGroup,
    SegmentedControl,
    ToggleGroup,
    Select,
    Autocomplete,
    Dialog,
    AlertDialog,
    Menu,
    Popover,
    Tabs,
    Accordion,
    Collapsible,
    Slider,
    Meter,
    Progress,
    Toast,
    VirtualList,
    More,
    Custom(String),
}

/// Layout axis for directional controls such as [`crate::Tabs`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    #[default]
    Horizontal,
    Vertical,
}

impl Default for ComponentKind {
    fn default() -> Self {
        Self::Custom("component".to_owned())
    }
}

impl ComponentKind {
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Button => "button",
            Self::TextField => "text-field",
            Self::PasswordField => "password-field",
            Self::NumberInput => "number-input",
            Self::OtpInput => "otp-input",
            Self::Checkbox => "checkbox",
            Self::Switch => "switch",
            Self::RadioGroup => "radio-group",
            Self::SegmentedControl => "segmented-control",
            Self::ToggleGroup => "toggle-group",
            Self::Select => "select",
            Self::Autocomplete => "autocomplete",
            Self::Dialog => "dialog",
            Self::AlertDialog => "alert-dialog",
            Self::Menu => "menu",
            Self::Popover => "popover",
            Self::Tabs => "tabs",
            Self::Accordion => "accordion",
            Self::Collapsible => "collapsible",
            Self::Slider => "slider",
            Self::Meter => "meter",
            Self::Progress => "progress",
            Self::Toast => "toast",
            Self::VirtualList => "virtual-list",
            Self::More => "more",
            Self::Custom(name) => name.as_str(),
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name {
            "button" => Self::Button,
            "text-field" => Self::TextField,
            "password-field" => Self::PasswordField,
            "number-input" => Self::NumberInput,
            "otp-input" => Self::OtpInput,
            "checkbox" => Self::Checkbox,
            "switch" => Self::Switch,
            "radio-group" => Self::RadioGroup,
            "segmented-control" => Self::SegmentedControl,
            "toggle-group" => Self::ToggleGroup,
            "select" => Self::Select,
            "autocomplete" => Self::Autocomplete,
            "dialog" => Self::Dialog,
            "alert-dialog" => Self::AlertDialog,
            "menu" => Self::Menu,
            "popover" => Self::Popover,
            "tabs" => Self::Tabs,
            "accordion" => Self::Accordion,
            "collapsible" => Self::Collapsible,
            "slider" => Self::Slider,
            "meter" => Self::Meter,
            "progress" => Self::Progress,
            "toast" => Self::Toast,
            "virtual-list" => Self::VirtualList,
            "more" => Self::More,
            other => Self::Custom(other.to_owned()),
        }
    }
}

impl fmt::Display for ComponentKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for ComponentKind {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ComponentKind {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let name = String::deserialize(deserializer)?;
        Ok(Self::from_name(&name))
    }
}

/// Origin of a state change, matching `@ui-sdk/core`'s `ChangeSource`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeSource {
    Mouse,
    Touch,
    Pen,
    Keyboard,
    Virtual,
    Programmatic,
    Agent,
}

/// Wire representation of a selectable item (`{ value, label }`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentItem {
    pub value: String,
    pub label: String,
}

impl AgentItem {
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

/// Component item definition including disabled status (disabled is enforced locally, not serialized on wire items).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionItem {
    pub value: String,
    pub label: String,
    pub disabled: bool,
}

impl OptionItem {
    #[must_use]
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            disabled: false,
        }
    }

    #[must_use]
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    #[must_use]
    pub fn to_agent_item(&self) -> AgentItem {
        AgentItem {
            value: self.value.clone(),
            label: self.label.clone(),
        }
    }
}

/// One component as an agent sees it (wire-compatible with `@ui-sdk/core`'s `AgentComponent`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentComponent {
    #[serde(rename = "ref")]
    pub r#ref: ComponentRef,
    pub component: ComponentKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
    #[serde(flatten)]
    pub state: BTreeMap<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<AgentItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buttons: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub off_page: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub more: Option<usize>,
    #[serde(rename = "use", skip_serializing_if = "Option::is_none")]
    pub use_tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub actions: Vec<String>,
}

impl AgentComponent {
    /// Builds the truncation sentinel `{ ref: "more", component: "more", more: N, use: "query", actions: [] }`.
    #[must_use]
    pub fn more_sentinel(more: usize) -> Self {
        Self {
            r#ref: ComponentRef::new("more"),
            component: ComponentKind::More,
            label: None,
            row: None,
            state: BTreeMap::new(),
            items: None,
            text: None,
            buttons: None,
            pending: None,
            error: None,
            confirm: None,
            off_page: None,
            disabled: None,
            source: None,
            more: Some(more),
            use_tool: Some("query".to_owned()),
            note: None,
            actions: Vec::new(),
        }
    }
}

/// Settled change emitted by `subscribe` and buffered by `changes()`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObservedChange {
    #[serde(rename = "ref")]
    pub r#ref: ComponentRef,
    pub component: ComponentKind,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
    pub key: String,
    pub value: Value,
    pub previous: Value,
    pub reason: String,
    pub source: ChangeSource,
}

/// State diff recorded per step inside `ActStepResult`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentChange {
    pub component: ComponentKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub key: String,
    pub value: Value,
}

/// One step requested in `act`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentStep {
    #[serde(rename = "ref")]
    pub r#ref: String,
    pub action: String,
    #[serde(default)]
    pub args: Vec<Value>,
}

impl AgentStep {
    #[must_use]
    pub fn new(r#ref: impl Into<String>, action: impl Into<String>) -> Self {
        Self {
            r#ref: r#ref.into(),
            action: action.into(),
            args: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_args(mut self, args: Vec<Value>) -> Self {
        self.args = args;
        self
    }
}

/// Payload accepted by `POST /act`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActInput {
    #[serde(default)]
    pub steps: Vec<AgentStep>,
}

/// Resolved step passed to `AllowFn` before executing an agent action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentAction {
    #[serde(rename = "ref")]
    pub r#ref: ComponentRef,
    pub component: ComponentKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub action: String,
    pub args: Vec<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
}

/// Result of one executed step inside `ActResult`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActStepResult {
    pub step: usize,
    #[serde(rename = "ref")]
    pub r#ref: ComponentRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<AgentChange>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gone: Option<Vec<String>>,
}

/// Failure details when an `act` step fails.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActError {
    pub step: usize,
    pub message: String,
}

/// Aggregated result of `act`, wire-compatible with `@ui-sdk/core`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ActError>,
    pub steps: Vec<ActStepResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<Vec<AgentComponent>>,
    pub appeared: Vec<AgentComponent>,
    pub values: BTreeMap<String, Value>,
}

/// Filter parameters for `query`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub within: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

impl Query {
    #[must_use]
    pub fn text(value: impl Into<String>) -> Self {
        Self {
            text: Some(value.into()),
            within: None,
            kind: None,
        }
    }

    #[must_use]
    pub fn within(value: impl Into<String>) -> Self {
        Self {
            text: None,
            within: Some(value.into()),
            kind: None,
        }
    }

    #[must_use]
    pub fn kind(value: impl Into<String>) -> Self {
        Self {
            text: None,
            within: None,
            kind: Some(value.into()),
        }
    }
}

/// JSON Schema tool definition returned by `tools()`, matching `@ui-sdk/core`'s `agentTools`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}
