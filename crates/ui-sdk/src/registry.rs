use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::RwLock;
use serde_json::Value;

use crate::error::SdkError;
use crate::policy::{AgentPolicy, REDACTED, redact_observed, redact_value};
use crate::types::{AgentComponent, AgentItem, ChangeSource, ComponentKind, ComponentRef, ObservedChange, OptionItem};

const OFF_PAGE_LIMIT: usize = 50;
const RETIRED_LIMIT: usize = 500;
const MAX_ANCESTOR_DEPTH: usize = 64;

/// Metadata for a pressable button inside a component (e.g., dialog actions or menu items).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ButtonDescriptor {
    pub label: String,
    pub disabled: bool,
    pub policy: AgentPolicy,
}

impl ButtonDescriptor {
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            disabled: false,
            policy: AgentPolicy::default(),
        }
    }

    #[must_use]
    pub const fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    #[must_use]
    pub fn with_policy(mut self, policy: AgentPolicy) -> Self {
        self.policy = policy.normalized();
        self
    }
}

/// Live state snapshot returned by a registered [`ComponentAdapter`].
#[derive(Debug, Clone)]
pub struct ComponentSnapshot {
    pub kind: ComponentKind,
    pub id: String,
    pub label: Option<String>,
    pub row: Option<String>,
    pub state: BTreeMap<String, Value>,
    /// Keys considered controlled state for diffing and `offPage` retention.
    /// When empty, defaults to any of `["open", "value", "checked"]` present in `state`.
    pub state_keys: Vec<String>,
    pub items: Vec<OptionItem>,
    /// True if items are only available while the component is open.
    pub items_require_open: bool,
    /// True if `setValue` must pick from `items`.
    pub closed_set: bool,
    pub text: Vec<String>,
    /// Error text lines (redacted to `"[redacted]"` when `policy.secret` is true).
    pub error_text: Vec<String>,
    pub buttons: Vec<ButtonDescriptor>,
    /// True when the component itself is a pressable button (e.g., `Button` or `WorkAction`).
    pub is_own_button: bool,
    pub pending: bool,
    pub error: Option<String>,
    pub disabled: bool,
    pub read_only: bool,
    pub visible: bool,
    pub reveals: bool,
    pub source: Option<String>,
    pub actions: Vec<String>,
    pub policy: AgentPolicy,
    /// Optional monotonic revision/request identifier used to detect state swaps across async gates.
    pub revision: Option<u64>,
    /// Stacking key from [`next_modal_layer`] while this component is an open modal layer.
    ///
    /// The highest open layer makes every component outside its subtree inert to agents, the way
    /// a browser's modal dialog makes the rest of the page inert.
    pub modal_layer: Option<u64>,
}

static MODAL_LAYERS: AtomicU64 = AtomicU64::new(1);

/// Returns a fresh process-wide stacking key for a modal layer that is opening now.
#[must_use]
pub fn next_modal_layer() -> u64 {
    MODAL_LAYERS.fetch_add(1, Ordering::Relaxed)
}

impl Default for ComponentSnapshot {
    fn default() -> Self {
        Self {
            kind: ComponentKind::default(),
            id: String::new(),
            label: None,
            row: None,
            state: BTreeMap::new(),
            state_keys: Vec::new(),
            items: Vec::new(),
            items_require_open: false,
            closed_set: false,
            text: Vec::new(),
            error_text: Vec::new(),
            buttons: Vec::new(),
            is_own_button: false,
            pending: false,
            error: None,
            disabled: false,
            read_only: false,
            visible: true,
            reveals: false,
            source: None,
            actions: Vec::new(),
            policy: AgentPolicy::default(),
            revision: None,
            modal_layer: None,
        }
    }
}

impl ComponentSnapshot {
    #[must_use]
    pub fn effective_state_keys(&self) -> Vec<String> {
        if !self.state_keys.is_empty() {
            return self.state_keys.clone();
        }
        let mut keys = Vec::new();
        for candidate in ["open", "value", "checked"] {
            if self.state.contains_key(candidate) {
                keys.push(candidate.to_owned());
            }
        }
        keys
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.state.get("open") == Some(&Value::Bool(true))
    }

    #[must_use]
    pub fn is_disabled(&self) -> bool {
        self.disabled || self.read_only || self.state.get("disabled") == Some(&Value::Bool(true)) || self.state.get("readOnly") == Some(&Value::Bool(true))
    }
}

