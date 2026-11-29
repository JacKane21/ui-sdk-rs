use serde_json::json;
use ui_sdk::{
    AgentBridge, AgentStep, Autocomplete, ChangeSource, ConfirmController, ConfirmRequest, NumberInput, OptionItem, OtpInput, REDACTED, Registry, SdkError, SegmentedControl, Select, VirtualList,
    WorkAction, WorkState, allow_all,
};

#[tokio::test]
async fn confirm_controller_queues_and_integrates_with_registry() {
    let registry = Registry::new();
    let confirm = ConfirmController::new("ask");
    let _handle = confirm.register(&registry);
    let bridge = AgentBridge::with_allow(registry, allow_all());

    assert!(confirm.current().is_none());
    assert!(bridge.snapshot().is_empty());

    let rx1 = confirm.ask(ConfirmRequest::new("Delete item?", "Delete").with_description("This cannot be undone.").with_cancel_label("Keep"));
    let rx2 = confirm.ask(ConfirmRequest::new("Clear cache?", "Clear"));

    assert_eq!(confirm.pending_count(), 2);
    assert_eq!(confirm.current().expect("first").title, "Delete item?");

    let snap = bridge.snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].text, Some(vec!["Delete item?".to_owned(), "This cannot be undone.".to_owned()]));
    assert_eq!(snap[0].buttons, Some(vec!["Keep".to_owned(), "Delete".to_owned()]));

    // Agent presses Delete on first dialog -> advances queue to second dialog
    let res = bridge.act(vec![AgentStep::new("dialog", "press").with_args(vec![json!("Delete")])]).await;
    assert!(res.ok, "unexpected error: {:?}", res.error);
    assert!(rx1.await.expect("first accepted"));

    assert_eq!(confirm.pending_count(), 1);
    assert_eq!(confirm.current().expect("second").title, "Clear cache?");

    assert!(confirm.cancel());
    assert!(!rx2.await.expect("second cancelled"));
    assert_eq!(confirm.pending_count(), 0);
    assert!(bridge.snapshot().is_empty());
}

#[tokio::test]
async fn work_action_prevents_double_trigger_and_exposes_pending_and_error() {
    let registry = Registry::new();
    let save = WorkAction::new("save-btn", "Save");
    let _handle = save.register(&registry);
    let bridge = AgentBridge::with_allow(registry, allow_all());

    assert_eq!(save.state(), WorkState::Idle);
    assert!(save.try_start(ChangeSource::Mouse));
    assert!(save.is_pending());
    // Double trigger blocked!
    assert!(!save.try_start(ChangeSource::Mouse));

    let snap_pending = bridge.snapshot();
    assert_eq!(snap_pending[0].pending, Some(true));
    assert_eq!(snap_pending[0].disabled, Some(true));
    assert!(snap_pending[0].actions.is_empty());

    // Agent press refused while pending
    let act_pending = bridge.act(vec![AgentStep::new("Save", "press")]).await;
    assert!(!act_pending.ok);

    // Fail exposes error in snapshot
    save.fail("Network timeout", ChangeSource::Programmatic);
    assert_eq!(save.state(), WorkState::Failed("Network timeout".to_owned()));
    let snap_failed = bridge.snapshot();
    assert_eq!(snap_failed[0].pending, None);
    assert_eq!(snap_failed[0].error.as_deref(), Some("Network timeout"));

    // Async run helper succeeds and clears state back to Idle
    let out = save.run(ChangeSource::Programmatic, || async { Ok::<_, &str>(123usize) }).await.expect("run ok");
    assert_eq!(out, 123);
    assert_eq!(save.state(), WorkState::Idle);
}

#[tokio::test]
async fn otp_input_filters_digits_distributes_paste_navigates_backspace_and_redacts() {
    let registry = Registry::new();
    let otp = OtpInput::new("otp", "Login Code", 6);
    let _handle = otp.register(&registry);
    let bridge = AgentBridge::with_allow(registry, allow_all());

    // Non-digits ignored
    assert!(!otp.input_char('a'));
    assert!(!otp.input_char('-'));
    assert!(otp.input_char('1'));
    assert!(otp.input_char('2'));
    assert_eq!(otp.value(), "12");
    assert_eq!(otp.cursor(), 2);
    assert!(!otp.is_complete());

    // Backspace from empty slot 2 steps back to slot 1 and clears '2'
    assert!(otp.backspace());
    assert_eq!(otp.value(), "1");
    assert_eq!(otp.cursor(), 1);

    // Full-code paste with formatting distributes from slot 0
    let pasted = otp.paste("424-242");
    assert_eq!(pasted, "424242");
    assert!(otp.is_complete());

    // Snapshot & changes are automatically redacted
    assert_eq!(bridge.snapshot()[0].state.get("value"), Some(&json!(REDACTED)));
    let changes = bridge.changes();
    assert!(!changes.is_empty());
    for ch in changes {
        assert_eq!(ch.value, json!(REDACTED));
        assert_eq!(ch.previous, json!(REDACTED));
    }
}

