use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use parking_lot::Mutex;
use serde_json::{Value, json};
use ui_sdk::{
    AgentBridge, AgentPolicy, AgentStep, CHANGES_RING_LIMIT, ChangeSource, ComponentAdapter, ComponentKind, ComponentSnapshot, NumberInput, OptionItem, QUERY_ITEMS_LIMIT, Query, Registry,
    SNAPSHOT_LIMIT, SdkError, Select, WorkAction, allow_all,
};

struct MockComponent {
    kind: ComponentKind,
    id: String,
    label: Option<String>,
    row: Option<String>,
    state: Mutex<BTreeMap<String, Value>>,
    items: Vec<OptionItem>,
    actions: Vec<String>,
    last_source: Mutex<Option<ChangeSource>>,
    registry: Registry,
    my_ref: Mutex<Option<ui_sdk::ComponentRef>>,
}

impl MockComponent {
    fn new(registry: &Registry, kind: ComponentKind, id: &str, label: Option<&str>, actions: Vec<&str>) -> Self {
        Self {
            kind,
            id: id.to_owned(),
            label: label.map(ToOwned::to_owned),
            row: None,
            state: Mutex::new(BTreeMap::new()),
            items: Vec::new(),
            actions: actions.into_iter().map(ToOwned::to_owned).collect(),
            last_source: Mutex::new(None),
            registry: registry.clone(),
            my_ref: Mutex::new(None),
        }
    }

    fn with_row(mut self, row: &str) -> Self {
        self.row = Some(row.to_owned());
        self
    }

    fn with_open(self, open: bool) -> Self {
        self.state.lock().insert("open".to_owned(), Value::Bool(open));
        self
    }

    fn with_value(self, value: Value) -> Self {
        self.state.lock().insert("value".to_owned(), value);
        self
    }

    fn build(self) -> Arc<Self> {
        Arc::new(self)
    }

    fn emit_user_value(&self, next: Value) {
        let prev = self.state.lock().insert("value".to_owned(), next.clone()).unwrap_or(Value::Null);
        if let Some(r) = self.my_ref.lock().clone() {
            self.registry.report_change(&r, "value", next, prev, "user-edit", ChangeSource::Mouse);
        }
    }
}

