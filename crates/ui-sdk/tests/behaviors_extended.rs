use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::json;
use ui_sdk::{
    AgentBridge, AgentPolicy, AgentStep, Autocomplete, ChangeSource, Collapsible, ComponentKind, Dialog, DialogButton, Menu, MenuActionItem, Meter, OptionItem, Orientation, Popover, Progress, Query,
    RadioGroup, RadioOption, Registry, SegmentedControl, Select, Switch, TabItem, Tabs, ToastMessage, ToastQueue, ToastTone, ToggleGroup, ToggleOption, allow_all,
};

#[tokio::test]
async fn switch_toggles_and_respects_policies() {
    let registry = Registry::new();
    let seen_user = Arc::new(AtomicBool::new(false));
    let seen_clone = Arc::clone(&seen_user);

    let sw = Switch::new("auto-buy", "Auto-buy", false)
        .with_description("Enable automated checkout")
        .with_policy(AgentPolicy::new().with_confirm("Turn on Auto-buy"))
        .on_change(move |checked, source| {
            if source == ChangeSource::Mouse && checked {
                seen_clone.store(true, Ordering::SeqCst);
            }
        });
    let _h = sw.register(&registry);

    // Blocked without allow gate.
    let blocked_bridge = AgentBridge::new(registry.clone());
    let res = blocked_bridge.act(vec![AgentStep::new("Auto-buy", "setChecked").with_args(vec![json!(true)])]).await;
    assert!(!res.ok);
    assert!(!sw.checked());

    // Allowed with allow_all().
    let bridge = AgentBridge::with_allow(registry.clone(), allow_all());
    let snap = bridge.snapshot();
    assert_eq!(snap[0].component, ComponentKind::Switch);
    assert_eq!(snap[0].state.get("checked"), Some(&json!(false)));

    let res = bridge.act(vec![AgentStep::new("Auto-buy", "setChecked").with_args(vec![json!(true)])]).await;
    assert!(res.ok, "unexpected error: {:?}", res.error);
    assert!(sw.checked());
    assert!(bridge.changes().is_empty(), "agent changes stay out of user changes()");

    let res = bridge.act(vec![AgentStep::new("Auto-buy", "toggle")]).await;
    assert!(res.ok);
    assert!(!sw.checked());

    // Human toggle records user change and invokes callback with Mouse.
    sw.toggle(ChangeSource::Mouse);
    assert!(sw.checked());
    assert!(seen_user.load(Ordering::SeqCst));
    assert_eq!(bridge.changes().len(), 1);
}

#[tokio::test]
async fn tabs_supports_orientation_disabled_select_and_dynamic_updates() {
    let registry = Registry::new();
    let tabs = Tabs::new(
        "settings-tabs",
        "Settings sections",
        vec![
            TabItem::new("general", "General").with_count(2),
            TabItem::new("billing", "Billing").disabled(true),
            TabItem::new("security", "Security"),
        ],
        Some("general".to_owned()),
    )
    .with_orientation(Orientation::Vertical);
    let _h = tabs.register(&registry);

    let bridge = AgentBridge::new(registry);
    let snap = bridge.snapshot();
    assert_eq!(snap[0].component, ComponentKind::Tabs);
    assert_eq!(snap[0].state.get("orientation"), Some(&json!("vertical")));
    assert_eq!(snap[0].state.get("value"), Some(&json!("general")));

    // Disabled tab is rejected.
    let res = bridge.act(vec![AgentStep::new("Settings sections", "select").with_args(vec![json!("Billing")])]).await;
    assert!(!res.ok);
    assert_eq!(tabs.value().as_deref(), Some("general"));

    // Select by label via `select` action.
    let res = bridge.act(vec![AgentStep::new("Settings sections", "select").with_args(vec![json!("Security")])]).await;
    assert!(res.ok, "unexpected error: {:?}", res.error);
    assert_eq!(tabs.value().as_deref(), Some("security"));

    // Next wraps around disabled tab back to General.
    let res = bridge.act(vec![AgentStep::new("Settings sections", "next")]).await;
    assert!(res.ok);
    assert_eq!(tabs.value().as_deref(), Some("general"));

    // Dynamic update without re-registering enables Billing and adds Alerts.
    tabs.set_items(vec![
        TabItem::new("general", "General"),
        TabItem::new("billing", "Billing"),
        TabItem::new("alerts", "Alerts").with_count(4),
    ]);
    let res = bridge.act(vec![AgentStep::new("Settings sections", "setValue").with_args(vec![json!("Alerts")])]).await;
    assert!(res.ok, "unexpected error: {:?}", res.error);
    assert_eq!(tabs.value().as_deref(), Some("alerts"));
}