#[tokio::test]
async fn number_input_clamps_steps_and_parses_strings() {
    let registry = Registry::new();
    let qty = NumberInput::new("qty", "Quantity").with_min(1.0).with_max(10.0).with_step(2.0);
    let _handle = qty.register(&registry);
    let bridge = AgentBridge::with_allow(registry, allow_all());

    // Increment from None starts at min (1) + step (2) = 3
    assert_eq!(qty.increment(ChangeSource::Mouse), 3.0);
    assert_eq!(qty.decrement(ChangeSource::Mouse), 1.0);
    // Clamped at min
    assert_eq!(qty.decrement(ChangeSource::Mouse), 1.0);
    // Clamped at max
    assert_eq!(qty.set_value(Some(99.0), ChangeSource::Keyboard).expect("clamped"), Some(10.0));
    // String parsing
    assert_eq!(qty.parse_and_set(" 5 ", ChangeSource::Keyboard).expect("parsed"), Some(5.0));
    assert_eq!(qty.parse_and_set("   ", ChangeSource::Keyboard).expect("cleared"), None);
    assert!(matches!(qty.parse_and_set("abc", ChangeSource::Keyboard), Err(SdkError::InvalidArgument(_))));

    // Agent setValue with string + increment
    let res = bridge
        .act(vec![AgentStep::new("Quantity", "setValue").with_args(vec![json!("6")]), AgentStep::new("Quantity", "increment")])
        .await;
    assert!(res.ok, "unexpected error: {:?}", res.error);
    assert_eq!(qty.value(), Some(8.0));
}

#[tokio::test]
async fn segmented_control_wraps_skipping_disabled_items() {
    let registry = Registry::new();
    let mode = SegmentedControl::new(
        "mode",
        "Delivery",
        vec![OptionItem::new("ship", "Ship"), OptionItem::new("pickup", "Pickup").disabled(true), OptionItem::new("both", "Either")],
        Some("ship".to_owned()),
    );
    let _handle = mode.register(&registry);
    let bridge = AgentBridge::with_allow(registry, allow_all());

    // Next skips disabled "pickup" -> "both"
    assert_eq!(mode.select_next(ChangeSource::Keyboard).as_deref(), Some("both"));
    // Next wraps around to "ship"
    assert_eq!(mode.select_next(ChangeSource::Keyboard).as_deref(), Some("ship"));
    // Previous wraps backwards to "both"
    assert_eq!(mode.select_previous(ChangeSource::Keyboard).as_deref(), Some("both"));
    // Selecting disabled item fails
    assert!(matches!(mode.select("pickup", ChangeSource::Mouse), Err(SdkError::Disabled(_))));

    // Agent cannot select disabled item, can select enabled item by label
    let bad = bridge.act(vec![AgentStep::new("Delivery", "setValue").with_args(vec![json!("Pickup")])]).await;
    assert!(!bad.ok);

    let ok = bridge.act(vec![AgentStep::new("Delivery", "setValue").with_args(vec![json!("Ship")])]).await;
    assert!(ok.ok);
    assert_eq!(mode.value().as_deref(), Some("ship"));
}

#[tokio::test]
async fn select_and_autocomplete_handle_filtering_closed_set_free_text_and_disabled() {
    let registry = Registry::new();
    let options = vec![
        OptionItem::new("nyc", "New York"),
        OptionItem::new("zur", "Zürich"),
        OptionItem::new("off", "Closed Office").disabled(true),
    ];

    let strict = Select::new("office", "Office", options.clone());
    let combo = Autocomplete::new("city", "City", options, true);
    let _h1 = strict.register(&registry);
    let _h2 = combo.register(&registry);
    let bridge = AgentBridge::with_allow(registry, allow_all());

    // Autocomplete diacritic-folded query filtering
    combo.set_query("zurich", ChangeSource::Keyboard);
    let filtered = combo.filtered_options();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].value, "zur");

    // Closed-set Select rejects custom value, accepts known option by folded label
    assert!(matches!(strict.select("Custom Place", ChangeSource::Mouse), Err(SdkError::InvalidArgument(_))));
    strict.set_open(true, ChangeSource::Mouse);
    assert!(strict.is_open());
    assert_eq!(strict.select("zurich", ChangeSource::Mouse).expect("match"), "zur");
    assert!(!strict.is_open());

    // Free-text Autocomplete accepts custom value, still refuses disabled option
    assert!(matches!(combo.select("Closed Office", ChangeSource::Mouse), Err(SdkError::Disabled(_))));
    assert_eq!(combo.select("Austin", ChangeSource::Keyboard).expect("custom ok"), "Austin");

    // Agent setQuery + setValue on Autocomplete
    let res = bridge
        .act(vec![
            AgentStep::new("City", "setQuery").with_args(vec![json!("New")]),
            AgentStep::new("City", "setValue").with_args(vec![json!("New York")]),
        ])
        .await;
    assert!(res.ok, "unexpected error: {:?}", res.error);
    assert_eq!(combo.value().as_deref(), Some("nyc"));
}