/// Trait implemented by any widget or headless behavior registered in [`Registry`].
pub trait ComponentAdapter: Send + Sync {
    /// Returns the component's current state snapshot.
    fn inspect(&self) -> ComponentSnapshot;

    /// Invokes a component action (such as `"setValue"`, `"setOpen"`, `"press"`, `"increment"`).
    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError>;
}

/// Listener invoked for every non-hidden settled [`ObservedChange`].
pub type ChangeListener = Arc<dyn Fn(ObservedChange) + Send + Sync>;

/// RAII handle keeping a subscription active until dropped.
pub struct Subscription {
    id: u64,
    registry: Registry,
    active: bool,
}

impl Subscription {
    /// Explicitly unsubscribes immediately.
    pub fn unsubscribe(mut self) {
        self.remove();
    }

    fn remove(&mut self) {
        if self.active {
            self.active = false;
            self.registry.remove_listener(self.id);
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.remove();
    }
}

/// RAII handle keeping a component registered in [`Registry`]; dropping retires it.
pub struct ComponentHandle {
    r#ref: ComponentRef,
    registry: Registry,
    active: bool,
}

impl ComponentHandle {
    #[must_use]
    pub fn r#ref(&self) -> &ComponentRef {
        &self.r#ref
    }

    /// Explicitly unregisters/retires the component immediately.
    pub fn unregister(mut self) {
        self.retire_now();
    }

    fn retire_now(&mut self) {
        if self.active {
            self.active = false;
            self.registry.retire(&self.r#ref);
        }
    }
}

impl Drop for ComponentHandle {
    fn drop(&mut self) {
        self.retire_now();
    }
}

/// RAII handle for a non-component policy scope (e.g., a container with `confirm`, `secret`, or `hidden`).
pub struct ScopeHandle {
    r#ref: ComponentRef,
    registry: Registry,
    active: bool,
}

impl ScopeHandle {
    #[must_use]
    pub fn r#ref(&self) -> &ComponentRef {
        &self.r#ref
    }

    pub fn update_policy(&self, policy: AgentPolicy) {
        self.registry.update_scope_policy(&self.r#ref, policy);
    }

    pub fn unregister(mut self) {
        self.remove_now();
    }

    fn remove_now(&mut self) {
        if self.active {
            self.active = false;
            self.registry.remove_scope(&self.r#ref);
        }
    }
}

impl Drop for ScopeHandle {
    fn drop(&mut self) {
        self.remove_now();
    }
}

#[derive(Clone)]
struct RegisteredComponent {
    r#ref: ComponentRef,
    parent: Option<ComponentRef>,
    adapter: Arc<dyn ComponentAdapter>,
}

#[derive(Clone)]
struct RegisteredScope {
    parent: Option<ComponentRef>,
    policy: AgentPolicy,
}

#[derive(Clone)]
struct Tombstone {
    parent: Option<ComponentRef>,
    policy: AgentPolicy,
}

struct RetiredBucket {
    key: String,
    refs: VecDeque<ComponentRef>,
}

#[derive(Default)]
struct RegistryState {
    next_ref: u64,
    next_scope: u64,
    order: Vec<ComponentRef>,
    components: HashMap<ComponentRef, RegisteredComponent>,
    scopes: HashMap<ComponentRef, RegisteredScope>,
    tombstones: HashMap<ComponentRef, Tombstone>,
    off_page: VecDeque<AgentComponent>,
    retired: VecDeque<RetiredBucket>,
    listeners: Vec<(u64, ChangeListener)>,
}

struct RegistryInner {
    state: RwLock<RegistryState>,
    next_listener_id: AtomicU64,
}

/// Snapshot of a live registered entry paired with its effective ancestor-merged policy.
#[derive(Clone)]
pub(crate) struct LiveEntry {
    pub r#ref: ComponentRef,
    pub adapter: Arc<dyn ComponentAdapter>,
    pub snapshot: ComponentSnapshot,
    pub policy: AgentPolicy,
    /// Outermost-to-innermost closed ancestor components with `reveals: true` hiding this entry.
    pub closed_revealing_ancestors: Vec<ComponentRef>,
    /// True while a higher modal layer that this entry is neither nor inside is open.
    pub inert: bool,
}

impl LiveEntry {
    #[must_use]
    pub fn is_effectively_visible(&self) -> bool {
        self.snapshot.visible && !self.policy.hidden && !self.inert && self.closed_revealing_ancestors.is_empty()
    }
}

/// Semantic component registry shared between UI behaviors/widgets and [`crate::AgentBridge`].
#[derive(Clone)]
pub struct Registry {
    inner: Arc<RegistryInner>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(RegistryInner {
                state: RwLock::new(RegistryState::default()),
                next_listener_id: AtomicU64::new(1),
            }),
        }
    }

