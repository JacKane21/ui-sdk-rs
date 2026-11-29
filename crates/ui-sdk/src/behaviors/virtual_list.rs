use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Number, Value};

use crate::behaviors::RegistryBinding;
use crate::error::SdkError;
use crate::policy::AgentPolicy;
use crate::registry::{ComponentAdapter, ComponentHandle, ComponentSnapshot, Registry};
use crate::types::{ChangeSource, ComponentKind, ComponentRef};

struct VirtualListState {
    id: String,
    label: String,
    viewport_offset: f64,
    viewport_height: f64,
    item_height: f64,
    item_count: usize,
    overscan: usize,
    policy: AgentPolicy,
    binding: Option<RegistryBinding>,
}

/// Pure fixed-row-height virtualizer state machine computing visible item ranges and total height.
#[derive(Clone)]
pub struct VirtualList {
    inner: Arc<Mutex<VirtualListState>>,
}

impl VirtualList {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>, item_height: f64, item_count: usize, viewport_height: f64, overscan: usize) -> Self {
        let safe_item_height = if item_height.is_finite() && item_height > 0.0 { item_height } else { 1.0 };
        let safe_viewport = if viewport_height.is_finite() && viewport_height >= 0.0 { viewport_height } else { 0.0 };
        Self {
            inner: Arc::new(Mutex::new(VirtualListState {
                id: id.into(),
                label: label.into(),
                viewport_offset: 0.0,
                viewport_height: safe_viewport,
                item_height: safe_item_height,
                item_count,
                overscan,
                policy: AgentPolicy::default(),
                binding: None,
            })),
        }
    }

    #[must_use]
    pub fn with_policy(self, policy: AgentPolicy) -> Self {
        self.inner.lock().policy = policy.normalized();
        self
    }

    #[must_use]
    pub fn register(&self, registry: &Registry) -> ComponentHandle {
        let handle = registry.register(Arc::new(self.clone()));
        self.inner.lock().binding = Some(RegistryBinding {
            registry: registry.clone(),
            r#ref: handle.r#ref().clone(),
        });
        handle
    }

    #[must_use]
    pub fn register_child(&self, registry: &Registry, parent: &ComponentRef) -> ComponentHandle {
        let handle = registry.register_child(parent, Arc::new(self.clone()));
        self.inner.lock().binding = Some(RegistryBinding {
            registry: registry.clone(),
            r#ref: handle.r#ref().clone(),
        });
        handle
    }

    #[must_use]
    pub fn total_height(&self) -> f64 {
        let state = self.inner.lock();
        total_height_of(&state)
    }

    #[must_use]
    pub fn viewport_offset(&self) -> f64 {
        self.inner.lock().viewport_offset
    }

    #[must_use]
    pub fn viewport_height(&self) -> f64 {
        self.inner.lock().viewport_height
    }

    #[must_use]
    pub fn item_count(&self) -> usize {
        self.inner.lock().item_count
    }

    /// Returns the pixel Y offset of row `index`.
    #[must_use]
    pub fn item_offset(&self, index: usize) -> f64 {
        index as f64 * self.inner.lock().item_height
    }

    /// Computes the currently visible index range (including `overscan` above and below).
    #[must_use]
    pub fn visible_range(&self) -> Range<usize> {
        let state = self.inner.lock();
        visible_range_of(&state)
    }

    pub fn set_viewport_height(&self, height: f64) {
        if !height.is_finite() || height < 0.0 {
            return;
        }
        let mut state = self.inner.lock();
        state.viewport_height = height;
        let max_off = max_scroll_of(&state);
        if state.viewport_offset > max_off {
            state.viewport_offset = max_off;
        }
    }

    pub fn set_item_count(&self, count: usize) {
        let mut state = self.inner.lock();
        state.item_count = count;
        let max_off = max_scroll_of(&state);
        if state.viewport_offset > max_off {
            state.viewport_offset = max_off;
        }
    }

    /// Scrolls to `offset` (clamped to `0.0..=max_scroll`).
    pub fn scroll_to_offset(&self, offset: f64, source: ChangeSource) -> f64 {
        let (prev, next, binding) = {
            let mut state = self.inner.lock();
            let prev = state.viewport_offset;
            let clamped = if offset.is_finite() { offset.clamp(0.0, max_scroll_of(&state)) } else { prev };
            state.viewport_offset = clamped;
            (prev, clamped, state.binding.clone())
        };

        if (prev - next).abs() > f64::EPSILON
            && let Some(binding) = binding
        {
            binding.emit("offset", f64_to_json(next), f64_to_json(prev), "scroll", source);
        }
        next
    }

    /// Scrolls so that `index` starts at the top of the viewport (clamped to valid scroll bounds).
    pub fn scroll_to_index(&self, index: usize, source: ChangeSource) -> f64 {
        let target = {
            let state = self.inner.lock();
            let clamped_idx = index.min(state.item_count.saturating_sub(1));
            clamped_idx as f64 * state.item_height
        };
        self.scroll_to_offset(target, source)
    }
}