#[tokio::test]
async fn virtual_list_computes_visible_range_total_height_and_scrolling() {
    let registry = Registry::new();
    let list = VirtualList::new("orders", "Orders", 40.0, 1_000, 200.0, 3);
    let _handle = list.register(&registry);
    let bridge = AgentBridge::with_allow(registry, allow_all());

    assert_eq!(list.total_height(), 40_000.0);
    // At offset 0, viewport 200 / 40 = 5 rows (0..5), overscan 3 -> 0..8
    assert_eq!(list.visible_range(), 0..8);

    // Scroll to row 50 (offset 2000): rows 50..55 + overscan 3 -> 47..58
    let offset = list.scroll_to_index(50, ChangeSource::Mouse);
    assert_eq!(offset, 2_000.0);
    assert_eq!(list.item_offset(50), 2_000.0);
    assert_eq!(list.visible_range(), 47..58);

    // Scroll past end clamps to max_scroll (40_000 - 200 = 39_800)
    let clamped = list.scroll_to_offset(999_999.0, ChangeSource::Mouse);
    assert_eq!(clamped, 39_800.0);
    assert_eq!(list.visible_range(), 992..1000);

    // Agent scrollToIndex updates range in snapshot
    let res = bridge.act(vec![AgentStep::new("Orders", "scrollToIndex").with_args(vec![json!(10)])]).await;
    assert!(res.ok, "unexpected error: {:?}", res.error);
    assert_eq!(list.visible_range(), 7..18);

    // Empty list yields 0..0
    list.set_item_count(0);
    assert_eq!(list.total_height(), 0.0);
    assert_eq!(list.visible_range(), 0..0);
}

#[tokio::test]
async fn act_waits_for_async_work_action_settlement_success_and_failure() {
    let registry = Registry::new();
    let counter = NumberInput::new("settled-val", "Settled Value").with_value(Some(1.0));
    let _h_counter = counter.register(&registry);

    let counter_for_ok = counter.clone();
    let sync_ok = WorkAction::new("async-sync", "Sync Async");
    let sync_ok_ref = sync_ok.clone();
    let sync_ok = sync_ok.on_start(move |source| {
        let action = sync_ok_ref.clone();
        let target = counter_for_ok.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(35)).await;
            let _ = target.set_value(Some(77.0), source);
            action.succeed(source);
        });
        Ok(json!({ "started": true }))
    });
    let _h_ok = sync_ok.register(&registry);

    let sync_err = WorkAction::new("async-fail", "Fail Async");
    let sync_err_ref = sync_err.clone();
    let sync_err = sync_err.on_start(move |source| {
        let action = sync_err_ref.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(35)).await;
            action.fail("upstream 503", source);
        });
        Ok(json!({ "started": true }))
    });
    let _h_err = sync_err.register(&registry);

    let bridge = AgentBridge::with_allow(registry, allow_all());

    // Async success: act waits for settlement and observes the settled value (77).
    let ok_res = bridge.act(vec![AgentStep::new("Sync Async", "press")]).await;
    assert!(ok_res.ok, "expected settled ok, got {:?}", ok_res.error);
    assert!(!sync_ok.is_pending(), "work action must have settled before act returned");
    assert_eq!(counter.value(), Some(77.0));
    assert!(
        ok_res.values.values().any(|v| v == &json!(77.0) || v == &json!(77)),
        "act().values must reflect post-settlement value: {:?}",
        ok_res.values
    );

    // Async failure: act waits for settlement and surfaces the failure error.
    let err_res = bridge.act(vec![AgentStep::new("Fail Async", "press")]).await;
    assert!(!err_res.ok, "expected settled failure");
    assert!(!sync_err.is_pending(), "failed work action must have settled");
    let err_msg = err_res.error.expect("error").message;
    assert!(err_msg.contains("upstream 503"), "expected async error message, got: {err_msg}");
}