    /// Registers a top-level component and returns its RAII [`ComponentHandle`].
    #[must_use]
    pub fn register(&self, adapter: Arc<dyn ComponentAdapter>) -> ComponentHandle {
        self.register_with_parent(None, adapter)
    }

    /// Registers a component as a child of `parent` (another component or a [`ScopeHandle`]),
    /// inheriting ancestor `confirm`, `secret`, and `hidden` policies.
    #[must_use]
    pub fn register_child(&self, parent: &ComponentRef, adapter: Arc<dyn ComponentAdapter>) -> ComponentHandle {
        self.register_with_parent(Some(parent.clone()), adapter)
    }

    /// Registers a container policy scope (optional parent) so descendants inherit `policy`.
    #[must_use]
    pub fn register_scope(&self, parent: Option<&ComponentRef>, policy: AgentPolicy) -> ScopeHandle {
        let mut state = self.inner.state.write();
        state.next_scope += 1;
        let r#ref = ComponentRef::new(format!("s{}", state.next_scope));
        state.scopes.insert(
            r#ref.clone(),
            RegisteredScope {
                parent: parent.cloned(),
                policy: policy.normalized(),
            },
        );
        ScopeHandle {
            r#ref,
            registry: self.clone(),
            active: true,
        }
    }

    fn update_scope_policy(&self, scope_ref: &ComponentRef, policy: AgentPolicy) {
        let mut state = self.inner.state.write();
        if let Some(scope) = state.scopes.get_mut(scope_ref) {
            scope.policy = policy.normalized();
        }
    }

    fn remove_scope(&self, scope_ref: &ComponentRef) {
        let mut state = self.inner.state.write();
        if let Some(scope) = state.scopes.remove(scope_ref) {
            if has_live_dependents(&state, scope_ref) {
                state.tombstones.insert(
                    scope_ref.clone(),
                    Tombstone {
                        parent: scope.parent,
                        policy: scope.policy,
                    },
                );
            } else {
                gc_tombstones(&mut state);
            }
        }
    }