impl ComponentAdapter for VirtualList {
    fn inspect(&self) -> ComponentSnapshot {
        let state = self.inner.lock();
        let range = visible_range_of(&state);
        let mut map = BTreeMap::new();
        map.insert("offset".to_owned(), f64_to_json(state.viewport_offset));
        map.insert("count".to_owned(), Value::from(state.item_count));
        map.insert("totalHeight".to_owned(), f64_to_json(total_height_of(&state)));
        map.insert("visibleStart".to_owned(), Value::from(range.start));
        map.insert("visibleEnd".to_owned(), Value::from(range.end));

        ComponentSnapshot {
            kind: ComponentKind::VirtualList,
            id: state.id.clone(),
            label: Some(state.label.clone()),
            state: map,
            state_keys: vec!["offset".to_owned()],
            actions: vec!["setOffset".to_owned(), "scrollToIndex".to_owned()],
            policy: state.policy.clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        match action {
            "setOffset" => {
                let offset = args.first().and_then(Value::as_f64).ok_or_else(|| SdkError::InvalidArgument("setOffset takes a number.".to_owned()))?;
                let applied = self.scroll_to_offset(offset, source);
                Ok(f64_to_json(applied))
            }
            "scrollToIndex" => {
                let index = args
                    .first()
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| SdkError::InvalidArgument("scrollToIndex takes a non-negative integer.".to_owned()))?;
                let applied = self.scroll_to_index(index, source);
                Ok(f64_to_json(applied))
            }
            other => Err(SdkError::UnsupportedAction(format!("virtual-list does not support {other}."))),
        }
    }
}

fn total_height_of(state: &VirtualListState) -> f64 {
    state.item_count as f64 * state.item_height
}

fn max_scroll_of(state: &VirtualListState) -> f64 {
    (total_height_of(state) - state.viewport_height).max(0.0)
}

fn visible_range_of(state: &VirtualListState) -> Range<usize> {
    if state.item_count == 0 || state.viewport_height <= 0.0 || state.item_height <= 0.0 {
        return 0..0;
    }
    let first_f = (state.viewport_offset / state.item_height).floor().max(0.0);
    let last_f = ((state.viewport_offset + state.viewport_height) / state.item_height).ceil().max(0.0);

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let first = (first_f as usize).min(state.item_count);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let last = (last_f as usize).min(state.item_count);

    let start = first.saturating_sub(state.overscan);
    let end = last.saturating_add(state.overscan).min(state.item_count);
    if start >= end { 0..0 } else { start..end }
}

fn f64_to_json(value: f64) -> Value {
    if value.fract() == 0.0 && value >= (i64::MIN as f64) && value <= (i64::MAX as f64) {
        #[allow(clippy::cast_possible_truncation)]
        return Value::Number(Number::from(value as i64));
    }
    Number::from_f64(value).map_or(Value::Null, Value::Number)
}