impl ComponentAdapter for MockComponent {
    fn inspect(&self) -> ComponentSnapshot {
        ComponentSnapshot {
            kind: self.kind.clone(),
            id: self.id.clone(),
            label: self.label.clone(),
            row: self.row.clone(),
            state: self.state.lock().clone(),
            items: self.items.clone(),
            actions: self.actions.clone(),
            is_own_button: self.kind == ComponentKind::Button,
            policy: AgentPolicy::default(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        *self.last_source.lock() = Some(source);
        match action {
            "setValue" => {
                let next = args.first().cloned().unwrap_or(Value::Null);
                let prev = self.state.lock().insert("value".to_owned(), next.clone()).unwrap_or(Value::Null);
                if let Some(r) = self.my_ref.lock().clone() {
                    self.registry.report_change(&r, "value", next.clone(), prev, "set-value", source);
                }
                Ok(next)
            }
            "setOpen" => {
                let next = args.first().and_then(Value::as_bool).unwrap_or(false);
                self.state.lock().insert("open".to_owned(), Value::Bool(next));
                Ok(Value::Bool(next))
            }
            "press" => Ok(Value::String(format!("Pressed \"{}\"", self.label.as_deref().unwrap_or("button")))),
            other => Err(SdkError::UnsupportedAction(other.to_owned())),
        }
    }
}

#[test]
fn snapshot_cap_preserves_open_popups_and_appends_more_sentinel() {
    let registry = Registry::new();
    let mut handles = Vec::new();
    for i in 0..120 {
        let is_open = i == 108 || i == 115;
        let kind = if is_open { ComponentKind::Dialog } else { ComponentKind::TextField };
        let mut comp = MockComponent::new(&registry, kind, &format!("id-{i}"), Some(&format!("Field {i}")), vec!["setValue"]).with_value(json!(i));
        if is_open {
            comp = comp.with_open(true);
        }
        handles.push(registry.register(comp.build()));
    }

    let bridge = AgentBridge::new(registry);
    let snap = bridge.snapshot();
    assert_eq!(snap.len(), SNAPSHOT_LIMIT + 1);

    // Open popups at indices 108 and 115 must be preserved!
    assert!(snap.iter().any(|c| c.label.as_deref() == Some("Field 108")));
    assert!(snap.iter().any(|c| c.label.as_deref() == Some("Field 115")));

    // Final entry is the exact `more` sentinel
    let sentinel = snap.last().expect("sentinel");
    let sentinel_json = serde_json::to_value(sentinel).expect("serialize");
    assert_eq!(
        sentinel_json,
        json!({
            "ref": "more",
            "component": "more",
            "more": 20,
            "use": "query",
            "actions": []
        })
    );
}

#[test]
fn snapshot_omits_items_over_10_and_tracks_off_page_and_ref_reuse() {
    let registry = Registry::new();
    let small_items: Vec<OptionItem> = (0..10).map(|i| OptionItem::new(format!("v{i}"), format!("Item {i}"))).collect();
    let big_items: Vec<OptionItem> = (0..11).map(|i| OptionItem::new(format!("b{i}"), format!("Big {i}"))).collect();

    let small_select = Select::new("s-small", "Small", small_items);
    let big_select = Select::new("s-big", "Big", big_items);
    let _h_small = small_select.register(&registry);
    let h_big = big_select.register(&registry);
    let big_ref = h_big.r#ref().clone();

    big_select.select("b3", ChangeSource::Mouse).expect("select");

    let bridge = AgentBridge::new(registry.clone());
    let snap = bridge.snapshot();
    assert_eq!(snap[0].items.as_ref().map(Vec::len), Some(10));
    assert!(snap[1].items.is_none());

    // Retire big_select -> appears at end with offPage: true and retained value
    drop(h_big);
    let snap_after_retire = bridge.snapshot();
    assert_eq!(snap_after_retire.len(), 2);
    assert_eq!(snap_after_retire[1].r#ref, big_ref);
    assert_eq!(snap_after_retire[1].off_page, Some(true));
    assert_eq!(snap_after_retire[1].state.get("value"), Some(&json!("b3")));
    assert!(snap_after_retire[1].actions.is_empty());

    // Remounting same component identity reuses its ref and clears offPage
    let remounted = Select::new("s-big-2", "Big", vec![OptionItem::new("b3", "Big 3")]);
    let h_remount = remounted.register(&registry);
    assert_eq!(h_remount.r#ref(), &big_ref);
    let snap_remounted = bridge.snapshot();
    assert_eq!(snap_remounted.len(), 2);
    assert_eq!(snap_remounted[1].off_page, None);
}

#[test]
fn query_validation_folding_within_cap_and_never_opens_closed_popups() {
    let registry = Registry::new();

    // Select with 65 items (tests 50-item cap + `more`)
    let many: Vec<OptionItem> = (0..65).map(|i| OptionItem::new(format!("r{i}"), format!("Region {i}"))).collect();
    let region_select = Select::new("region", "Café Region", many);
    let _h_region = region_select.register(&registry);

    // Closed select whose items require open -> query must NOT open it and must attach `note`
    let lazy_select = Select::new("lazy", "Lazy Picker", vec![OptionItem::new("x", "Hidden Until Open")]).with_items_require_open(true);
    let _h_lazy = lazy_select.register(&registry);

    // AlertDialog to test kind suffix match ("dialog" -> "alert-dialog")
    let dialog = MockComponent::new(&registry, ComponentKind::AlertDialog, "dlg", Some("Confirm Straße"), vec!["setOpen"])
        .with_row("Row Munich")
        .with_open(false)
        .build();
    let _h_dlg = registry.register(dialog);

    let bridge = AgentBridge::new(registry);

    // Empty query returns InvalidQuery error
    let err = bridge.query(Query::default()).expect_err("empty query");
    assert!(matches!(err, SdkError::InvalidQuery(_)));

    // Whole-word case/diacritic folding on label + row
    let cafe = bridge.query(Query::text("cafe")).expect("cafe query");
    assert_eq!(cafe.len(), 1);
    assert_eq!(cafe[0].label.as_deref(), Some("Café Region"));

    let strasse = bridge.query(Query::text("strasse")).expect("strasse query");
    assert_eq!(strasse.len(), 1);
    assert_eq!(strasse[0].label.as_deref(), Some("Confirm Straße"));

    // Whole-word must NOT match substring of word
    assert!(bridge.query(Query::text("caf")).expect("partial").is_empty());

    // Text fallback substring match against items
    let item_match = bridge.query(Query::text("Region 42")).expect("item substring");
    assert_eq!(item_match.len(), 1);
    assert_eq!(item_match[0].items.as_ref().expect("matched items")[0].value, "r42");

    // `within` caps items at 50 + `more: 15`, and never opens the select
    let within_all = bridge.query(Query::within("Café Region")).expect("within");
    assert_eq!(within_all.len(), 1);
    assert_eq!(within_all[0].items.as_ref().map(Vec::len), Some(QUERY_ITEMS_LIMIT));
    assert_eq!(within_all[0].more, Some(15));
    assert!(!region_select.is_open());

    // `within` on closed lazy select leaves it closed and attaches `note`
    let within_lazy = bridge.query(Query::within("Lazy Picker")).expect("within lazy");
    assert!(!lazy_select.is_open());
    assert!(within_lazy[0].note.as_deref().is_some_and(|n| n.contains("Its items show while it's open")));

    // `kind` suffix match: "dialog" matches "alert-dialog"
    let dialogs = bridge.query(Query::kind("dialog")).expect("kind dialog");
    assert_eq!(dialogs.len(), 1);
    assert_eq!(dialogs[0].component, ComponentKind::AlertDialog);
}

#[tokio::test]
async fn act_ref_resolution_tiers_disambiguation_stop_on_error_and_agent_source() {
    let registry = Registry::new();

    // Two components sharing the word "Price": a number-input and a button -> disambiguated by action capability!
    let price_input = NumberInput::new("num-price", "Price").with_min(0.0);
    let _h_price_input = price_input.register(&registry);

    let pressed_count = Arc::new(AtomicUsize::new(0));
    let pressed_clone = Arc::clone(&pressed_count);
    let price_btn = WorkAction::new("btn-price", "Price").on_press(move |source| {
        assert_eq!(source, ChangeSource::Agent);
        pressed_clone.fetch_add(1, Ordering::SeqCst);
        Ok(Value::Bool(true))
    });
    let _h_price_btn = price_btn.register(&registry);

    // Select for Tier 2 item-label resolution ("Germany")
    let country = Select::new("country", "Destination", vec![OptionItem::new("de", "Germany"), OptionItem::new("us", "United States")]);
    let _h_country = country.register(&registry);

    // Two dialogs (neither label contains "dialog"): one closed, one open -> Tier 3 "dialog" disambiguates to the open one!
    let closed_dlg = MockComponent::new(&registry, ComponentKind::Dialog, "d-closed", Some("Preferences"), vec!["setOpen"])
        .with_open(false)
        .build();
    let open_dlg = MockComponent::new(&registry, ComponentKind::AlertDialog, "d-open", Some("Confirm Removal"), vec!["setOpen"])
        .with_open(true)
        .build();
    let _h_closed = registry.register(closed_dlg.clone());
    let _h_open = registry.register(open_dlg.clone());

    let bridge = AgentBridge::with_allow(registry, allow_all());

    let res = bridge
        .act(vec![
            // Disambiguates "Price" -> NumberInput because button doesn't take setValue
            AgentStep::new("Price", "setValue").with_args(vec![json!(42)]),
            // Disambiguates "Price" -> WorkAction button because number-input doesn't take press
            AgentStep::new("Price", "press"),
            // Tier 2: item label "Germany" resolves to Destination select
            AgentStep::new("Germany", "setValue").with_args(vec![json!("Germany")]),
            // Tier 3: "dialog" matches both dialogs, disambiguates to open AlertDialog
            AgentStep::new("dialog", "setOpen").with_args(vec![json!(false)]),
        ])
        .await;

    assert!(res.ok, "unexpected error: {:?}", res.error);
    assert_eq!(res.steps.len(), 4);
    assert_eq!(price_input.value(), Some(42.0));
    assert_eq!(pressed_count.load(Ordering::SeqCst), 1);
    assert_eq!(country.value().as_deref(), Some("de"));
    assert_eq!(*open_dlg.last_source.lock(), Some(ChangeSource::Agent));
    assert_eq!(open_dlg.state.lock().get("open"), Some(&json!(false)));

    // Stop at first error: step 0 runs, step 1 fails, step 2 never runs
    let stop_res = bridge
        .act(vec![
            AgentStep::new("Price", "setValue").with_args(vec![json!(50)]),
            AgentStep::new("DoesNotExist", "press"),
            AgentStep::new("Price", "setValue").with_args(vec![json!(99)]),
        ])
        .await;
    assert!(!stop_res.ok);
    assert_eq!(stop_res.steps.len(), 1);
    assert_eq!(stop_res.error.expect("error").step, 1);
    assert_eq!(price_input.value(), Some(50.0));
}

#[tokio::test]
async fn observed_changes_filters_agent_source_and_enforces_200_ring_buffer() {
    let registry = Registry::new();
    let comp = MockComponent::new(&registry, ComponentKind::TextField, "notes", Some("Notes"), vec!["setValue"])
        .with_value(json!(""))
        .build();
    let handle = registry.register(comp.clone());
    *comp.my_ref.lock() = Some(handle.r#ref().clone());

    let bridge = AgentBridge::with_allow(registry, allow_all());

    let sub_sources = Arc::new(Mutex::new(Vec::new()));
    let sub_clone = Arc::clone(&sub_sources);
    let _sub = bridge.subscribe(Arc::new(move |change| {
        sub_clone.lock().push(change.source);
    }));

    // Agent change goes to `subscribe` but is DROPPED from `changes()`
    let res = bridge.act(vec![AgentStep::new("Notes", "setValue").with_args(vec![json!("from-agent")])]).await;
    assert!(res.ok);
    assert_eq!(*sub_sources.lock(), vec![ChangeSource::Agent]);
    assert!(bridge.changes().is_empty());

    // Emit 250 user changes -> ring buffer keeps the latest 200 (50..250)
    for i in 0..250 {
        comp.emit_user_value(json!(i));
    }
    let drained = bridge.changes();
    assert_eq!(drained.len(), CHANGES_RING_LIMIT);
    assert_eq!(drained[0].value, json!(50));
    assert_eq!(drained[CHANGES_RING_LIMIT - 1].value, json!(249));

    // Drained ring is now empty
    assert!(bridge.changes().is_empty());
}

#[test]
fn tools_returns_three_ui_sdk_schemas() {
    let bridge = AgentBridge::new(Registry::new());
    let tools = bridge.tools();
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, vec!["snapshot", "act", "query"]);
    assert_eq!(tools[1].input_schema["required"], json!(["steps"]));
}