    fn register_with_parent(&self, parent: Option<ComponentRef>, adapter: Arc<dyn ComponentAdapter>) -> ComponentHandle {
        let snap = adapter.inspect();
        let effective = self.resolve_policy(parent.as_ref(), &snap.policy);
        let reuse_key = if !effective.secret && !effective.hidden { Some(identity_key(&snap)) } else { None };

        let mut state = self.inner.state.write();
        let reused_ref = reuse_key.as_deref().and_then(|key| pop_retired_ref(&mut state.retired, key));

        let r#ref = if let Some(existing) = reused_ref {
            state.off_page.retain(|item| item.r#ref != existing);
            existing
        } else {
            state.next_ref += 1;
            ComponentRef::new(format!("c{}", state.next_ref))
        };

        state.order.push(r#ref.clone());
        state.components.insert(
            r#ref.clone(),
            RegisteredComponent {
                r#ref: r#ref.clone(),
                parent,
                adapter,
            },
        );

        ComponentHandle {
            r#ref,
            registry: self.clone(),
            active: true,
        }
    }

    fn retire(&self, target_ref: &ComponentRef) {
        let entry = {
            let state = self.inner.state.read();
            state.components.get(target_ref).cloned()
        };

        let Some(entry) = entry else {
            return;
        };

        let snap = entry.adapter.inspect();
        let effective = self.resolve_policy(entry.parent.as_ref(), &snap.policy);

        let off_page_and_key = if effective.secret || effective.hidden {
            None
        } else {
            let key = identity_key(&snap);
            let retained_keys: Vec<String> = snap.effective_state_keys().into_iter().filter(|k| k != "open").collect();

            let off_page_entry = if !retained_keys.is_empty() {
                let mut preserved_state = BTreeMap::new();
                for state_key in retained_keys {
                    if let Some(val) = snap.state.get(&state_key)
                        && (state_key == "value" || val != &Value::String(String::new()))
                    {
                        preserved_state.insert(state_key, val.clone());
                    }
                }
                Some(AgentComponent {
                    r#ref: entry.r#ref.clone(),
                    component: snap.kind.clone(),
                    label: snap.label.clone(),
                    row: snap.row.clone(),
                    state: preserved_state,
                    items: None,
                    text: None,
                    buttons: None,
                    pending: None,
                    error: None,
                    confirm: None,
                    off_page: Some(true),
                    disabled: None,
                    source: None,
                    more: None,
                    use_tool: None,
                    note: None,
                    actions: Vec::new(),
                })
            } else {
                None
            };
            Some((key, off_page_entry))
        };

        let mut state = self.inner.state.write();
        if state.components.remove(target_ref).is_none() {
            return;
        }
        state.order.retain(|r| r != target_ref);

        let pinned_by_children = has_live_dependents(&state, target_ref);
        if pinned_by_children {
            state.tombstones.insert(
                target_ref.clone(),
                Tombstone {
                    parent: entry.parent.clone(),
                    policy: snap.policy.normalized(),
                },
            );
        }
        gc_tombstones(&mut state);

        if let Some((key, off_page_entry)) = off_page_and_key {
            if !pinned_by_children {
                push_retired_ref(&mut state.retired, key, entry.r#ref.clone());
            }
            if let Some(last) = off_page_entry {
                state.off_page.retain(|item| item.r#ref != last.r#ref);
                state.off_page.push_back(last);
                while state.off_page.len() > OFF_PAGE_LIMIT {
                    state.off_page.pop_front();
                }
            }
        }
    }

    /// Subscribes to every non-hidden settled [`ObservedChange`] emitted through this registry.
    #[must_use]
    pub fn subscribe(&self, listener: ChangeListener) -> Subscription {
        let id = self.inner.next_listener_id.fetch_add(1, Ordering::Relaxed);
        self.inner.state.write().listeners.push((id, listener));
        Subscription {
            id,
            registry: self.clone(),
            active: true,
        }
    }

    fn remove_listener(&self, id: u64) {
        self.inner.state.write().listeners.retain(|(existing, _)| *existing != id);
    }

    /// Emits a settled change for a registered component.
    ///
    /// Changes for `hidden` components (including via ancestors) are silently dropped.
    /// Changes for `secret` components have both `value` and `previous` redacted to `"[redacted]"`.
    pub fn report_change(&self, r#ref: &ComponentRef, key: impl Into<String>, value: Value, previous: Value, reason: impl Into<String>, source: ChangeSource) {
        let entry = {
            let state = self.inner.state.read();
            state.components.get(r#ref).cloned()
        };
        let Some(entry) = entry else {
            return;
        };

        let snap = entry.adapter.inspect();
        let effective = self.resolve_policy(entry.parent.as_ref(), &snap.policy);
        if effective.hidden {
            return;
        }

        let change = ObservedChange {
            r#ref: entry.r#ref,
            component: snap.kind,
            id: snap.id,
            label: snap.label,
            row: snap.row,
            key: key.into(),
            value: redact_observed(effective.secret, value),
            previous: redact_observed(effective.secret, previous),
            reason: reason.into(),
            source,
        };

        let listeners: Vec<ChangeListener> = self.inner.state.read().listeners.iter().map(|(_, listener)| Arc::clone(listener)).collect();

        for listener in listeners {
            listener(change.clone());
        }
    }

    /// Resolves effective [`AgentPolicy`] by merging `own` over its ancestor chain.
    #[must_use]
    pub fn resolve_policy(&self, parent: Option<&ComponentRef>, own: &AgentPolicy) -> AgentPolicy {
        enum AncestorNode {
            Policy(AgentPolicy, Option<ComponentRef>),
            Component(Arc<dyn ComponentAdapter>, Option<ComponentRef>),
        }

        let mut policy = own.normalized();
        let mut cursor = parent.cloned();
        let mut hops = 0usize;

        while let Some(current_ref) = cursor {
            if hops >= MAX_ANCESTOR_DEPTH {
                break;
            }
            hops += 1;

            let node = {
                let state = self.inner.state.read();
                if let Some(scope) = state.scopes.get(&current_ref) {
                    Some(AncestorNode::Policy(scope.policy.clone(), scope.parent.clone()))
                } else if let Some(tomb) = state.tombstones.get(&current_ref) {
                    Some(AncestorNode::Policy(tomb.policy.clone(), tomb.parent.clone()))
                } else {
                    state.components.get(&current_ref).map(|comp| AncestorNode::Component(Arc::clone(&comp.adapter), comp.parent.clone()))
                }
            };

            match node {
                Some(AncestorNode::Policy(ancestor_policy, next_parent)) => {
                    policy = policy.inherit_from(&ancestor_policy);
                    cursor = next_parent;
                }
                Some(AncestorNode::Component(adapter, next_parent)) => {
                    let parent_snap = adapter.inspect();
                    policy = policy.inherit_from(&parent_snap.policy);
                    cursor = next_parent;
                }
                None => break,
            }
        }

        policy
    }

    /// Returns outermost-to-innermost closed ancestor components with `reveals: true` for `parent`.
    fn closed_revealing_ancestors_for(&self, parent: Option<&ComponentRef>) -> Vec<ComponentRef> {
        enum AncestorStep {
            Scope(Option<ComponentRef>),
            Component(ComponentRef, Arc<dyn ComponentAdapter>, Option<ComponentRef>),
        }

        let mut closed = Vec::new();
        let mut cursor = parent.cloned();
        let mut hops = 0usize;

        while let Some(current_ref) = cursor {
            if hops >= MAX_ANCESTOR_DEPTH {
                break;
            }
            hops += 1;

            let step = {
                let state = self.inner.state.read();
                if let Some(scope) = state.scopes.get(&current_ref) {
                    Some(AncestorStep::Scope(scope.parent.clone()))
                } else if let Some(tomb) = state.tombstones.get(&current_ref) {
                    Some(AncestorStep::Scope(tomb.parent.clone()))
                } else {
                    state
                        .components
                        .get(&current_ref)
                        .map(|comp| AncestorStep::Component(comp.r#ref.clone(), Arc::clone(&comp.adapter), comp.parent.clone()))
                }
            };

            match step {
                Some(AncestorStep::Scope(next_parent)) => {
                    cursor = next_parent;
                }
                Some(AncestorStep::Component(comp_ref, adapter, next_parent)) => {
                    let snap = adapter.inspect();
                    if snap.reveals && !snap.is_open() {
                        closed.push(comp_ref);
                    }
                    cursor = next_parent;
                }
                None => break,
            }
        }

        closed.reverse();
        closed
    }

    /// Looks up a single live registered entry by ref.
    pub(crate) fn entry_for(&self, r#ref: &ComponentRef) -> Option<LiveEntry> {
        let entry = {
            let state = self.inner.state.read();
            state.components.get(r#ref).cloned()
        }?;
        let top_modal = self.top_modal();
        let snapshot = entry.adapter.inspect();
        let policy = self.resolve_policy(entry.parent.as_ref(), &snapshot.policy);
        let closed_revealing_ancestors = self.closed_revealing_ancestors_for(entry.parent.as_ref());
        let inert = top_modal.as_ref().is_some_and(|top| !self.within(&entry.r#ref, entry.parent.as_ref(), top));
        Some(LiveEntry {
            r#ref: entry.r#ref,
            adapter: entry.adapter,
            snapshot,
            policy,
            closed_revealing_ancestors,
            inert,
        })
    }

    /// Returns all currently registered components (including hidden/invisible) in mount order.
    pub(crate) fn scan_all(&self) -> Vec<LiveEntry> {
        let registered: Vec<RegisteredComponent> = {
            let state = self.inner.state.read();
            state.order.iter().filter_map(|r| state.components.get(r).cloned()).collect()
        };

        let mut entries: Vec<(LiveEntry, Option<ComponentRef>)> = registered
            .into_iter()
            .map(|entry| {
                let snapshot = entry.adapter.inspect();
                let policy = self.resolve_policy(entry.parent.as_ref(), &snapshot.policy);
                let closed_revealing_ancestors = self.closed_revealing_ancestors_for(entry.parent.as_ref());
                let live = LiveEntry {
                    r#ref: entry.r#ref,
                    adapter: entry.adapter,
                    snapshot,
                    policy,
                    closed_revealing_ancestors,
                    inert: false,
                };
                (live, entry.parent)
            })
            .collect();

        if let Some(top) = top_modal_of(entries.iter().map(|(entry, _)| entry)) {
            for (entry, parent) in &mut entries {
                entry.inert = !self.within(&entry.r#ref, parent.as_ref(), &top);
            }
        }
        entries.into_iter().map(|(entry, _)| entry).collect()
    }

    /// The highest open modal layer that is itself shown, if any.
    fn top_modal(&self) -> Option<ComponentRef> {
        top_modal_of(self.scan_all().iter())
    }

    /// Whether `r#ref` (registered under `parent`) is `root` or registered somewhere beneath it.
    fn within(&self, r#ref: &ComponentRef, parent: Option<&ComponentRef>, root: &ComponentRef) -> bool {
        if r#ref == root {
            return true;
        }
        let state = self.inner.state.read();
        let mut cursor = parent.cloned();
        let mut hops = 0usize;
        while let Some(current) = cursor {
            if &current == root {
                return true;
            }
            if hops >= MAX_ANCESTOR_DEPTH {
                return false;
            }
            hops += 1;
            cursor = if let Some(scope) = state.scopes.get(&current) {
                scope.parent.clone()
            } else if let Some(tomb) = state.tombstones.get(&current) {
                tomb.parent.clone()
            } else {
                state.components.get(&current).and_then(|comp| comp.parent.clone())
            };
        }
        false
    }

    /// Returns retired `offPage` component snapshots in retirement order.
    pub(crate) fn off_page(&self) -> Vec<AgentComponent> {
        self.inner.state.read().off_page.iter().cloned().collect()
    }

    /// Looks up the effective policy for a currently registered ref.
    #[must_use]
    pub fn policy_for(&self, r#ref: &ComponentRef) -> Option<AgentPolicy> {
        let entry = {
            let state = self.inner.state.read();
            state.components.get(r#ref).cloned()
        }?;
        let snap = entry.adapter.inspect();
        Some(self.resolve_policy(entry.parent.as_ref(), &snap.policy))
    }

    /// Number of currently live registered components.
    #[must_use]
    pub fn live_count(&self) -> usize {
        self.inner.state.read().components.len()
    }
}

fn top_modal_of<'a>(entries: impl Iterator<Item = &'a LiveEntry>) -> Option<ComponentRef> {
    entries
        .filter(|entry| entry.snapshot.visible && !entry.policy.hidden)
        .filter_map(|entry| entry.snapshot.modal_layer.map(|layer| (layer, &entry.r#ref)))
        .max_by_key(|(layer, _)| *layer)
        .map(|(_, r)| r.clone())
}

/// Converts a live entry into its wire [`AgentComponent`] representation with redaction applied.
pub(crate) fn describe_entry(entry: &LiveEntry) -> AgentComponent {
    let snap = &entry.snapshot;
    let secret = entry.policy.secret;
    let mut state = BTreeMap::new();

    for key in snap.effective_state_keys() {
        if let Some(val) = snap.state.get(&key) {
            state.insert(key, redact_value(secret, val.clone()));
        }
    }

    // Shown secondary metadata keys matching `@ui-sdk/core`'s `shown` list.
    for key in [
        "min",
        "max",
        "step",
        "placeholder",
        "query",
        "multiple",
        "orientation",
        "required",
        "errors",
        "offset",
        "count",
        "totalHeight",
        "visibleStart",
        "visibleEnd",
    ] {
        if state.contains_key(key) {
            continue;
        }
        let Some(val) = snap.state.get(key) else {
            continue;
        };
        let is_empty = match val {
            Value::Null | Value::Bool(false) => true,
            Value::String(s) => s.is_empty(),
            Value::Array(arr) => arr.is_empty(),
            Value::Object(obj) => obj.is_empty(),
            _ => false,
        };
        if is_empty {
            continue;
        }
        let redacted = if secret && key == "query" {
            Value::String(REDACTED.to_owned())
        } else if secret && key == "errors" {
            match val {
                Value::Array(arr) => Value::Array(vec![Value::String(REDACTED.to_owned()); arr.len()]),
                _ => Value::String(REDACTED.to_owned()),
            }
        } else {
            val.clone()
        };
        state.insert(key.to_owned(), redacted);
    }

    let items = if !snap.items.is_empty() && snap.items.len() <= 10 && !(snap.items_require_open && !snap.is_open()) {
        Some(snap.items.iter().map(|item| if secret { AgentItem::new(REDACTED, REDACTED) } else { item.to_agent_item() }).collect())
    } else {
        None
    };

    let mut text = Vec::new();
    for line in &snap.text {
        if !line.trim().is_empty() {
            if secret {
                text.push(REDACTED.to_owned());
            } else {
                text.push(line.clone());
            }
        }
    }
    for err_line in &snap.error_text {
        if !err_line.trim().is_empty() {
            if secret {
                text.push(REDACTED.to_owned());
            } else {
                text.push(err_line.clone());
            }
        }
    }
    let text = if text.is_empty() { None } else { Some(text) };

    let visible_buttons: Vec<String> = snap.buttons.iter().filter(|btn| !btn.policy.inherit_from(&entry.policy).hidden).map(|btn| btn.label.clone()).collect();
    let buttons = if visible_buttons.is_empty() { None } else { Some(visible_buttons) };

    let pending = if snap.pending { Some(true) } else { None };
    let error = snap.error.as_ref().map(|err| if secret { REDACTED.to_owned() } else { err.clone() });

    let (disabled, actions) = if snap.is_disabled() {
        (Some(true), Vec::new())
    } else {
        let mut actions = snap.actions.clone();
        let has_press_target = snap.is_own_button || buttons.is_some();
        if has_press_target && !actions.iter().any(|a| a == "press") {
            actions.push("press".to_owned());
        }
        (None, actions)
    };

    AgentComponent {
        r#ref: entry.r#ref.clone(),
        component: snap.kind.clone(),
        label: snap.label.clone(),
        row: snap.row.clone(),
        state,
        items,
        text,
        buttons,
        pending,
        error,
        confirm: entry.policy.confirm.clone(),
        off_page: None,
        disabled,
        source: snap.source.clone(),
        more: None,
        use_tool: None,
        note: None,
        actions,
    }
}

fn has_live_dependents(state: &RegistryState, target: &ComponentRef) -> bool {
    state.components.values().any(|comp| comp.parent.as_ref() == Some(target))
        || state.scopes.values().any(|scope| scope.parent.as_ref() == Some(target))
        || state.tombstones.values().any(|tomb| tomb.parent.as_ref() == Some(target))
}

fn gc_tombstones(state: &mut RegistryState) {
    if state.tombstones.is_empty() {
        return;
    }

    let mut reachable: HashSet<ComponentRef> = HashSet::new();
    let roots = state
        .components
        .values()
        .filter_map(|comp| comp.parent.clone())
        .chain(state.scopes.values().filter_map(|scope| scope.parent.clone()));

    for root in roots {
        let mut cursor = Some(root);
        let mut hops = 0usize;
        while let Some(current) = cursor {
            if hops >= MAX_ANCESTOR_DEPTH || !reachable.insert(current.clone()) {
                break;
            }
            hops += 1;
            cursor = if let Some(tomb) = state.tombstones.get(&current) {
                tomb.parent.clone()
            } else if let Some(scope) = state.scopes.get(&current) {
                scope.parent.clone()
            } else if let Some(comp) = state.components.get(&current) {
                comp.parent.clone()
            } else {
                None
            };
        }
    }

    state.tombstones.retain(|r, _| reachable.contains(r));
}

fn identity_key(snap: &ComponentSnapshot) -> String {
    format!("{}|{}|{}", snap.kind.as_str(), snap.label.as_deref().unwrap_or(""), snap.row.as_deref().unwrap_or(""))
}

fn push_retired_ref(retired: &mut VecDeque<RetiredBucket>, key: String, r#ref: ComponentRef) {
    if let Some(bucket) = retired.iter_mut().find(|b| b.key == key) {
        bucket.refs.push_back(r#ref);
        return;
    }
    let mut refs = VecDeque::new();
    refs.push_back(r#ref);
    retired.push_back(RetiredBucket { key, refs });
    while retired.len() > RETIRED_LIMIT {
        retired.pop_front();
    }
}

fn pop_retired_ref(retired: &mut VecDeque<RetiredBucket>, key: &str) -> Option<ComponentRef> {
    let pos = retired.iter().position(|b| b.key == key)?;
    let popped = retired.get_mut(pos)?.refs.pop_front();
    if retired.get(pos).is_some_and(|b| b.refs.is_empty()) {
        retired.remove(pos);
    }
    popped
}
