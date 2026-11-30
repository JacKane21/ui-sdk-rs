mod resolve;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex as SyncMutex;
use serde_json::Value;
use tokio::sync::{Mutex as AsyncMutex, Notify};
use tokio_util::sync::CancellationToken;

use crate::error::SdkError;
use crate::policy::{REDACTED, redact_value};
use crate::registry::{ChangeListener, ComponentSnapshot, LiveEntry, Registry, Subscription, describe_entry};
use crate::types::{ActError, ActResult, ActStepResult, AgentAction, AgentChange, AgentComponent, AgentItem, AgentStep, AgentTool, ChangeSource, ComponentKind, ComponentRef, ObservedChange, Query};

pub use resolve::agent_tools;
use resolve::{apply_query_items, cap_results, filter_items, find_entry, matches_kind, matches_label_or_row, non_empty, pick_field_key, resolve_item_value, resolve_press_target};

/// Maximum number of components returned by `snapshot` or `query` before adding the `more` sentinel.
pub const SNAPSHOT_LIMIT: usize = 100;

/// Maximum number of items returned by `query` (either `within` or item-matching `text`).
pub const QUERY_ITEMS_LIMIT: usize = 50;

/// Maximum number of user changes retained in the `changes()` ring buffer.
pub const CHANGES_RING_LIMIT: usize = 200;

/// Default timeout while waiting on an [`AllowFn`] gate (5 minutes, matching `@ui-sdk/core`).
pub const DEFAULT_ALLOW_TIMEOUT: Duration = Duration::from_secs(300);

/// Maximum time `act` waits for a `pending` component action to settle (15 seconds, matching `@ui-sdk/core`).
pub const PENDING_SETTLE_TIMEOUT: Duration = Duration::from_secs(15);

/// Boxed future returned by [`AllowFn`].
pub type AllowFuture = Pin<Box<dyn Future<Output = bool> + Send>>;

/// Pluggable gate deciding whether an agent action may execute.
///
/// The [`CancellationToken`] is cancelled if the wait times out so a confirmation UI can close.
pub type AllowFn = Arc<dyn Fn(AgentAction, CancellationToken) -> AllowFuture + Send + Sync>;

/// Boxed future returned by [`SettleFn`].
pub type SettleFuture = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Waits until the UI has applied every change made so far, so the registry describes the page as
/// it now is (the native counterpart of waiting for the browser to render a frame).
pub type SettleFn = Arc<dyn Fn() -> SettleFuture + Send + Sync>;

/// Wraps a synchronous closure as an [`AllowFn`].
#[must_use]
pub fn allow_sync<F>(f: F) -> AllowFn
where
    F: Fn(AgentAction) -> bool + Send + Sync + 'static,
{
    Arc::new(move |action, _cancel| {
        let allowed = f(action);
        Box::pin(async move { allowed })
    })
}

/// Wraps an asynchronous closure as an [`AllowFn`].
#[must_use]
pub fn allow_async<F, Fut>(f: F) -> AllowFn
where
    F: Fn(AgentAction, CancellationToken) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = bool> + Send + 'static,
{
    Arc::new(move |action, cancel| Box::pin(f(action, cancel)))
}

/// Allows every action, including `confirm`-marked controls (for automated tests or trusted local sessions).
#[must_use]
pub fn allow_all() -> AllowFn {
    allow_sync(|_| true)
}

/// Denies every action.
#[must_use]
pub fn deny_all() -> AllowFn {
    allow_sync(|_| false)
}

struct AgentBridgeInner {
    registry: Registry,
    allow: Option<AllowFn>,
    timeout: Duration,
    turn_lock: AsyncMutex<()>,
    settle: SyncMutex<Option<SettleFn>>,
    changes_buf: Arc<SyncMutex<VecDeque<ObservedChange>>>,
    _changes_sub: Subscription,
}

/// `@ui-sdk`-compatible semantic agent bridge over a [`Registry`].
#[derive(Clone)]
pub struct AgentBridge {
    inner: Arc<AgentBridgeInner>,
}

impl AgentBridge {
    /// Creates an agent bridge with no `allow` gate (`confirm`-marked controls fail with `Needs a person`).
    #[must_use]
    pub fn new(registry: Registry) -> Self {
        Self::build(registry, None, DEFAULT_ALLOW_TIMEOUT)
    }

    /// Creates an agent bridge with a custom [`AllowFn`] gate.
    #[must_use]
    pub fn with_allow(registry: Registry, allow: AllowFn) -> Self {
        Self::build(registry, Some(allow), DEFAULT_ALLOW_TIMEOUT)
    }