#[tokio::test]
async fn dialog_open_close_buttons_and_confirm_policy() {
    let registry = Registry::new();
    let saved = Arc::new(AtomicUsize::new(0));
    let saved_clone = Arc::clone(&saved);

    let dlg = Dialog::new("edit-item", "Edit item")
        .with_description("Update watch settings")
        .with_button(DialogButton::new("Cancel").closes_dialog(true))
        .with_button(
            DialogButton::new("Save changes")
                .primary(true)
                .closes_dialog(true)
                .with_policy(AgentPolicy::new().with_confirm("Save updated settings"))
                .on_press(move |_| {
                    saved_clone.fetch_add(1, Ordering::SeqCst);
                    Ok(json!({ "saved": true }))
                }),
        );
    let _h = dlg.register(&registry);

    let bridge = AgentBridge::new(registry.clone());
    assert!(bridge.snapshot().is_empty(), "closed dialog is hidden from snapshot");

    dlg.open(ChangeSource::Mouse);
    let snap = bridge.snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].component, ComponentKind::Dialog);
    assert_eq!(snap[0].buttons.as_deref(), Some(&["Cancel".to_owned(), "Save changes".to_owned()][..]));

    // Confirm-marked button blocked without allow gate.
    let blocked = bridge.act(vec![AgentStep::new("Edit item", "press").with_args(vec![json!("Save changes")])]).await;
    assert!(!blocked.ok);
    assert_eq!(saved.load(Ordering::SeqCst), 0);
    assert!(dlg.is_open());

    // Allowed with allow_all().
    let allowed_bridge = AgentBridge::with_allow(registry, allow_all());
    let ok = allowed_bridge.act(vec![AgentStep::new("Edit item", "press").with_args(vec![json!("Save changes")])]).await;
    assert!(ok.ok, "unexpected error: {:?}", ok.error);
    assert_eq!(saved.load(Ordering::SeqCst), 1);
    assert!(!dlg.is_open(), "closes_dialog(true) closes dialog");
}

#[tokio::test]
async fn menu_per_item_disabled_confirm_and_dynamic_updates() {
    let registry = Registry::new();
    let last_action = Arc::new(parking_lot::Mutex::new(String::new()));
    let last_clone = Arc::clone(&last_action);

    let menu = Menu::new(
        "row-menu",
        "More for Item A",
        vec![
            MenuActionItem::new("edit", "Edit"),
            MenuActionItem::new("pause", "Pause").disabled(true),
            MenuActionItem::new("delete", "Delete").danger(true).with_policy(AgentPolicy::new().with_confirm("Delete Item A")),
        ],
    )
    .on_action(move |val, _| {
        *last_clone.lock() = val.to_owned();
        Ok(json!({ "action": val }))
    });
    let _h = menu.register(&registry);

    let bridge = AgentBridge::new(registry.clone());

    // Disabled item refused.
    let disabled_res = bridge.act(vec![AgentStep::new("More for Item A", "press").with_args(vec![json!("Pause")])]).await;
    assert!(!disabled_res.ok);

    // Confirm-marked item blocked without allow gate.
    let confirm_res = bridge.act(vec![AgentStep::new("More for Item A", "press").with_args(vec![json!("Delete")])]).await;
    assert!(!confirm_res.ok);

    // Normal item succeeds even when menu starts closed.
    let edit_res = bridge.act(vec![AgentStep::new("More for Item A", "press").with_args(vec![json!("Edit")])]).await;
    assert!(edit_res.ok, "unexpected error: {:?}", edit_res.error);
    assert_eq!(*last_action.lock(), "edit");

    // Dynamic update enables Pause without re-registering.
    menu.set_items(vec![
        MenuActionItem::new("edit", "Edit"),
        MenuActionItem::new("pause", "Pause"),
        MenuActionItem::new("delete", "Delete").danger(true).with_policy(AgentPolicy::new().with_confirm("Delete Item A")),
    ]);
    let pause_res = bridge.act(vec![AgentStep::new("More for Item A", "press").with_args(vec![json!("Pause")])]).await;
    assert!(pause_res.ok, "unexpected error: {:?}", pause_res.error);
    assert_eq!(*last_action.lock(), "pause");

    // Allowed bridge can trigger confirm-marked item.
    let allowed = AgentBridge::with_allow(registry, allow_all());
    let del_res = allowed.act(vec![AgentStep::new("More for Item A", "press").with_args(vec![json!("Delete")])]).await;
    assert!(del_res.ok, "unexpected error: {:?}", del_res.error);
    assert_eq!(*last_action.lock(), "delete");
}

