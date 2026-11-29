use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use ui_sdk::{
    AgentBridge, AgentPolicy, AgentStep, ButtonDescriptor, ChangeSource, ComponentAdapter, ComponentHandle, ComponentKind, ComponentSnapshot, ConfirmController, ConfirmRequest, OptionItem, OtpInput,
    Query, REDACTED, Registry, ScopeHandle, SdkError, SegmentedControl, Select, allow_all, allow_async, allow_sync, deny_all, normalize_confirm,
};

struct TestField {
    id: String,
    label: String,
    row: Option<String>,
    value: Mutex<String>,
    query: Mutex<String>,
    text: Mutex<Vec<String>>,
    error: Mutex<Option<String>>,
    errors: Mutex<Vec<String>>,
    error_text: Mutex<Vec<String>>,
    fail_on_set: Mutex<Option<String>>,
    visible: AtomicBool,
    invoke_count: AtomicUsize,
    policy: Mutex<AgentPolicy>,
    buttons: Mutex<Vec<ButtonDescriptor>>,
    registry: Registry,
    my_ref: Mutex<Option<ui_sdk::ComponentRef>>,
}

impl TestField {
    fn new(registry: &Registry, id: &str, label: &str, policy: AgentPolicy) -> Arc<Self> {
        Arc::new(Self {
            id: id.to_owned(),
            label: label.to_owned(),
            row: None,
            value: Mutex::new(String::new()),
            query: Mutex::new(String::new()),
            text: Mutex::new(Vec::new()),
            error: Mutex::new(None),
            errors: Mutex::new(Vec::new()),
            error_text: Mutex::new(Vec::new()),
            fail_on_set: Mutex::new(None),
            visible: AtomicBool::new(true),
            invoke_count: AtomicUsize::new(0),
            policy: Mutex::new(policy),
            buttons: Mutex::new(Vec::new()),
            registry: registry.clone(),
            my_ref: Mutex::new(None),
        })
    }

    fn set_user_value(&self, next: &str) {
        let prev = std::mem::replace(&mut *self.value.lock(), next.to_owned());
        if let Some(r) = self.my_ref.lock().clone() {
            self.registry
                .report_change(&r, "value", Value::String(next.to_owned()), Value::String(prev), "input", ChangeSource::Keyboard);
        }
    }
}

impl ComponentAdapter for TestField {
    fn inspect(&self) -> ComponentSnapshot {
        let mut state = BTreeMap::new();
        state.insert("value".to_owned(), Value::String(self.value.lock().clone()));
        let q = self.query.lock().clone();
        if !q.is_empty() {
            state.insert("query".to_owned(), Value::String(q));
        }
        let errs = self.errors.lock().clone();
        if !errs.is_empty() {
            state.insert("errors".to_owned(), Value::Array(errs.into_iter().map(Value::String).collect()));
        }

        ComponentSnapshot {
            kind: ComponentKind::TextField,
            id: self.id.clone(),
            label: Some(self.label.clone()),
            row: self.row.clone(),
            state,
            state_keys: vec!["value".to_owned()],
            text: self.text.lock().clone(),
            error: self.error.lock().clone(),
            error_text: self.error_text.lock().clone(),
            buttons: self.buttons.lock().clone(),
            visible: self.visible.load(Ordering::Acquire),
            actions: vec!["setValue".to_owned(), "ping".to_owned()],
            policy: self.policy.lock().clone(),
            ..ComponentSnapshot::default()
        }
    }

    fn invoke(&self, action: &str, args: &[Value], source: ChangeSource) -> Result<Value, SdkError> {
        self.invoke_count.fetch_add(1, Ordering::SeqCst);
        match action {
            "setValue" => {
                if let Some(err_msg) = self.fail_on_set.lock().clone() {
                    return Err(SdkError::ActionFailed(err_msg));
                }
                let next = args.first().and_then(Value::as_str).unwrap_or_default().to_owned();
                let prev = std::mem::replace(&mut *self.value.lock(), next.clone());
                if let Some(r) = self.my_ref.lock().clone() {
                    self.registry.report_change(&r, "value", Value::String(next.clone()), Value::String(prev), "set-value", source);
                }
                Ok(Value::String(next))
            }
            "ping" => Ok(Value::Bool(true)),
            "press" => Ok(Value::String("pressed".to_owned())),
            other => Err(SdkError::UnsupportedAction(other.to_owned())),
        }
    }
}

#[test]
fn confirm_normalization_and_truncation() {
    assert_eq!(normalize_confirm(""), "This needs a person.");
    assert_eq!(normalize_confirm("   \t\n "), "This needs a person.");
    let long = "a".repeat(250);
    let normalized = normalize_confirm(&long);
    assert_eq!(normalized.chars().count(), 200);

    let policy = AgentPolicy::new().with_confirm("   ");
    assert_eq!(policy.confirm.as_deref(), Some("This needs a person."));
}