    /// Creates an agent bridge with an explicit [`AllowFn`] gate and wait timeout.
    #[must_use]
    pub fn with_options(registry: Registry, allow: Option<AllowFn>, timeout: Duration) -> Self {
        Self::build(registry, allow, timeout)
    }

    fn build(registry: Registry, allow: Option<AllowFn>, timeout: Duration) -> Self {
        let changes_buf = Arc::new(SyncMutex::new(VecDeque::with_capacity(CHANGES_RING_LIMIT)));
        let buf_for_sub = Arc::clone(&changes_buf);
        let sub = registry.subscribe(Arc::new(move |change: ObservedChange| {
            if change.source == ChangeSource::Agent {
                return;
            }
            let mut ring = buf_for_sub.lock();
            ring.push_back(change);
            while ring.len() > CHANGES_RING_LIMIT {
                ring.pop_front();
            }
        }));

        Self {
            inner: Arc::new(AgentBridgeInner {
                registry,
                allow,
                timeout,
                turn_lock: AsyncMutex::new(()),
                settle: SyncMutex::new(None),
                changes_buf,
                _changes_sub: sub,
            }),
        }
    }

    /// Installs the hook [`AgentBridge::settle`] awaits, replacing any earlier one.
    ///
    /// UI frameworks that apply registry changes on their own thread install one so `act` steps,
    /// `snapshot` and `query` see the page the previous step produced.
    pub fn set_settle(&self, settle: SettleFn) {
        *self.inner.settle.lock() = Some(settle);
    }

    /// Waits for the installed [`SettleFn`], if any, to report the UI caught up.
    pub async fn settle(&self) {
        let settle = self.inner.settle.lock().clone();
        if let Some(settle) = settle {
            settle().await;
        }
    }

    /// Underlying component [`Registry`].
    #[must_use]
    pub fn registry(&self) -> &Registry {
        &self.inner.registry
    }

    /// Lists every visible non-hidden component followed by retired `offPage` components.
    ///
    /// Caps at 100 entries (preserving `open == true` live popups first) and appends a `more`
    /// sentinel when truncated. Omits `items` when a component has more than 10 items.
    #[must_use]
    pub fn snapshot(&self) -> Vec<AgentComponent> {
        let live: Vec<AgentComponent> = self.live_visible().iter().map(describe_entry).collect();
        let off_page = self.inner.registry.off_page();
        let live_count = live.len();

        let mut all = live;
        all.extend(off_page);

        if all.len() <= SNAPSHOT_LIMIT {
            return all;
        }

        let open_indices: HashSet<usize> = all
            .iter()
            .enumerate()
            .take(live_count)
            .filter(|(_, comp)| comp.state.get("open") == Some(&Value::Bool(true)))
            .map(|(idx, _)| idx)
            .collect();

        let mut kept_indices: HashSet<usize> = HashSet::with_capacity(SNAPSHOT_LIMIT);
        for &idx in &open_indices {
            if kept_indices.len() < SNAPSHOT_LIMIT {
                kept_indices.insert(idx);
            }
        }
        if open_indices.len() > SNAPSHOT_LIMIT {
            kept_indices.clear();
            for (idx, comp) in all.iter().enumerate().take(live_count) {
                if comp.state.get("open") == Some(&Value::Bool(true)) {
                    kept_indices.insert(idx);
                    if kept_indices.len() == SNAPSHOT_LIMIT {
                        break;
                    }
                }
            }
        } else {
            let remaining = SNAPSHOT_LIMIT.saturating_sub(kept_indices.len());
            let mut added = 0usize;
            for idx in 0..all.len() {
                if added >= remaining {
                    break;
                }
                if !kept_indices.contains(&idx) {
                    kept_indices.insert(idx);
                    added += 1;
                }
            }
        }

        let dropped = all.len().saturating_sub(kept_indices.len());
        let mut out: Vec<AgentComponent> = all.into_iter().enumerate().filter(|(idx, _)| kept_indices.contains(idx)).map(|(_, comp)| comp).collect();
        out.push(AgentComponent::more_sentinel(dropped));
        out
    }