#[tokio::test]
async fn collapsible_and_popover_auto_reveal_descendants_and_respect_hidden_confirm() {
    let registry = Registry::new();

    // Closed collapsible containing a switch child.
    let advanced = Collapsible::new("advanced", "Advanced options", false);
    let adv_handle = advanced.register(&registry);
    let dry_run = Switch::new("dry-run", "Dry run mode", false);
    let _child_handle = dry_run.register_child(&registry, adv_handle.r#ref());

    // Hidden collapsible containing a child — must NEVER auto-reveal!
    let secret_section = Collapsible::new("hidden-section", "Internal flags", false).with_policy(AgentPolicy::new().with_hidden(true));
    let secret_handle = secret_section.register(&registry);
    let secret_toggle = Switch::new("secret-flag", "Secret Flag", false);
    let _secret_child_handle = secret_toggle.register_child(&registry, secret_handle.r#ref());

    // Confirm-gated collapsible containing a child.
    let danger_section = Collapsible::new("danger-section", "Danger zone", false).with_policy(AgentPolicy::new().with_confirm("Open danger zone"));
    let danger_handle = danger_section.register(&registry);
    let danger_toggle = Switch::new("danger-flag", "Reset state", false);
    let _danger_child_handle = danger_toggle.register_child(&registry, danger_handle.r#ref());

    // Popover with a child inside.
    let pop = Popover::new("filters-pop", "Filters").with_title("Filter options");
    let pop_handle = pop.register(&registry);
    let pop_sw = Switch::new("only-active", "Only active", false);
    let _pop_child = pop_sw.register_child(&registry, pop_handle.r#ref());

    let bridge = AgentBridge::new(registry.clone());

    // Snapshot while closed: children inside closed disclosures/popovers are NOT shown.
    let snap = bridge.snapshot();
    assert!(!snap.iter().any(|c| c.label.as_deref() == Some("Dry run mode")));
    assert!(!snap.iter().any(|c| c.label.as_deref() == Some("Secret Flag")));
    assert!(!snap.iter().any(|c| c.label.as_deref() == Some("Only active")));
    assert!(snap.iter().any(|c| c.label.as_deref() == Some("Advanced options")));

    // Hidden disclosure child is refused with Hidden and disclosure stays closed.
    let hidden_res = bridge.act(vec![AgentStep::new("Secret Flag", "toggle")]).await;
    assert!(!hidden_res.ok);
    assert!(!secret_section.is_open());
    assert!(!secret_toggle.checked());

    // Confirm-gated disclosure child is refused without allow gate and stays closed.
    let gated_res = bridge.act(vec![AgentStep::new("Reset state", "toggle")]).await;
    assert!(!gated_res.ok);
    assert!(!danger_section.is_open());
    assert!(!danger_toggle.checked());

    // Normal closed collapsible auto-reveals when agent targets its descendant!
    let res = bridge.act(vec![AgentStep::new("Dry run mode", "setChecked").with_args(vec![json!(true)])]).await;
    assert!(res.ok, "auto-reveal failed: {:?}", res.error);
    assert!(advanced.is_open(), "collapsible must auto-open");
    assert!(dry_run.checked(), "descendant switch must toggle");
    assert!(res.appeared.iter().any(|c| c.label.as_deref() == Some("Dry run mode")));

    // Popover also auto-reveals its child.
    let pop_res = bridge.act(vec![AgentStep::new("Only active", "toggle")]).await;
    assert!(pop_res.ok, "popover auto-reveal failed: {:?}", pop_res.error);
    assert!(pop.is_open());
    assert!(pop_sw.checked());
}

#[tokio::test]
async fn radio_group_toggle_group_meter_progress_toast_and_dynamic_select() {
    let registry = Registry::new();

    // RadioGroup with busy + dynamic options
    let delivery = RadioGroup::new(
        "delivery",
        "Delivery method",
        vec![
            RadioOption::new("ship", "Shipping").with_description("Free 2-day"),
            RadioOption::new("pickup", "Store pickup").disabled(true),
        ],
        Some("ship".to_owned()),
    );
    let _h_radio = delivery.register(&registry);

    // ToggleGroup multi-select + single-select
    let tags = ToggleGroup::new(
        "tags",
        "Stores filter",
        vec![
            ToggleOption::new("alpha", "Alpha").with_count(3),
            ToggleOption::new("beta", "Beta").with_count(1),
            ToggleOption::new("gamma", "Gamma").disabled(true),
        ],
        true,
    );
    let _h_tags = tags.register(&registry);

    // Meter & Progress
    let meter = Meter::new("warmup", "Account readiness", 0.75).with_words("Warming up");
    let _h_meter = meter.register(&registry);

    let progress = Progress::new("sync-progress", "Sync progress", Some(0.4)).with_show_value(true).with_status_text("40% synced");
    let _h_prog = progress.register(&registry);

    // ToastQueue
    let toasts = ToastQueue::new("toasts", "Notifications");
    let _h_toast = toasts.register(&registry);

    // Dynamic Select / Autocomplete / SegmentedControl
    let sel = Select::new("provider", "Provider", vec![OptionItem::new("one", "One")]);
    let _h_sel = sel.register(&registry);
    let ac = Autocomplete::new("search", "Search", vec![OptionItem::new("a", "Alpha")], false);
    let _h_ac = ac.register(&registry);
    let seg = SegmentedControl::new("mode", "Mode", vec![OptionItem::new("a", "A")], Some("a".to_owned()));
    let _h_seg = seg.register(&registry);

    let bridge = AgentBridge::new(registry);

    // Dynamic updates without re-registering:
    delivery.set_items(vec![RadioOption::new("ship", "Shipping"), RadioOption::new("pickup", "Store pickup").with_description("Ready today")]);
    sel.set_options(vec![OptionItem::new("one", "One"), OptionItem::new("two", "Two")]);
    ac.set_options(vec![OptionItem::new("a", "Alpha"), OptionItem::new("b", "Bravo")]);
    seg.set_items(vec![OptionItem::new("a", "A"), OptionItem::new("b", "B")]);
    tags.set_items(vec![ToggleOption::new("alpha", "Alpha"), ToggleOption::new("beta", "Beta"), ToggleOption::new("gamma", "Gamma")]);

    let res = bridge
        .act(vec![
            AgentStep::new("Delivery method", "setValue").with_args(vec![json!("Store pickup")]),
            AgentStep::new("Stores filter", "setValue").with_args(vec![json!(["Alpha", "Gamma"])]),
            AgentStep::new("Stores filter", "toggle").with_args(vec![json!("Alpha")]),
            AgentStep::new("Provider", "setValue").with_args(vec![json!("Two")]),
            AgentStep::new("Search", "setValue").with_args(vec![json!("Bravo")]),
            AgentStep::new("Mode", "setValue").with_args(vec![json!("B")]),
        ])
        .await;
    assert!(res.ok, "dynamic updates act failed: {:?}", res.error);
    assert_eq!(delivery.value().as_deref(), Some("pickup"));
    assert_eq!(tags.values(), vec!["gamma".to_owned()]);
    assert_eq!(sel.value().as_deref(), Some("two"));
    assert_eq!(ac.value().as_deref(), Some("b"));
    assert_eq!(seg.value().as_deref(), Some("b"));

    // Meter & Progress are readable in snapshot and update dynamically.
    meter.set_value(1.0, Some("Ready".to_owned()));
    progress.set_value(Some(1.0));
    let q_meter = bridge.query(Query::kind("meter")).expect("query meter");
    assert_eq!(q_meter.len(), 1);
    assert_eq!(q_meter[0].text.as_deref(), Some(&["Ready".to_owned()][..]));

    let q_prog = bridge.query(Query::kind("progress")).expect("query progress");
    assert_eq!(q_prog.len(), 1);
    assert_eq!(q_prog[0].state.get("value"), Some(&json!(1.0)));

    // ToastQueue appears on push and clears on press "Dismiss".
    assert!(bridge.query(Query::kind("toast")).expect("query toast").is_empty());
    let id = toasts.push(ToastMessage::new("Saved").with_description("Settings updated").with_tone(ToastTone::Success));
    assert_eq!(id, 1);
    let q_toast = bridge.query(Query::kind("toast")).expect("query toast");
    assert_eq!(q_toast.len(), 1);
    assert_eq!(q_toast[0].text.as_deref(), Some(&["Saved: Settings updated".to_owned()][..]));

    let dismiss_res = bridge.act(vec![AgentStep::new("Notifications", "press").with_args(vec![json!("Dismiss")])]).await;
    assert!(dismiss_res.ok, "toast dismiss failed: {:?}", dismiss_res.error);
    assert!(toasts.is_empty());
}