#[tokio::test]
async fn confirm_blocks_without_gate_and_honors_allow_and_deny() {
    let registry = Registry::new();
    let field = TestField::new(&registry, "buy-price", "Max Price", AgentPolicy::new().with_confirm("Approves automatic purchases."));
    let _handle = registry.register(field.clone());

    // Without allow gate: blocked with "Needs a person: ..."
    let bridge_no_gate = AgentBridge::new(registry.clone());
    let snap = bridge_no_gate.snapshot();
    assert_eq!(snap[0].confirm.as_deref(), Some("Approves automatic purchases."));

    let res = bridge_no_gate.act(vec![AgentStep::new("Max Price", "setValue").with_args(vec![json!("199.99")])]).await;
    assert!(!res.ok);
    let err = res.error.expect("confirm error");
    assert_eq!(err.step, 0);
    assert!(err.message.contains("Needs a person: \"Approves automatic purchases.\""), "unexpected message: {}", err.message);
    assert_eq!(*field.value.lock(), "");

    // With denying allow gate: refused
    let bridge_deny = AgentBridge::with_allow(registry.clone(), deny_all());
    let res = bridge_deny.act(vec![AgentStep::new("Max Price", "setValue").with_args(vec![json!("199.99")])]).await;
    assert!(!res.ok);
    assert!(res.error.expect("denied error").message.contains("The person said no to \"Approves automatic purchases.\""),);
    assert_eq!(*field.value.lock(), "");

    // With allowing gate: receives AgentAction with confirm and executes
    let seen_confirm = Arc::new(Mutex::new(None::<String>));
    let seen_clone = Arc::clone(&seen_confirm);
    let bridge_allow = AgentBridge::with_allow(
        registry.clone(),
        allow_sync(move |action| {
            *seen_clone.lock() = action.confirm;
            true
        }),
    );
    let res = bridge_allow.act(vec![AgentStep::new("Max Price", "setValue").with_args(vec![json!("199.99")])]).await;
    assert!(res.ok, "expected ok, got {:?}", res.error);
    assert_eq!(seen_confirm.lock().as_deref(), Some("Approves automatic purchases."));
    assert_eq!(*field.value.lock(), "199.99");
}

#[tokio::test]
async fn confirm_timeout_cancels_gate_token() {
    let registry = Registry::new();
    let field = TestField::new(&registry, "confirm-timeout", "Auto Buy", AgentPolicy::new().with_confirm("Spend money"));
    let _handle = registry.register(field);

    let observed_token = Arc::new(Mutex::new(None::<tokio_util::sync::CancellationToken>));
    let token_slot = Arc::clone(&observed_token);
    let gate = allow_async(move |_action, token| {
        *token_slot.lock() = Some(token.clone());
        async move {
            token.cancelled().await;
            false
        }
    });

    let bridge = AgentBridge::with_options(registry, Some(gate), Duration::from_millis(40));
    let res = bridge.act(vec![AgentStep::new("Auto Buy", "setValue").with_args(vec![json!("on")])]).await;
    assert!(!res.ok);
    assert!(res.error.expect("timeout error").message.contains("No answer to setValue"));
    let token = observed_token.lock().clone().expect("gate received token");
    assert!(token.is_cancelled());
}