    /// Queries components or list items without opening closed popups.
    pub fn query(&self, query: Query) -> Result<Vec<AgentComponent>, SdkError> {
        let text = non_empty(query.text.as_deref());
        let within = non_empty(query.within.as_deref());
        let kind = non_empty(query.kind.as_deref());

        if text.is_none() && within.is_none() && kind.is_none() {
            return Err(SdkError::InvalidQuery("query takes text, within or kind. snapshot lists everything.".to_owned()));
        }

        let all_entries = self.inner.registry.scan_all();
        let visible: Vec<&LiveEntry> = all_entries.iter().filter(|entry| entry.is_effectively_visible()).collect();

        if let Some(within_ref) = within {
            let entry = find_entry(&all_entries, &visible, within_ref, None)?;
            let mut component = describe_entry(entry);
            let available_items: Vec<AgentItem> = if entry.policy.secret || (entry.snapshot.items_require_open && !entry.snapshot.is_open()) {
                Vec::new()
            } else {
                entry.snapshot.items.iter().map(|item| item.to_agent_item()).collect()
            };

            let matched = filter_items(&available_items, text);
            apply_query_items(&mut component, matched);

            let has_open_and_value = entry.snapshot.actions.iter().any(|a| a == "setOpen") && entry.snapshot.actions.iter().any(|a| a == "setValue");
            if available_items.is_empty() && !entry.snapshot.is_open() && (entry.snapshot.items_require_open || has_open_and_value) {
                component.note = Some(format!("Its items show while it's open. act's setValue takes an item's label and opens {} to find it.", entry.r#ref));
            }
            return Ok(vec![component]);
        }

        let mut found = Vec::new();
        for entry in &visible {
            let component = describe_entry(entry);
            if !matches_kind(&component.component, kind) {
                continue;
            }
            let matched_name = match text {
                None => true,
                Some(needle) => matches_label_or_row(component.label.as_deref(), component.row.as_deref(), needle),
            };
            if matched_name {
                found.push(component);
            } else if let Some(needle) = text
                && !entry.policy.secret
                && !(entry.snapshot.items_require_open && !entry.snapshot.is_open())
            {
                let items: Vec<AgentItem> = entry.snapshot.items.iter().map(|item| item.to_agent_item()).collect();
                let matched = filter_items(&items, Some(needle));
                if !matched.is_empty() {
                    let mut with_matched = component;
                    apply_query_items(&mut with_matched, matched);
                    found.push(with_matched);
                }
            }
        }

        for component in self.inner.registry.off_page() {
            if !matches_kind(&component.component, kind) {
                continue;
            }
            let matched_name = match text {
                None => true,
                Some(needle) => matches_label_or_row(component.label.as_deref(), component.row.as_deref(), needle),
            };
            if matched_name {
                found.push(component);
            }
        }

        Ok(cap_results(found))
    }

    /// Runs steps sequentially under [`ChangeSource::Agent`], stopping at the first error.
    pub async fn act(&self, steps: Vec<AgentStep>) -> ActResult {
        let _guard = self.inner.turn_lock.lock().await;
        self.settle().await;
        let before = self.capture_page();
        let mut step_logs = Vec::new();
        let mut touched = HashSet::new();
        let mut error = None;

        for (index, step) in steps.into_iter().enumerate() {
            let prior = self.capture_page();
            let performed = self.perform_step(step).await;
            self.settle().await;
            match performed {
                Ok((resolved_ref, result)) => {
                    touched.insert(resolved_ref.clone());
                    let diff = self.diff_since(&prior, &resolved_ref, false);
                    let changes = diff.changes;
                    let gone = diff.gone;
                    let wire_result = match result {
                        Value::Null | Value::Bool(true) => None,
                        other => Some(other),
                    };
                    step_logs.push(ActStepResult {
                        step: index,
                        r#ref: resolved_ref,
                        result: wire_result,
                        changes: if changes.is_empty() { None } else { Some(changes) },
                        gone: if gone.is_empty() { None } else { Some(gone) },
                    });
                }
                Err(err) => {
                    error = Some(ActError {
                        step: index,
                        message: err.to_string(),
                    });
                    break;
                }
            }
        }

        let final_diff = self.diff_since(&before, &ComponentRef::new(""), true);
        let after = final_diff.after;
        let appeared = final_diff.appeared;
        let open_components: Vec<AgentComponent> = after.iter().filter(|entry| touched.contains(&entry.r#ref) && entry.snapshot.is_open()).map(describe_entry).collect();

        let values = self.collect_values(&before, &after, &touched);

        ActResult {
            ok: error.is_none(),
            error,
            steps: step_logs,
            open: if open_components.is_empty() { None } else { Some(open_components) },
            appeared,
            values,
        }
    }

    /// Subscribes directly to every non-hidden settled [`ObservedChange`] (user or agent).
    #[must_use]
    pub fn subscribe(&self, listener: ChangeListener) -> Subscription {
        self.inner.registry.subscribe(listener)
    }

    /// Drains and returns buffered user changes (excluding `ChangeSource::Agent` and `hidden` components).
    #[must_use]
    pub fn changes(&self) -> Vec<ObservedChange> {
        let mut ring = self.inner.changes_buf.lock();
        ring.drain(..).collect()
    }

    /// Returns JSON Schema tool definitions matching `@ui-sdk/core`'s `agentTools`.
    #[must_use]
    pub fn tools(&self) -> Vec<AgentTool> {
        agent_tools()
    }

    fn live_visible(&self) -> Vec<LiveEntry> {
        self.inner.registry.scan_all().into_iter().filter(LiveEntry::is_effectively_visible).collect()
    }

    fn capture_page(&self) -> PageCapture {
        let all = self.inner.registry.scan_all();
        let mut shown = Vec::new();
        let mut shown_set = HashSet::new();
        let mut names = HashMap::new();
        let mut states = HashMap::new();

        for entry in all {
            states.insert(entry.r#ref.clone(), entry.snapshot.state.clone());
            if entry.is_effectively_visible() {
                shown_set.insert(entry.r#ref.clone());
                shown.push(entry.r#ref.clone());
                names.insert(
                    entry.r#ref.clone(),
                    CapturedName {
                        component: entry.snapshot.kind.clone(),
                        label: entry.snapshot.label.clone(),
                        row: entry.snapshot.row.clone(),
                    },
                );
            }
        }

        PageCapture { shown, shown_set, names, states }
    }

    fn diff_since(&self, before: &PageCapture, skip_ref: &ComponentRef, list_appeared: bool) -> DiffOutcome {
        let after = self.live_visible();
        let mut changes = Vec::new();

        for entry in &after {
            let Some(was_state) = before.states.get(&entry.r#ref) else {
                continue;
            };
            for key in entry.snapshot.effective_state_keys() {
                let was_val = was_state.get(&key);
                let now_val = entry.snapshot.state.get(&key);
                if was_val != now_val {
                    changes.push(AgentChange {
                        component: entry.snapshot.kind.clone(),
                        label: entry.snapshot.label.clone(),
                        key,
                        value: redact_value(entry.policy.secret, now_val.cloned().unwrap_or(Value::Null)),
                    });
                }
            }
            if before.shown_set.contains(&entry.r#ref) && before.names.get(&entry.r#ref).map(|n| n.row.as_deref()) != Some(entry.snapshot.row.as_deref()) {
                changes.push(AgentChange {
                    component: entry.snapshot.kind.clone(),
                    label: entry.snapshot.label.clone(),
                    key: "row".to_owned(),
                    value: entry.snapshot.row.clone().map_or(Value::Null, Value::String),
                });
            }
        }

        let after_refs: HashSet<&ComponentRef> = after.iter().map(|e| &e.r#ref).collect();
        let off_page_map: HashMap<ComponentRef, AgentComponent> = self.inner.registry.off_page().into_iter().map(|comp| (comp.r#ref.clone(), comp)).collect();

        let mut gone_refs = Vec::new();
        for prev_ref in &before.shown {
            if after_refs.contains(prev_ref) {
                continue;
            }
            gone_refs.push(prev_ref.clone());
            let was_state = before.states.get(prev_ref);
            let prev_name = before.names.get(prev_ref);

            if let (Some(was), Some(name)) = (was_state, prev_name)
                && was.get("open") == Some(&Value::Bool(true))
            {
                changes.push(AgentChange {
                    component: name.component.clone(),
                    label: name.label.clone(),
                    key: "open".to_owned(),
                    value: Value::Bool(false),
                });
            }

            if let (Some(was), Some(last)) = (was_state, off_page_map.get(prev_ref)) {
                for (key, was_val) in was {
                    if let Some(now_val) = last.state.get(key)
                        && was_val != now_val
                    {
                        changes.push(AgentChange {
                            component: last.component.clone(),
                            label: last.label.clone(),
                            key: key.clone(),
                            value: now_val.clone(),
                        });
                    }
                }
            }
        }

        let gone = if gone_refs.len() > 10 {
            gone_refs.into_iter().map(|r| r.0).collect()
        } else {
            gone_refs
                .into_iter()
                .map(|r| {
                    let label_parts: Vec<&str> = before
                        .names
                        .get(&r)
                        .into_iter()
                        .flat_map(|name| [name.label.as_deref(), name.row.as_deref()])
                        .flatten()
                        .filter(|s| !s.is_empty())
                        .collect();
                    if label_parts.is_empty() { r.0 } else { format!("{} {}", r.0, label_parts.join(", ")) }
                })
                .collect()
        };

        let appeared = if list_appeared {
            after
                .iter()
                .filter(|entry| &entry.r#ref != skip_ref && !before.shown_set.contains(&entry.r#ref))
                .map(describe_entry)
                .collect()
        } else {
            Vec::new()
        };

        DiffOutcome { changes, gone, after, appeared }
    }

    fn collect_values(&self, before: &PageCapture, after: &[LiveEntry], touched: &HashSet<ComponentRef>) -> BTreeMap<String, Value> {
        struct FieldValue {
            name: String,
            value: Value,
            priority: bool,
        }

        let mut fields = Vec::new();
        for entry in after {
            let state_keys = entry.snapshot.effective_state_keys();
            let Some(field_key) = pick_field_key(&state_keys) else {
                continue;
            };
            if entry.snapshot.is_open() {
                continue;
            }
            let now_val = entry.snapshot.state.get(field_key).cloned().unwrap_or(Value::Null);
            let was_val = before.states.get(&entry.r#ref).and_then(|s| s.get(field_key));
            let changed = was_val.is_none_or(|prev| prev != &now_val);
            fields.push(FieldValue {
                name: format!("{} {}", entry.r#ref, entry.snapshot.label.as_deref().unwrap_or_else(|| entry.snapshot.kind.as_str())),
                value: redact_value(entry.policy.secret, now_val),
                priority: touched.contains(&entry.r#ref) || changed,
            });
        }

        for comp in self.inner.registry.off_page() {
            let keys: Vec<String> = comp.state.keys().cloned().collect();
            let Some(field_key) = pick_field_key(&keys) else {
                continue;
            };
            let val = comp.state.get(field_key).cloned().unwrap_or(Value::Null);
            fields.push(FieldValue {
                name: format!("{} {}", comp.r#ref, comp.label.as_deref().unwrap_or_else(|| comp.component.as_str())),
                value: val,
                priority: touched.contains(&comp.r#ref),
            });
        }

        let mut kept: HashSet<usize> = HashSet::new();
        for (idx, field) in fields.iter().enumerate() {
            if field.priority && kept.len() < SNAPSHOT_LIMIT {
                kept.insert(idx);
            }
        }
        for idx in 0..fields.len() {
            if kept.len() >= SNAPSHOT_LIMIT {
                break;
            }
            kept.insert(idx);
        }

        let total = fields.len();
        let kept_len = kept.len();
        let mut out = BTreeMap::new();
        for (idx, field) in fields.into_iter().enumerate() {
            if kept.contains(&idx) {
                out.insert(field.name, field.value);
            }
        }
        if total > kept_len {
            out.insert("more".to_owned(), Value::from(total - kept_len));
        }
        out
    }

    async fn resolve_target_with_auto_reveal(&self, target: &str, action: &str) -> Result<LiveEntry, SdkError> {
        let all_entries = self.inner.registry.scan_all();
        let visible: Vec<&LiveEntry> = all_entries.iter().filter(|entry| entry.is_effectively_visible()).collect();

        match find_entry(&all_entries, &visible, target, Some(action)) {
            Ok(entry) => Ok(entry.clone()),
            Err(SdkError::NotFound(not_found_msg)) => {
                let revealable: Vec<&LiveEntry> = all_entries
                    .iter()
                    .filter(|entry| !entry.policy.hidden && !entry.inert && entry.snapshot.visible && !entry.closed_revealing_ancestors.is_empty())
                    .collect();
                if revealable.is_empty() {
                    return Err(SdkError::NotFound(not_found_msg));
                }
                let matched = match find_entry(&all_entries, &revealable, target, Some(action)) {
                    Ok(entry) => entry.clone(),
                    Err(SdkError::NotFound(_)) => return Err(SdkError::NotFound(not_found_msg)),
                    Err(other) => return Err(other),
                };

                // Open each closed revealing ancestor outermost-to-innermost, honoring policy & disabled state.
                for ancestor_ref in &matched.closed_revealing_ancestors {
                    let Some(ancestor) = self.inner.registry.entry_for(ancestor_ref) else {
                        return Err(SdkError::NotFound(format!("{ancestor_ref} is no longer on the page.")));
                    };
                    if ancestor.policy.hidden {
                        return Err(SdkError::Hidden(format!("\"{target}\" isn't available to agents here. Ask the person.")));
                    }
                    if ancestor.snapshot.is_open() {
                        continue;
                    }
                    if ancestor.snapshot.is_disabled() {
                        return Err(SdkError::Disabled(format!("{} {} is disabled now.", ancestor.snapshot.kind, ancestor.r#ref)));
                    }
                    let what = format!("open \"{}\"", ancestor.snapshot.label.as_deref().unwrap_or_else(|| ancestor.snapshot.kind.as_str()));
                    self.check_allow(
                        AgentAction {
                            r#ref: ancestor.r#ref.clone(),
                            component: ancestor.snapshot.kind.clone(),
                            label: ancestor.snapshot.label.clone(),
                            action: "setOpen".to_owned(),
                            args: vec![Value::Bool(true)],
                            confirm: ancestor.policy.confirm.clone(),
                        },
                        &what,
                    )
                    .await?;

                    let Some(fresh_ancestor) = self.inner.registry.entry_for(ancestor_ref) else {
                        return Err(SdkError::NotFound(format!("{ancestor_ref} is no longer on the page.")));
                    };
                    if fresh_ancestor.policy.hidden {
                        return Err(SdkError::Hidden(format!("{ancestor_ref} isn't available to agents now.")));
                    }
                    if fresh_ancestor.snapshot.is_disabled() {
                        return Err(SdkError::Disabled(format!("{} {} is disabled now.", fresh_ancestor.snapshot.kind, fresh_ancestor.r#ref)));
                    }
                    fresh_ancestor.adapter.invoke("setOpen", &[Value::Bool(true)], ChangeSource::Agent)?;
                    self.settle().await;
                }

                let Some(revealed) = self.inner.registry.entry_for(&matched.r#ref) else {
                    return Err(SdkError::NotFound(format!("{} is no longer on the page.", matched.r#ref)));
                };
                if revealed.policy.hidden {
                    return Err(SdkError::Hidden(format!("\"{target}\" isn't available to agents here. Ask the person.")));
                }
                if !revealed.is_effectively_visible() {
                    return Err(SdkError::NotFound(format!("{} did not become visible after opening its disclosure.", matched.r#ref)));
                }
                Ok(revealed)
            }
            Err(other) => Err(other),
        }
    }

    async fn perform_step(&self, step: AgentStep) -> Result<(ComponentRef, Value), SdkError> {
        if step.r#ref.trim().is_empty() {
            return Err(SdkError::InvalidStep("A step needs a ref: a component's ref from snapshot, or its label.".to_owned()));
        }
        if step.action.is_empty() {
            return Err(SdkError::InvalidStep(format!("A step on \"{}\" needs an action, like \"press\".", step.r#ref)));
        }

        let entry = self.resolve_target_with_auto_reveal(&step.r#ref, &step.action).await?;
        let described = describe_entry(&entry);

        if entry.snapshot.is_disabled() {
            return Err(SdkError::Disabled(format!("{} {} is disabled now.", entry.snapshot.kind, entry.r#ref)));
        }

        if !described.actions.iter().any(|a| a == &step.action) {
            return Err(SdkError::UnsupportedAction(format!(
                "{} {} takes no {} now. It takes: {}.",
                entry.snapshot.kind,
                entry.r#ref,
                step.action,
                if described.actions.is_empty() { "nothing".to_owned() } else { described.actions.join(", ") }
            )));
        }

        let mut resolved_args = step.args;
        let mut effective_policy = entry.policy.clone();
        let pre_revision = entry.snapshot.revision;
        let mut pressed_button_label: Option<String> = None;
        let mut chosen_item_values: Vec<String> = Vec::new();
        let action_what: String;

        if step.action == "press" {
            let button_arg = resolved_args.first().and_then(Value::as_str).map(ToOwned::to_owned);
            let target_btn = resolve_press_target(&entry, button_arg.as_deref())?;
            if let Some(btn) = target_btn {
                effective_policy = btn.policy.inherit_from(&entry.policy);
                if effective_policy.hidden {
                    return Err(SdkError::Hidden(format!("\"{}\" isn't available to agents here. Ask the person.", btn.label)));
                }
                if btn.disabled {
                    return Err(SdkError::Disabled(format!("\"{}\" in {} is disabled now.", btn.label, entry.r#ref)));
                }
                action_what = format!("press \"{}\"", btn.label);
                pressed_button_label = Some(btn.label.clone());
                if resolved_args.is_empty() {
                    resolved_args.push(Value::String(btn.label));
                } else {
                    resolved_args[0] = Value::String(btn.label);
                }
            } else {
                action_what = format!("press \"{}\"", entry.snapshot.label.as_deref().unwrap_or_else(|| entry.snapshot.kind.as_str()));
            }
        } else {
            action_what = "make this change".to_owned();
            if matches!(step.action.as_str(), "setValue" | "select" | "toggle") && !entry.snapshot.items.is_empty() {
                if let Some(first_str) = resolved_args.first().and_then(Value::as_str) {
                    let chosen = resolve_item_value(&entry, first_str, effective_policy.secret)?;
                    ensure_item_enabled(&entry, &chosen, effective_policy.secret)?;
                    chosen_item_values.push(chosen.clone());
                    resolved_args[0] = Value::String(chosen);
                } else if step.action == "setValue"
                    && let Some(arr) = resolved_args.first().and_then(Value::as_array)
                {
                    let mut resolved_arr = Vec::with_capacity(arr.len());
                    for elem in arr {
                        let Some(raw) = elem.as_str() else {
                            return Err(SdkError::InvalidArgument("setValue array elements must be strings.".to_owned()));
                        };
                        let chosen = resolve_item_value(&entry, raw, effective_policy.secret)?;
                        ensure_item_enabled(&entry, &chosen, effective_policy.secret)?;
                        chosen_item_values.push(chosen.clone());
                        resolved_arr.push(Value::String(chosen));
                    }
                    resolved_args[0] = Value::Array(resolved_arr);
                }
            }
        }

        // Enforce confirmation and pluggable allow gate.
        self.check_allow(
            AgentAction {
                r#ref: entry.r#ref.clone(),
                component: entry.snapshot.kind.clone(),
                label: entry.snapshot.label.clone(),
                action: step.action.clone(),
                args: resolved_args.clone(),
                confirm: effective_policy.confirm.clone(),
            },
            &action_what,
        )
        .await?;

        // Re-verify live registration, visibility, revision, policy, and disabled state after awaiting `allow`.
        let Some(refreshed_entry) = self.inner.registry.entry_for(&entry.r#ref) else {
            return Err(SdkError::NotFound(format!("{} is no longer on the page.", entry.r#ref)));
        };
        let refreshed_base_policy = refreshed_entry.policy.clone();
        let refreshed_snap = refreshed_entry.snapshot.clone();
        if refreshed_base_policy.hidden || effective_policy.hidden {
            return Err(SdkError::Hidden(format!("{} isn't available to agents now.", entry.r#ref)));
        }
        if !refreshed_entry.is_effectively_visible() {
            return Err(SdkError::NotFound(format!("{} is no longer visible.", entry.r#ref)));
        }
        if refreshed_snap.revision != pre_revision {
            return Err(SdkError::ActionFailed(format!("{} changed while awaiting approval.", entry.r#ref)));
        }
        if refreshed_snap.is_disabled() {
            return Err(SdkError::Disabled(format!("{} {} is disabled now.", refreshed_snap.kind, entry.r#ref)));
        }

        let refreshed_effective_policy = if step.action == "press"
            && let Some(btn_label) = &pressed_button_label
        {
            let Some(btn) = resolve_press_target(&refreshed_entry, Some(btn_label.as_str()))? else {
                return Err(SdkError::NotFound(format!("No button \"{btn_label}\" in {}.", entry.r#ref)));
            };
            let btn_policy = btn.policy.inherit_from(&refreshed_base_policy);
            if btn_policy.hidden {
                return Err(SdkError::Hidden(format!("\"{}\" isn't available to agents here. Ask the person.", btn.label)));
            }
            if btn.disabled {
                return Err(SdkError::Disabled(format!("\"{}\" in {} is disabled now.", btn.label, entry.r#ref)));
            }
            btn_policy
        } else {
            refreshed_base_policy
        };

        if refreshed_effective_policy.confirm != effective_policy.confirm {
            return Err(SdkError::ActionFailed(format!("Confirmation policy on {} changed while awaiting approval.", entry.r#ref)));
        }

        let is_secret = refreshed_effective_policy.secret || effective_policy.secret;
        for chosen in &chosen_item_values {
            ensure_item_enabled(&refreshed_entry, chosen, is_secret)?;
        }

        let display_name = refreshed_snap.label.as_deref().unwrap_or_else(|| refreshed_snap.kind.as_str());

        let raw_result = entry.adapter.invoke(&step.action, &resolved_args, ChangeSource::Agent).map_err(|err| {
            if is_secret {
                SdkError::ActionFailed(format!("{} on {} ({}) failed: {}", step.action, display_name, entry.r#ref, REDACTED))
            } else {
                err
            }
        })?;

        let post_snap = self.await_settled(&entry).await;
        if let Some(post_error) = post_snap.error {
            let reason = if is_secret { REDACTED } else { &post_error };
            return Err(SdkError::ActionFailed(format!("{} on {} ({}) failed: {}", step.action, display_name, entry.r#ref, reason)));
        }

        let final_result = if is_secret && !raw_result.is_boolean() { redact_value(true, raw_result) } else { raw_result };

        Ok((entry.r#ref, final_result))
    }

    async fn await_settled(&self, entry: &LiveEntry) -> ComponentSnapshot {
        let snap = entry.adapter.inspect();
        if !snap.pending {
            return snap;
        }

        let notify = Arc::new(Notify::new());
        let notify_for_sub = Arc::clone(&notify);
        let watched_ref = entry.r#ref.clone();
        let _sub = self.inner.registry.subscribe(Arc::new(move |change: ObservedChange| {
            if change.r#ref == watched_ref && (change.key == "pending" || change.key == "error") {
                notify_for_sub.notify_one();
            }
        }));

        let deadline = tokio::time::Instant::now() + PENDING_SETTLE_TIMEOUT;
        loop {
            let notified = notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            let snap = entry.adapter.inspect();
            if !snap.pending || self.inner.registry.policy_for(&entry.r#ref).is_none() {
                return snap;
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return snap;
            }
            let remaining = deadline.saturating_duration_since(now);
            let poll_wait = remaining.min(Duration::from_millis(20));
            tokio::select! {
                () = notified => {}
                () = tokio::time::sleep(poll_wait) => {}
            }
        }
    }

    async fn check_allow(&self, action: AgentAction, what: &str) -> Result<(), SdkError> {
        if let Some(confirm) = &action.confirm
            && self.inner.allow.is_none()
        {
            return Err(SdkError::NeedsConfirm {
                confirm: confirm.clone(),
                message: format!("Needs a person: \"{confirm}\". Ask them to {what} themselves."),
            });
        }

        let Some(allow) = &self.inner.allow else {
            return Ok(());
        };

        let confirm = action.confirm.clone();
        let action_name = action.action.clone();
        let target_ref = action.r#ref.clone();
        let cancel = CancellationToken::new();
        let drop_guard = cancel.clone().drop_guard();
        let fut = allow(action, cancel.clone());
        let sleep = tokio::time::sleep(self.inner.timeout);
        tokio::pin!(fut);
        tokio::pin!(sleep);

        tokio::select! {
            allowed = &mut fut => {
                drop_guard.disarm();
                if allowed {
                    Ok(())
                } else if let Some(confirm_msg) = confirm {
                    Err(SdkError::Denied(format!(
                        "The person said no to \"{confirm_msg}\"."
                    )))
                } else {
                    Err(SdkError::Denied(format!(
                        "The app refused {action_name} on {target_ref}."
                    )))
                }
            }
            () = &mut sleep => {
                drop(drop_guard);
                Err(SdkError::Timeout(format!(
                    "No answer to {action_name} on {target_ref} in {} seconds.",
                    self.inner.timeout.as_secs()
                )))
            }
        }
    }
}

fn ensure_item_enabled(entry: &LiveEntry, chosen: &str, secret: bool) -> Result<(), SdkError> {
    if let Some(item) = entry.snapshot.items.iter().find(|it| it.value == chosen)
        && item.disabled
    {
        let display_label = if secret {
            REDACTED
        } else if item.label.is_empty() {
            &item.value
        } else {
            &item.label
        };
        return Err(SdkError::Disabled(format!(
            "\"{}\" in {} ({}) is disabled now.",
            display_label,
            entry.snapshot.label.as_deref().unwrap_or_else(|| entry.snapshot.kind.as_str()),
            entry.r#ref
        )));
    }
    Ok(())
}

struct DiffOutcome {
    changes: Vec<AgentChange>,
    gone: Vec<String>,
    after: Vec<LiveEntry>,
    appeared: Vec<AgentComponent>,
}

struct CapturedName {
    component: ComponentKind,
    label: Option<String>,
    row: Option<String>,
}

struct PageCapture {
    shown: Vec<ComponentRef>,
    shown_set: HashSet<ComponentRef>,
    names: HashMap<ComponentRef, CapturedName>,
    states: HashMap<ComponentRef, BTreeMap<String, Value>>,
}