#[tokio::test]
async fn ancestor_confirm_inheritance_via_scope_and_component() {
    let registry = Registry::new();
    let outer_scope = registry.register_scope(None, AgentPolicy::new().with_confirm("Outer spending card"));
    let child_inherits = TestField::new(&registry, "c-inh", "Place Order", AgentPolicy::new());
    let _h1 = registry.register_child(outer_scope.r#ref(), child_inherits.clone());

    let child_overrides = TestField::new(&registry, "c-ovr", "Confirm Total", AgentPolicy::new().with_confirm("Specific button confirm"));
    let _h2 = registry.register_child(outer_scope.r#ref(), child_overrides.clone());

    // Component-to-component inheritance as well
    let grandchild = TestField::new(&registry, "c-gc", "Nested Option", AgentPolicy::new());
    let _h3 = registry.register_child(_h2.r#ref(), grandchild);

    let bridge = AgentBridge::new(registry);
    let snap = bridge.snapshot();
    assert_eq!(snap[0].confirm.as_deref(), Some("Outer spending card"));
    assert_eq!(snap[1].confirm.as_deref(), Some("Specific button confirm"));
    assert_eq!(snap[2].confirm.as_deref(), Some("Specific button confirm"));

    // Acting on inherited child fails without allow gate
    let res = bridge.act(vec![AgentStep::new("Place Order", "setValue").with_args(vec![json!("yes")])]).await;
    assert!(!res.ok);
    assert!(res.error.expect("inherited confirm error").message.contains("Needs a person: \"Outer spending card\""));
}

#[tokio::test]
async fn dialog_per_button_confirm_only_blocks_confirm_button() {
    let registry = Registry::new();
    let confirm = ConfirmController::new("buy-dialog");
    let _handle = confirm.register(&registry);
    let rx = confirm.ask(ConfirmRequest::new("Buy now?", "Buy").with_cancel_label("Cancel").with_confirm_policy("Places a real order."));

    let bridge = AgentBridge::new(registry);
    // Pressing Buy without allow gate fails
    let res_buy = bridge.act(vec![AgentStep::new("dialog", "press").with_args(vec![json!("Buy")])]).await;
    assert!(!res_buy.ok);
    assert!(res_buy.error.expect("confirm error").message.contains("Needs a person: \"Places a real order.\""));

    // Pressing Cancel succeeds without allow gate!
    let res_cancel = bridge.act(vec![AgentStep::new("dialog", "press").with_args(vec![json!("Cancel")])]).await;
    assert!(res_cancel.ok, "unexpected error: {:?}", res_cancel.error);
    assert!(!rx.await.expect("oneshot result"));
}

#[tokio::test]
async fn secret_redacts_across_snapshot_query_act_changes_errors_and_offpage() {
    let registry = Registry::new();
    let secret_scope = registry.register_scope(None, AgentPolicy::new().with_secret(true));
    let field = TestField::new(&registry, "card-cvv", "Card CVV", AgentPolicy::new());
    let handle = registry.register_child(secret_scope.r#ref(), field.clone());
    *field.my_ref.lock() = Some(handle.r#ref().clone());

    let bridge = AgentBridge::with_allow(registry.clone(), allow_all());

    // Empty secret field reads "" (not redacted)
    let snap_empty = bridge.snapshot();
    assert_eq!(snap_empty[0].state.get("value"), Some(&json!("")));

    // User types secret value -> changes() must redact both value and previous
    field.set_user_value("999");
    let user_changes = bridge.changes();
    assert_eq!(user_changes.len(), 1);
    assert_eq!(user_changes[0].value, json!(REDACTED));
    assert_eq!(user_changes[0].previous, json!(REDACTED));

    // Set query, error, errors, error_text -> all redacted in snapshot and query
    *field.query.lock() = "super-secret-query".to_owned();
    *field.error.lock() = Some("invalid cvv 999".to_owned());
    *field.errors.lock() = vec!["bad secret 999".to_owned()];
    *field.error_text.lock() = vec!["secret detail".to_owned()];

    let snap = bridge.snapshot();
    assert_eq!(snap[0].state.get("value"), Some(&json!(REDACTED)));
    assert_eq!(snap[0].state.get("query"), Some(&json!(REDACTED)));
    assert_eq!(snap[0].state.get("errors"), Some(&json!([REDACTED])));
    assert_eq!(snap[0].error.as_deref(), Some(REDACTED));
    assert_eq!(snap[0].text, Some(vec![REDACTED.to_owned()]));

    let queried = bridge.query(Query::text("Card CVV")).expect("query");
    assert_eq!(queried.len(), 1);
    assert_eq!(queried[0].state.get("value"), Some(&json!(REDACTED)));
    assert_eq!(queried[0].error.as_deref(), Some(REDACTED));

    // Clear error so act can fill a new secret value
    *field.error.lock() = None;
    let act_res = bridge
        .act(vec![AgentStep::new("Card CVV", "setValue").with_args(vec![json!("4242")]), AgentStep::new("Card CVV", "ping")])
        .await;
    assert!(act_res.ok, "unexpected error: {:?}", act_res.error);
    // Underlying component actually received the real secret value!
    assert_eq!(*field.value.lock(), "4242");
    // Step result (non-bool) and step changes and values map are ALL redacted
    assert_eq!(act_res.steps[0].result, Some(json!(REDACTED)));
    assert_eq!(act_res.steps[0].changes.as_ref().expect("changes")[0].value, json!(REDACTED));
    // Bool result stays unredacted (omitted on wire when true)
    assert_eq!(act_res.steps[1].result, None);
    for val in act_res.values.values() {
        assert_eq!(val, &json!(REDACTED));
    }

    // Action error on secret field is redacted
    *field.fail_on_set.lock() = Some("leaked secret 4242".to_owned());
    let fail_res = bridge.act(vec![AgentStep::new("Card CVV", "setValue").with_args(vec![json!("0000")])]).await;
    assert!(!fail_res.ok);
    let err_msg = fail_res.error.expect("error").message;
    assert!(!err_msg.contains("4242"), "secret leaked in error: {err_msg}");
    assert!(err_msg.contains(REDACTED), "expected [redacted]: {err_msg}");

    // Dropping a secret component NEVER leaves an offPage entry
    drop(handle);
    assert!(bridge.snapshot().is_empty());

    // OtpInput always enforces secret: true automatically
    let otp = OtpInput::new("otp-1", "Verification Code", 6);
    let _otp_handle = otp.register(&registry);
    let otp_res = bridge.act(vec![AgentStep::new("Verification Code", "setValue").with_args(vec![json!("424242")])]).await;
    assert!(otp_res.ok);
    assert_eq!(otp.value(), "424242");
    assert_eq!(bridge.snapshot()[0].state.get("value"), Some(&json!(REDACTED)));
}

#[tokio::test]
async fn hidden_excluded_from_snapshot_query_changes_and_refused_in_act() {
    let registry = Registry::new();
    let hidden_scope = registry.register_scope(None, AgentPolicy::new().with_hidden(true));

    let secret_admin = TestField::new(&registry, "h1", "Internal Admin Key", AgentPolicy::new());
    let hidden_handle = registry.register_child(hidden_scope.r#ref(), secret_admin.clone());
    let hidden_ref = hidden_handle.r#ref().clone();
    *secret_admin.my_ref.lock() = Some(hidden_ref.clone());

    let visible = TestField::new(&registry, "v1", "Visible Field", AgentPolicy::new());
    *visible.buttons.lock() = vec![
        ButtonDescriptor::new("Public Action"),
        ButtonDescriptor::new("Secret Delete").with_policy(AgentPolicy::new().with_hidden(true)),
    ];
    let _visible_handle = registry.register(visible.clone());

    let bridge = AgentBridge::with_allow(registry.clone(), allow_all());

    // Hidden component excluded from snapshot, and hidden button excluded from visible component's buttons
    let snap = bridge.snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].label.as_deref(), Some("Visible Field"));
    assert_eq!(snap[0].buttons, Some(vec!["Public Action".to_owned()]));

    // Hidden component excluded from query (text, kind, within)
    assert!(bridge.query(Query::text("Internal Admin Key")).expect("query").is_empty());
    let by_kind = bridge.query(Query::kind("text-field")).expect("query");
    assert_eq!(by_kind.len(), 1);
    assert_eq!(by_kind[0].label.as_deref(), Some("Visible Field"));

    let within_err = bridge.query(Query::within("Internal Admin Key")).expect_err("hidden within should fail");
    assert!(matches!(within_err, SdkError::Hidden(_)));

    // Changes from hidden component never appear in subscribe or changes()
    let sub_hits = Arc::new(Mutex::new(0usize));
    let sub_hits_clone = Arc::clone(&sub_hits);
    let _sub = bridge.subscribe(Arc::new(move |_| {
        *sub_hits_clone.lock() += 1;
    }));
    secret_admin.set_user_value("changed");
    assert_eq!(*sub_hits.lock(), 0);
    assert!(bridge.changes().is_empty());

    // Act refuses hidden target by label AND by exact ref
    for target in ["Internal Admin Key", hidden_ref.as_str()] {
        let res = bridge.act(vec![AgentStep::new(target, "setValue").with_args(vec![json!("x")])]).await;
        assert!(!res.ok);
        let msg = res.error.expect("hidden error").message;
        assert_eq!(msg, format!("\"{target}\" isn't available to agents here. Ask the person."));
    }

    // Act refuses hidden button inside visible component
    let btn_res = bridge.act(vec![AgentStep::new("Visible Field", "press").with_args(vec![json!("Secret Delete")])]).await;
    assert!(!btn_res.ok);
    assert_eq!(btn_res.error.expect("hidden button error").message, "\"Secret Delete\" isn't available to agents here. Ask the person.");

    // Dropping hidden component never leaves an offPage entry
    drop(hidden_handle);
    assert_eq!(bridge.snapshot().len(), 1);
}

#[tokio::test]
async fn scope_dropped_before_child_preserves_secret_hidden_and_confirm_without_off_page_leak() {
    // Struct field drop order drops scopes BEFORE their child handles.
    struct BadDropOrder {
        _secret_scope: ScopeHandle,
        _hidden_scope: ScopeHandle,
        _confirm_scope: ScopeHandle,
        _secret_child: ComponentHandle,
        _hidden_child: ComponentHandle,
        _confirm_child: ComponentHandle,
    }

    let registry = Registry::new();
    let bridge = AgentBridge::new(registry.clone());

    let secret_scope = registry.register_scope(None, AgentPolicy::new().with_secret(true));
    let secret_field = TestField::new(&registry, "s-drop", "Secret Card", AgentPolicy::new());
    *secret_field.value.lock() = "4111-SECRET-CARD-9999".to_owned();
    let secret_child = registry.register_child(secret_scope.r#ref(), secret_field.clone());

    let hidden_scope = registry.register_scope(None, AgentPolicy::new().with_hidden(true));
    let hidden_field = TestField::new(&registry, "h-drop", "Hidden Token", AgentPolicy::new());
    *hidden_field.value.lock() = "HIDDEN-INTERNAL-TOKEN".to_owned();
    let hidden_child = registry.register_child(hidden_scope.r#ref(), hidden_field.clone());

    let confirm_scope = registry.register_scope(None, AgentPolicy::new().with_confirm("Confirm spending"));
    let confirm_field = TestField::new(&registry, "c-drop", "Spend Limit", AgentPolicy::new());
    let confirm_child = registry.register_child(confirm_scope.r#ref(), confirm_field.clone());

    // Drop scopes explicitly while children are still live.
    drop(secret_scope);
    drop(hidden_scope);
    drop(confirm_scope);

    // While children remain live, inherited policies must STILL hold.
    let live_snap_json = serde_json::to_string(&bridge.snapshot()).expect("serialize live snapshot");
    assert!(!live_snap_json.contains("4111-SECRET-CARD-9999"), "secret leaked after scope drop: {live_snap_json}");
    assert!(!live_snap_json.contains("HIDDEN-INTERNAL-TOKEN"), "hidden leaked after scope drop: {live_snap_json}");
    assert!(!live_snap_json.contains("Hidden Token"), "hidden label leaked after scope drop: {live_snap_json}");

    let queried = bridge.query(Query::text("Secret Card")).expect("query secret");
    assert_eq!(queried.len(), 1);
    assert_eq!(queried[0].state.get("value"), Some(&json!(REDACTED)));
    assert!(bridge.query(Query::text("Hidden Token")).expect("query hidden").is_empty());

    let confirm_blocked = bridge.act(vec![AgentStep::new("Spend Limit", "setValue").with_args(vec![json!("500")])]).await;
    assert!(!confirm_blocked.ok);
    assert!(confirm_blocked.error.expect("confirm error").message.contains("Needs a person: \"Confirm spending\""));
    let act_values_json = serde_json::to_string(&confirm_blocked.values).expect("serialize values");
    assert!(!act_values_json.contains("4111-SECRET-CARD-9999"));
    assert!(!act_values_json.contains("HIDDEN-INTERNAL-TOKEN"));

    // Now drop children -> neither secret nor hidden may appear in off_page.
    drop(secret_child);
    drop(hidden_child);
    drop(confirm_child);

    let after_drop_snap = serde_json::to_string(&bridge.snapshot()).expect("serialize after drop");
    assert!(!after_drop_snap.contains("4111-SECRET-CARD-9999"), "secret leaked into off_page: {after_drop_snap}");
    assert!(!after_drop_snap.contains("HIDDEN-INTERNAL-TOKEN"), "hidden leaked into off_page: {after_drop_snap}");
    assert!(!after_drop_snap.contains("Secret Card"), "secret component entered off_page: {after_drop_snap}");
    assert!(!after_drop_snap.contains("Hidden Token"), "hidden component entered off_page: {after_drop_snap}");

    // Also verify struct-field drop order directly.
    {
        let s_scope = registry.register_scope(None, AgentPolicy::new().with_secret(true));
        let h_scope = registry.register_scope(None, AgentPolicy::new().with_hidden(true));
        let c_scope = registry.register_scope(None, AgentPolicy::new().with_confirm("Struct confirm"));
        let s_field = TestField::new(&registry, "struct-s", "Struct Secret", AgentPolicy::new());
        *s_field.value.lock() = "STRUCT-SECRET-VAL".to_owned();
        let h_field = TestField::new(&registry, "struct-h", "Struct Hidden", AgentPolicy::new());
        *h_field.value.lock() = "STRUCT-HIDDEN-VAL".to_owned();
        let c_field = TestField::new(&registry, "struct-c", "Struct Confirm", AgentPolicy::new());
        let s_handle = registry.register_child(s_scope.r#ref(), s_field);
        let h_handle = registry.register_child(h_scope.r#ref(), h_field);
        let c_handle = registry.register_child(c_scope.r#ref(), c_field);
        let _holder = BadDropOrder {
            _secret_scope: s_scope,
            _hidden_scope: h_scope,
            _confirm_scope: c_scope,
            _secret_child: s_handle,
            _hidden_child: h_handle,
            _confirm_child: c_handle,
        };
    }

    let final_snap_json = serde_json::to_string(&bridge.snapshot()).expect("serialize final snapshot");
    assert!(!final_snap_json.contains("STRUCT-SECRET-VAL"), "struct secret leaked: {final_snap_json}");
    assert!(!final_snap_json.contains("STRUCT-HIDDEN-VAL"), "struct hidden leaked: {final_snap_json}");
    assert!(!final_snap_json.contains("Struct Secret"));
    assert!(!final_snap_json.contains("Struct Hidden"));

    let empty_act = bridge.act(Vec::new()).await;
    let empty_values_json = serde_json::to_string(&empty_act.values).expect("serialize act values");
    assert!(!empty_values_json.contains("STRUCT-SECRET-VAL"));
    assert!(!empty_values_json.contains("STRUCT-HIDDEN-VAL"));
}

#[tokio::test]
async fn secret_closed_set_validation_errors_redact_item_labels_and_values() {
    let registry = Registry::new();
    let secret_scope = registry.register_scope(None, AgentPolicy::new().with_secret(true));

    let options = vec![
        OptionItem::new("secret-val-alpha", "TopSecretAlpha"),
        OptionItem::new("secret-val-dup-1", "DupSecretLabel"),
        OptionItem::new("secret-val-dup-2", "DupSecretLabel"),
        OptionItem::new("secret-val-off", "DisabledSecretOption").disabled(true),
    ];

    let secret_select = Select::new("sec-select", "Secret Account", options.clone());
    let _h_select = secret_select.register_child(&registry, secret_scope.r#ref());

    let secret_seg = SegmentedControl::new("sec-seg", "Secret Vault", options, None);
    let _h_seg = secret_seg.register_child(&registry, secret_scope.r#ref());

    let bridge = AgentBridge::with_allow(registry, allow_all());
    let forbidden_needles = [
        "TopSecretAlpha",
        "DupSecretLabel",
        "DisabledSecretOption",
        "secret-val-alpha",
        "secret-val-dup-1",
        "secret-val-dup-2",
        "secret-val-off",
    ];

    for target in ["Secret Account", "Secret Vault"] {
        // Bogus option error must not print option list
        let bogus = bridge.act(vec![AgentStep::new(target, "setValue").with_args(vec![json!("NonExistent")])]).await;
        assert!(!bogus.ok);
        let bogus_msg = bogus.error.expect("bogus error").message;
        assert!(bogus_msg.contains(REDACTED), "expected redacted bogus msg: {bogus_msg}");
        for needle in forbidden_needles {
            assert!(!bogus_msg.contains(needle), "secret leaked in bogus error ({target}): {bogus_msg}");
        }

        // Ambiguous option error must not print values or label
        let ambig = bridge.act(vec![AgentStep::new(target, "setValue").with_args(vec![json!("DupSecretLabel")])]).await;
        assert!(!ambig.ok);
        let ambig_msg = ambig.error.expect("ambiguous error").message;
        assert!(ambig_msg.contains(REDACTED), "expected redacted ambiguous msg: {ambig_msg}");
        for needle in forbidden_needles {
            assert!(!ambig_msg.contains(needle), "secret leaked in ambiguous error ({target}): {ambig_msg}");
        }

        // Disabled option error must not print label or value
        let disabled = bridge.act(vec![AgentStep::new(target, "setValue").with_args(vec![json!("DisabledSecretOption")])]).await;
        assert!(!disabled.ok);
        let disabled_msg = disabled.error.expect("disabled error").message;
        assert!(disabled_msg.contains(REDACTED), "expected redacted disabled msg: {disabled_msg}");
        for needle in forbidden_needles {
            assert!(!disabled_msg.contains(needle), "secret leaked in disabled error ({target}): {disabled_msg}");
        }
    }
}

#[tokio::test]
async fn secret_component_text_is_redacted_in_snapshot_query_and_act_appeared() {
    let registry = Registry::new();

    let secret_comp = TestField::new(&registry, "sec-text", "Secret Note", AgentPolicy::new().with_secret(true));
    *secret_comp.text.lock() = vec!["SSN 123-45-6789".to_owned(), "   ".to_owned(), "Backup code ZYXW".to_owned()];
    let _h_sec = registry.register(secret_comp);

    // Component initially hidden from view (`visible = false`), revealed by a trigger button to test `act().appeared`.
    let revealed_secret = TestField::new(&registry, "sec-appeared", "Appeared Secret", AgentPolicy::new().with_secret(true));
    *revealed_secret.text.lock() = vec!["Appeared Secret Key 987654".to_owned()];
    revealed_secret.visible.store(false, Ordering::Release);
    let _h_revealed = registry.register(revealed_secret.clone());

    struct RevealTrigger {
        target: Arc<TestField>,
    }
    impl ComponentAdapter for RevealTrigger {
        fn inspect(&self) -> ComponentSnapshot {
            ComponentSnapshot {
                kind: ComponentKind::Button,
                id: "reveal-btn".to_owned(),
                label: Some("Reveal".to_owned()),
                is_own_button: true,
                actions: vec!["press".to_owned()],
                ..ComponentSnapshot::default()
            }
        }
        fn invoke(&self, _action: &str, _args: &[Value], _source: ChangeSource) -> Result<Value, SdkError> {
            self.target.visible.store(true, Ordering::Release);
            Ok(Value::Bool(true))
        }
    }
    let _h_trigger = registry.register(Arc::new(RevealTrigger { target: revealed_secret }));

    let bridge = AgentBridge::with_allow(registry, allow_all());

    // 1. snapshot() redacts `snap.text`
    let snap = bridge.snapshot();
    let snap_json = serde_json::to_string(&snap).expect("serialize snap");
    assert!(!snap_json.contains("SSN 123-45-6789"), "snap.text leaked in snapshot: {snap_json}");
    assert!(!snap_json.contains("Backup code ZYXW"), "snap.text leaked in snapshot: {snap_json}");
    let sec_entry = snap.iter().find(|c| c.label.as_deref() == Some("Secret Note")).expect("secret entry");
    assert_eq!(sec_entry.text, Some(vec![REDACTED.to_owned(), REDACTED.to_owned()]));

    // 2. query() redacts `snap.text`
    let queried = bridge.query(Query::text("Secret Note")).expect("query");
    assert_eq!(queried.len(), 1);
    assert_eq!(queried[0].text, Some(vec![REDACTED.to_owned(), REDACTED.to_owned()]));

    // 3. act().appeared redacts `snap.text`
    let act_res = bridge.act(vec![AgentStep::new("Reveal", "press")]).await;
    assert!(act_res.ok, "unexpected error: {:?}", act_res.error);
    let act_json = serde_json::to_string(&act_res).expect("serialize act");
    assert!(!act_json.contains("Appeared Secret Key 987654"), "snap.text leaked in act().appeared: {act_json}");
    let appeared = act_res.appeared.iter().find(|c| c.label.as_deref() == Some("Appeared Secret")).expect("appeared secret");
    assert_eq!(appeared.text, Some(vec![REDACTED.to_owned()]));
}

#[tokio::test]
async fn post_allow_unregistered_invisible_or_strengthened_confirm_fails_without_invoking() {
    // Case A: component unregistered while `allow` awaits
    {
        let registry = Registry::new();
        let field = TestField::new(&registry, "unreg", "Target Field", AgentPolicy::new());
        let handle = registry.register(field.clone());

        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel::<()>();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<bool>();
        let entered_slot = Arc::new(Mutex::new(Some(entered_tx)));
        let release_slot = Arc::new(Mutex::new(Some(release_rx)));

        let gate = allow_async(move |_action, _cancel| {
            let tx = entered_slot.lock().take();
            let rx = release_slot.lock().take();
            async move {
                if let Some(tx) = tx {
                    let _ = tx.send(());
                }
                match rx {
                    Some(rx) => rx.await.unwrap_or(false),
                    None => false,
                }
            }
        });

        let bridge = AgentBridge::with_allow(registry, gate);
        let act_task = tokio::spawn(async move { bridge.act(vec![AgentStep::new("Target Field", "setValue").with_args(vec![json!("mutated")])]).await });

        entered_rx.await.expect("gate entered");
        drop(handle);
        release_tx.send(true).expect("release allow");

        let res = act_task.await.expect("join act");
        assert!(!res.ok, "expected failure when unregistered during allow");
        assert_eq!(field.invoke_count.load(Ordering::SeqCst), 0, "must not invoke unregistered component");
    }

    // Case B: component becomes invisible (`visible = false`) while `allow` awaits
    {
        let registry = Registry::new();
        let field = TestField::new(&registry, "invis", "Visible Field", AgentPolicy::new());
        let _handle = registry.register(field.clone());

        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel::<()>();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<bool>();
        let entered_slot = Arc::new(Mutex::new(Some(entered_tx)));
        let release_slot = Arc::new(Mutex::new(Some(release_rx)));

        let gate = allow_async(move |_action, _cancel| {
            let tx = entered_slot.lock().take();
            let rx = release_slot.lock().take();
            async move {
                if let Some(tx) = tx {
                    let _ = tx.send(());
                }
                match rx {
                    Some(rx) => rx.await.unwrap_or(false),
                    None => false,
                }
            }
        });

        let bridge = AgentBridge::with_allow(registry, gate);
        let act_task = tokio::spawn(async move { bridge.act(vec![AgentStep::new("Visible Field", "setValue").with_args(vec![json!("mutated")])]).await });

        entered_rx.await.expect("gate entered");
        field.visible.store(false, Ordering::Release);
        release_tx.send(true).expect("release allow");

        let res = act_task.await.expect("join act");
        assert!(!res.ok, "expected failure when hidden/invisible during allow");
        assert_eq!(field.invoke_count.load(Ordering::SeqCst), 0, "must not invoke invisible component");
    }

    // Case C: `confirm` policy strengthens while `allow` awaits
    {
        let registry = Registry::new();
        let field = TestField::new(&registry, "upgrade-confirm", "Action Field", AgentPolicy::new());
        let _handle = registry.register(field.clone());

        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel::<()>();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<bool>();
        let entered_slot = Arc::new(Mutex::new(Some(entered_tx)));
        let release_slot = Arc::new(Mutex::new(Some(release_rx)));

        let gate = allow_async(move |_action, _cancel| {
            let tx = entered_slot.lock().take();
            let rx = release_slot.lock().take();
            async move {
                if let Some(tx) = tx {
                    let _ = tx.send(());
                }
                match rx {
                    Some(rx) => rx.await.unwrap_or(false),
                    None => false,
                }
            }
        });

        let bridge = AgentBridge::with_allow(registry, gate);
        let act_task = tokio::spawn(async move { bridge.act(vec![AgentStep::new("Action Field", "setValue").with_args(vec![json!("go")])]).await });

        entered_rx.await.expect("gate entered");
        *field.policy.lock() = AgentPolicy::new().with_confirm("Spend $500");
        release_tx.send(true).expect("release allow");

        let res = act_task.await.expect("join act");
        assert!(!res.ok, "expected failure when confirm policy strengthened during allow");
        assert_eq!(field.invoke_count.load(Ordering::SeqCst), 0, "must not invoke after confirm strengthened");
    }
}

#[tokio::test]
async fn confirm_controller_queue_swap_during_allow_does_not_approve_second_request() {
    let registry = Registry::new();
    let confirm = ConfirmController::new("swap-confirm");
    let _handle = confirm.register(&registry);

    let rx1 = confirm.ask(ConfirmRequest::new("Benign prompt", "Confirm"));
    let mut rx2 = confirm.ask(ConfirmRequest::new("Spend $1000?", "Confirm").with_confirm_policy("Places a real $1000 order."));

    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<bool>();
    let entered_slot = Arc::new(Mutex::new(Some(entered_tx)));
    let release_slot = Arc::new(Mutex::new(Some(release_rx)));

    let gate = allow_async(move |action, _cancel| {
        assert_eq!(action.confirm, None, "allow gate was asked for non-confirm Request 1");
        let tx = entered_slot.lock().take();
        let rx = release_slot.lock().take();
        async move {
            if let Some(tx) = tx {
                let _ = tx.send(());
            }
            match rx {
                Some(rx) => rx.await.unwrap_or(false),
                None => false,
            }
        }
    });

    let bridge = AgentBridge::with_allow(registry, gate);
    let act_task = tokio::spawn(async move { bridge.act(vec![AgentStep::new("dialog", "press").with_args(vec![json!("Confirm")])]).await });

    entered_rx.await.expect("gate entered for Request 1");
    // Swap queue front from Request 1 (no confirm) to Request 2 (confirm-gated) while allow awaits!
    assert!(confirm.cancel());
    assert!(!rx1.await.expect("rx1 cancelled"));
    assert_eq!(confirm.current().expect("Request 2 active").title, "Spend $1000?");

    release_tx.send(true).expect("release allow");
    let res = act_task.await.expect("join act");

    assert!(!res.ok, "queue swap must fail instead of approving Request 2");
    assert!(matches!(rx2.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Empty)), "Request 2 must remain unapproved");
    assert_eq!(confirm.current().expect("Request 2 still active").title, "Spend $1000?");
}

#[tokio::test]
async fn dropping_act_future_while_allow_pending_cancels_token() {
    let registry = Registry::new();
    let field = TestField::new(&registry, "drop-cancel", "Spend Button", AgentPolicy::new().with_confirm("Spend $99"));
    let _handle = registry.register(field);

    let (token_tx, token_rx) = tokio::sync::oneshot::channel::<tokio_util::sync::CancellationToken>();
    let tx_slot = Arc::new(Mutex::new(Some(token_tx)));
    let gate = allow_async(move |_action, cancel| {
        if let Some(tx) = tx_slot.lock().take() {
            let _ = tx.send(cancel);
        }
        std::future::pending::<bool>()
    });

    let bridge = AgentBridge::with_allow(registry, gate);
    let token = {
        let act_fut = bridge.act(vec![AgentStep::new("Spend Button", "setValue").with_args(vec![json!("go")])]);
        tokio::pin!(act_fut);
        tokio::select! {
            _ = &mut act_fut => panic!("act unexpectedly completed while allow pended"),
            tok = token_rx => tok.expect("received cancel token"),
        }
        // `act_fut` is dropped right here at block exit!
    };

    assert!(token.is_cancelled(), "dropping act future must immediately cancel allow token");
}
