use std::collections::HashSet;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use rune::{Cx, El, TextEdit, col, row, text};
use rune_kit::{ButtonVariant, Kit, root};
use serde_json::json;
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;
use ui_sdk::{
    AgentBridge, AgentPolicy, AgentServer, AgentServerConfig, AgentStep, Autocomplete, ChangeSource, Collapsible, ConfirmController, ConfirmRequest, Dialog, DialogButton, Menu, MenuActionItem, Meter,
    NumberInput, OptionItem, Orientation, OtpInput, Popover, Progress, Query, REDACTED, RadioGroup, RadioOption, Registry, SegmentedControl, Select, Switch, TabItem, Tabs, ToastMessage, ToastQueue,
    ToggleGroup, ToggleOption, VirtualList, WorkAction, allow_all,
};
use ui_sdk_rune::{
    ButtonModel, CaptureOptions, CheckboxModel, DialogOptions, MenuOptions, OffscreenCapturer, PasswordFieldModel, RuneAgentBridge, RuneBridgeError, SegmentedOptions, TextFieldModel,
    TextInputOptions, ToggleChipsLook, UiThreadDispatcher, autocomplete, button, button_with_text, checkbox, collapsible, confirm_dialog, dialog, dialog_with_options, field, menu, menu_with_options,
    meter, number_input, otp_input, password_input, password_input_with_options, popover, progress, radio_group, render_view_png, scroll_area, segmented_control, segmented_control_with_options,
    select, separator, switch, tabs, text_input, text_input_with_options, toast_region, toggle_chips, tooltip, virtual_list, work_button, work_button_with_text,
};

#[derive(Clone)]
struct HarnessState {
    theme: SegmentedControl,
    tabs_model: Tabs,
    item: TextFieldModel,
    item_edit: TextEdit,
    password: PasswordFieldModel,
    password_edit: TextEdit,
    otp: OtpInput,
    price: NumberInput,
    store: Select,
    ac: Autocomplete,
    ac_edit: TextEdit,
    auto_buy: CheckboxModel,
    alerts_sw: Switch,
    delivery: RadioGroup,
    chips: ToggleGroup,
    disc: Collapsible,
    disc_child: Switch,
    more_menu: Menu,
    info_pop: Popover,
    notes_dlg: Dialog,
    readiness: Meter,
    sync_prog: Progress,
    toasts: ToastQueue,
    stock: WorkAction,
    buy_btn: ButtonModel,
    confirm: ConfirmController,
    feed: VirtualList,
}

fn harness_view(state: &HarnessState, _cx: &mut Cx<HarnessState>) -> El {
    let dark = state.theme.value().as_deref() != Some("light");
    let kit = Kit::neutral(dark);
    let mut overlays = Vec::new();

    let pop_trigger = rune_kit::Button::new("Details").variant(ButtonVariant::Outline).build(&kit);
    let inner_body = col()
        .w_full()
        .gap(8.0)
        .child(text("ui-sdk-rune Integration View").font(kit.ty.body_medium).color(kit.c.text_base))
        .child(segmented_control::<HarnessState>(&state.theme, &kit))
        .child(tabs::<HarnessState>(&state.tabs_model, &kit, |active, k| {
            col()
                .w_full()
                .gap(8.0)
                .child(text(format!("Active tab: {active}")).font(k.ty.small).color(k.c.text_muted))
                .child(text_input(&state.item, &state.item_edit, k, |s: &mut HarnessState| &mut s.item_edit))
                .child(password_input(&state.password, &state.password_edit, k, |s: &mut HarnessState| &mut s.password_edit))
                .child(otp_input::<HarnessState>(&state.otp, k))
                .child(number_input::<HarnessState>(&state.price, k))
                .child(select::<HarnessState>(&state.store, k, &mut overlays))
                .child(autocomplete(&state.ac, &state.ac_edit, k, &mut overlays, |s: &mut HarnessState| &mut s.ac_edit))
                .child(checkbox::<HarnessState>(&state.auto_buy, k))
                .child(switch::<HarnessState>(&state.alerts_sw, k))
                .child(radio_group::<HarnessState>(&state.delivery, k))
                .child(toggle_chips::<HarnessState>(&state.chips, k, ToggleChipsLook::Pills))
                .child(separator(Some("or"), false, k))
                .child(meter(&state.readiness, k))
                .child(progress(&state.sync_prog, k))
                .child(field("Custom field", Some("Helper note"), None, text("Readout").font(k.ty.ui).color(k.c.text_base), k))
                .child(collapsible::<HarnessState>(&state.disc, k, |ik| switch::<HarnessState>(&state.disc_child, ik)))
                .child(
                    row()
                        .gap(8.0)
                        .child(work_button::<HarnessState>(&state.stock, k, ButtonVariant::Neutral, |_, _| {}))
                        .child(tooltip(
                            "buy-tip",
                            "Confirm gated",
                            button::<HarnessState>(&state.buy_btn, k, ButtonVariant::Contrast),
                            false,
                            k,
                            &mut overlays,
                        ))
                        .child(menu::<HarnessState>(&state.more_menu, k, &mut overlays, None))
                        .child(popover::<HarnessState>(&state.info_pop, k, &mut overlays, pop_trigger, |pk| {
                            text("Popover body").font(pk.ty.small).color(pk.c.text_muted)
                        })),
                )
                .child(virtual_list::<HarnessState>(&state.feed, k, 24.0, |idx, vk| {
                    row().px(8.0).center_y().child(text(format!("Row #{idx}")).font(vk.ty.small).color(vk.c.text_base))
                }))
        }));

    let body = col().w_full().h_full().fill(kit.c.page).padding(16.0).child(scroll_area("main-scroll", "Main content", inner_body));

    dialog::<HarnessState>(&state.notes_dlg, &kit, &mut overlays, |k| text("Dialog content").font(k.ty.ui).color(k.c.text_muted));
    confirm_dialog::<HarnessState>(&state.confirm, &kit, &mut overlays);
    toast_region::<HarnessState>(&state.toasts, &kit, &mut overlays);
    root(body, overlays)
}

fn build_harness(registry: &Registry) -> (HarnessState, Vec<ui_sdk::ComponentHandle>) {
    let theme = SegmentedControl::new("theme", "Theme", vec![OptionItem::new("light", "Light"), OptionItem::new("dark", "Dark")], Some("dark".to_owned()));
    let tabs_model = Tabs::new(
        "tabs",
        "View tabs",
        vec![TabItem::new("main", "Main"), TabItem::new("logs", "Logs").disabled(true), TabItem::new("extra", "Extra")],
        Some("main".to_owned()),
    )
    .with_orientation(Orientation::Horizontal);
    let item = TextFieldModel::new("item", "Item name").with_value("Monitor");
    let password = PasswordFieldModel::new("password", "Account password");
    let otp = OtpInput::new("otp", "Verification code", 6);
    let price = NumberInput::new("price", "Target budget").with_min(1.0).with_max(1000.0).with_step(10.0).with_value(Some(399.0));
    let store = Select::new(
        "store",
        "Provider picker",
        vec![OptionItem::new("alpha", "Alpha"), OptionItem::new("beta", "Beta"), OptionItem::new("gamma", "Gamma")],
    )
    .with_value(Some("alpha".to_owned()));
    let ac = Autocomplete::new("category", "Category", vec![OptionItem::new("display", "Display"), OptionItem::new("audio", "Audio")], false);
    let auto_buy = CheckboxModel::new("auto-sync", "Auto-sync enabled", false);
    let alerts_sw = Switch::new("alerts", "Live alerts", false);
    let delivery = RadioGroup::new(
        "delivery",
        "Delivery option",
        vec![
            RadioOption::new("ship", "Shipping").with_description("2 days"),
            RadioOption::new("pickup", "Pickup").with_description("Same day"),
        ],
        Some("ship".to_owned()),
    );
    let chips = ToggleGroup::new(
        "chips",
        "Filters",
        vec![ToggleOption::new("new", "New").with_hint("strict"), ToggleOption::new("sale", "On sale")],
        true,
    );
    let disc = Collapsible::new("advanced", "Advanced settings", false);
    let disc_child = Switch::new("verbose", "Verbose trace", false);
    let more_menu = Menu::new(
        "more",
        "More actions",
        vec![
            MenuActionItem::new("refresh", "Refresh"),
            MenuActionItem::new("purge", "Purge cache")
                .danger(true)
                .with_policy(AgentPolicy::new().with_confirm("Purge local cache")),
        ],
    );
    let info_pop = Popover::new("info", "Info popover").with_title("Details");
    let notes_dlg = Dialog::new("notes", "Edit notes")
        .with_description("Workspace notes")
        .with_button(DialogButton::new("Close").closes_dialog(true))
        .with_button(DialogButton::new("Save").primary(true).closes_dialog(true));
    let readiness = Meter::new("readiness", "Readiness", 0.6).with_words("Warming up");
    let sync_prog = Progress::new("sync", "Sync progress", Some(0.5)).with_show_value(true);
    let toasts = ToastQueue::new("toasts", "Notifications");
    let stock = WorkAction::new("run-check", "Run check").on_press(|_| Ok(json!("healthy")));
    let confirm = ConfirmController::new("confirm").with_label("Confirm action");
    let confirm_clone = confirm.clone();
    let buy_btn = ButtonModel::new("submit-action", "Submit test action")
        .with_policy(AgentPolicy::new().with_confirm("Confirm test action"))
        .on_press(move |_| {
            let _rx = confirm_clone.ask(ConfirmRequest::new("Confirm test action", "Confirm").with_description("Proceed?"));
            Ok(json!(true))
        });
    let feed = VirtualList::new("feed", "Activity items", 24.0, 200, 120.0, 2);

    let disc_handle = disc.register(registry);
    let disc_child_handle = disc_child.register_child(registry, disc_handle.r#ref());

    let handles = vec![
        theme.register(registry),
        tabs_model.register(registry),
        item.register(registry),
        password.register(registry),
        otp.register(registry),
        price.register(registry),
        store.register(registry),
        ac.register(registry),
        auto_buy.register(registry),
        alerts_sw.register(registry),
        delivery.register(registry),
        chips.register(registry),
        disc_handle,
        disc_child_handle,
        more_menu.register(registry),
        info_pop.register(registry),
        notes_dlg.register(registry),
        readiness.register(registry),
        sync_prog.register(registry),
        toasts.register(registry),
        stock.register(registry),
        buy_btn.register(registry),
        confirm.register(registry),
        feed.register(registry),
    ];

    let state = HarnessState {
        theme,
        tabs_model,
        item_edit: TextEdit::new(item.value()),
        item,
        password_edit: TextEdit::new(""),
        password,
        otp,
        price,
        store,
        ac_edit: TextEdit::new(""),
        ac,
        auto_buy,
        alerts_sw,
        delivery,
        chips,
        disc,
        disc_child,
        more_menu,
        info_pop,
        notes_dlg,
        readiness,
        sync_prog,
        toasts,
        stock,
        buy_btn,
        confirm,
        feed,
    };

    (state, handles)
}

fn decode_png_and_assert_non_blank(png_bytes: &[u8], expected_w: u32, expected_h: u32) {
    assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "PNG signature missing");
    let decoder = png::Decoder::new(Cursor::new(png_bytes));
    let mut reader = decoder.read_info().expect("valid PNG header");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("PNG buffer size")];
    let info = reader.next_frame(&mut buf).expect("decode PNG frame");
    assert_eq!(info.width, expected_w);
    assert_eq!(info.height, expected_h);
    assert_eq!(info.color_type, png::ColorType::Rgba);

    let pixels = &buf[..info.buffer_size()];
    let mut unique_colors: HashSet<[u8; 4]> = HashSet::new();
    for &chunk in pixels.as_chunks::<4>().0 {
        unique_colors.insert(chunk);
        if unique_colors.len() >= 8 {
            break;
        }
    }
    assert!(
        unique_colors.len() >= 8,
        "expected rich non-blank rendered UI PNG with >= 8 distinct colors, got {}",
        unique_colors.len()
    );
}

#[test]
fn offscreen_png_capture_produces_non_blank_png_with_all_widgets() {
    let registry = Registry::new();
    let (state, _handles) = build_harness(&registry);
    state.toasts.push(ToastMessage::new("Ready").with_description("Loaded workspace"));

    let png_dark = render_view_png(state.clone(), harness_view, CaptureOptions::new(640, 480).with_dark(true)).expect("render dark PNG");
    decode_png_and_assert_non_blank(&png_dark, 640, 480);

    // Also render with dialog open, popover open, busy radio row, and light theme.
    let _ = state.theme.select("light", ChangeSource::Mouse);
    state.notes_dlg.open(ChangeSource::Mouse);
    state.delivery.set_busy(Some("pickup".to_owned()));
    let mut capturer = OffscreenCapturer::new().expect("capturer");
    let png_light = capturer.capture_view(state, harness_view, CaptureOptions::new(640, 480).with_dark(false)).expect("render light PNG");
    decode_png_and_assert_non_blank(&png_light, 640, 480);
    assert_ne!(png_dark, png_light, "light and dark renders should differ");
}

#[tokio::test]
async fn widget_bridge_sync_redaction_hidden_confirm_and_new_widgets() {
    let registry = Registry::new();
    let (mut state, mut handles) = build_harness(&registry);
    let hidden_btn = ButtonModel::new("secret-debug", "Hidden Debug Reset").with_policy(AgentPolicy::new().with_hidden(true));
    handles.push(hidden_btn.register(&registry));

    // Default bridge without allow gate: confirm actions must be blocked.
    let bridge = AgentBridge::new(registry.clone());
    let snap = bridge.snapshot();
    assert!(!snap.iter().any(|c| c.label.as_deref() == Some("Hidden Debug Reset")), "hidden control must be absent from snapshot");
    assert!(
        !snap.iter().any(|c| c.label.as_deref() == Some("Verbose trace")),
        "closed collapsible child must be absent from snapshot"
    );
    assert!(snap.iter().any(|c| c.label.as_deref() == Some("Item name")));
    assert!(snap.iter().any(|c| c.label.as_deref() == Some("Account password")));
    assert!(snap.iter().any(|c| c.label.as_deref() == Some("Live alerts")));

    // Hidden control refused in act and absent from query.
    let query_hidden = bridge.query(Query::text("Hidden Debug")).expect("query");
    assert!(query_hidden.is_empty());
    let act_hidden = bridge.act(vec![AgentStep::new("Hidden Debug Reset", "press")]).await;
    assert!(!act_hidden.ok);

    // Confirm-gated button and confirm-gated menu item blocked without allow gate.
    let act_blocked = bridge.act(vec![AgentStep::new("Submit test action", "press")]).await;
    assert!(!act_blocked.ok);
    assert!(
        act_blocked.error.as_ref().is_some_and(|e| e.message.contains("Needs a person")),
        "expected Needs a person, got {:?}",
        act_blocked.error
    );
    let menu_blocked = bridge.act(vec![AgentStep::new("More actions", "press").with_args(vec![json!("Purge cache")])]).await;
    assert!(!menu_blocked.ok);

    // Agent mutations across original and new widgets + auto-reveal + secret redaction.
    let res = bridge
        .act(vec![
            AgentStep::new("Item name", "setValue").with_args(vec![json!("Reference Display")]),
            AgentStep::new("Account password", "setValue").with_args(vec![json!("hunter2-secret")]),
            AgentStep::new("Verification code", "setValue").with_args(vec![json!("424242")]),
            AgentStep::new("Target budget", "increment"),
            AgentStep::new("Provider picker", "setValue").with_args(vec![json!("Beta")]),
            AgentStep::new("Auto-sync enabled", "toggle"),
            AgentStep::new("Live alerts", "setChecked").with_args(vec![json!(true)]),
            AgentStep::new("View tabs", "select").with_args(vec![json!("Extra")]),
            AgentStep::new("Delivery option", "setValue").with_args(vec![json!("Pickup")]),
            AgentStep::new("Filters", "setValue").with_args(vec![json!(["New", "On sale"])]),
            AgentStep::new("More actions", "press").with_args(vec![json!("Refresh")]),
            AgentStep::new("Verbose trace", "toggle"),
            AgentStep::new("Run check", "press"),
            AgentStep::new("Activity items", "scrollToIndex").with_args(vec![json!(50)]),
        ])
        .await;
    assert!(res.ok, "expected all steps ok, got {:?}", res.error);

    let serialized = serde_json::to_string(&res).expect("serialize act result");
    assert!(!serialized.contains("hunter2-secret"), "password leaked into act response");
    assert!(!serialized.contains("424242"), "OTP leaked into act response");

    assert_eq!(state.item.value(), "Reference Display");
    state.item.sync_to_edit(&mut state.item_edit);
    assert_eq!(state.item_edit.text, "Reference Display");

    assert_eq!(state.password.value(), "hunter2-secret");
    assert_eq!(state.otp.value(), "424242");
    assert_eq!(state.price.value(), Some(409.0));
    assert_eq!(state.store.value().as_deref(), Some("beta"));
    assert!(state.auto_buy.checked());
    assert!(state.alerts_sw.checked());
    assert_eq!(state.tabs_model.value().as_deref(), Some("extra"));
    assert_eq!(state.delivery.value().as_deref(), Some("pickup"));
    assert_eq!(state.chips.values(), vec!["new".to_owned(), "sale".to_owned()]);
    assert!(state.disc.is_open(), "collapsible auto-revealed");
    assert!(state.disc_child.checked(), "collapsible descendant toggled");
    assert_eq!(state.feed.viewport_offset(), 50.0 * 24.0);

    // Snapshot redacts password and OTP values.
    let after_snap = bridge.snapshot();
    let pw_entry = after_snap.iter().find(|c| c.label.as_deref() == Some("Account password")).expect("password entry");
    assert_eq!(pw_entry.state.get("value"), Some(&json!(REDACTED)));
    let otp_entry = after_snap.iter().find(|c| c.label.as_deref() == Some("Verification code")).expect("otp entry");
    assert_eq!(otp_entry.state.get("value"), Some(&json!(REDACTED)));

    // Agent changes must NOT show up in user changes().
    assert!(bridge.changes().is_empty());

    // User changes DO show up in changes() (with secrets redacted!).
    state.auto_buy.set_checked(false, ChangeSource::Mouse);
    state.password.set_value("new-secret-pw", ChangeSource::Keyboard);
    let user_changes = bridge.changes();
    assert_eq!(user_changes.len(), 2);
    assert_eq!(user_changes[0].source, ChangeSource::Mouse);
    assert_eq!(user_changes[1].source, ChangeSource::Keyboard);
    assert_eq!(user_changes[1].value, json!(REDACTED));
    assert_eq!(user_changes[1].previous, json!(REDACTED));

    // Confirm-gated button succeeds when bridge has allow_all(), opening the dialog.
    let allowed_bridge = AgentBridge::with_allow(registry.clone(), allow_all());
    let act_order = allowed_bridge.act(vec![AgentStep::new("Submit test action", "press")]).await;
    assert!(act_order.ok, "expected allowed confirm step ok, got {:?}", act_order.error);
    assert!(
        act_order.appeared.iter().any(|c| c.label.as_deref() == Some("Confirm test action")),
        "expected confirm dialog in appeared: {:?}",
        act_order.appeared
    );
}

#[test]
fn virtual_list_renders_only_visible_window() {
    let kit = Kit::neutral(true);
    let list = VirtualList::new("vl", "Feed", 30.0, 200, 180.0, 2);

    let rendered = AtomicUsize::new(0);
    let _el = virtual_list::<()>(&list, &kit, 30.0, |idx, k| {
        rendered.fetch_add(1, Ordering::Relaxed);
        text(format!("Item {idx}")).font(k.ty.ui).color(k.c.text_base)
    });
    let first_count = rendered.load(Ordering::Relaxed);
    assert!(first_count > 0 && first_count <= 12, "expected only visible window rendered, got {first_count}");

    list.scroll_to_index(100, ChangeSource::Agent);
    let mut indices = Vec::new();
    let _el2 = virtual_list::<()>(&list, &kit, 30.0, |idx, k| {
        indices.push(idx);
        text(format!("Item {idx}")).font(k.ty.ui).color(k.c.text_base)
    });
    assert!(indices.len() <= 12, "expected bounded visible window after scroll, got {}", indices.len());
    assert!(indices.contains(&100), "scrolled row 100 must be in visible window: {indices:?}");
}

#[tokio::test]
async fn agent_server_picture_handler_writes_real_png_and_cleans_up_agent_json() {
    let tmp = TempDir::new().expect("tempdir");
    let agent_json = tmp.path().join("window").join("agent.json");
    let png_path = tmp.path().join("capture.png");

    let registry = Registry::new();
    let (state, _handles) = build_harness(&registry);
    let bridge = AgentBridge::new(registry);

    let picture_handler: ui_sdk::PictureHandler = Arc::new(move || {
        let state = state.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || render_view_png(state, harness_view, CaptureOptions::new(640, 480).with_dark(true)))
                .await
                .map_err(|err| ui_sdk::SdkError::Server(err.to_string()))?
                .map_err(ui_sdk::SdkError::from)
        })
    });

    let config = AgentServerConfig::new(&agent_json).with_picture_handler(picture_handler);
    let cancel = CancellationToken::new();
    let server = AgentServer::start(bridge, config, cancel).await.expect("start server");
    assert!(agent_json.exists(), "agent.json must exist while running");

    // Exercise `/picture` directly over HTTP/1.1 with bearer token from `agent.json`.
    let port = server.port();
    let token = server.token().to_owned();
    let body = serde_json::to_string(&json!({ "path": png_path.to_str().expect("utf8 path") })).expect("json");
    let req_bytes = format!(
        "POST /picture HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );

    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
    tokio::io::AsyncWriteExt::write_all(&mut stream, req_bytes.as_bytes()).await.expect("write");
    let mut response = Vec::new();
    tokio::io::AsyncReadExt::read_to_end(&mut stream, &mut response).await.expect("read");
    let response_str = String::from_utf8_lossy(&response);
    assert!(response_str.starts_with("HTTP/1.1 200 OK"), "unexpected HTTP response: {response_str}");

    let written = std::fs::read(&png_path).expect("read captured PNG");
    decode_png_and_assert_non_blank(&written, 640, 480);

    server.shutdown().await;
    assert!(!agent_json.exists(), "agent.json must be removed on shutdown");
}

#[tokio::test]
async fn password_field_model_enforces_secret_and_redacts_even_after_with_policy() {
    let registry = Registry::new();
    // Even if a caller passes `secret: false`, PasswordFieldModel must enforce `secret: true`.
    let pw = PasswordFieldModel::new("vault-pw", "Vault password")
        .with_policy(AgentPolicy::new().with_secret(false))
        .with_value("initial-secret-pw");
    let handle = pw.register(&registry);
    let policy = registry.policy_for(handle.r#ref()).expect("registered policy");
    assert!(policy.secret, "PasswordFieldModel must always enforce secret: true");

    // Verify `password_input` compiles and renders with `&PasswordFieldModel`.
    let kit = Kit::neutral(true);
    let edit = TextEdit::new("");
    let _el = password_input::<TextEdit>(&pw, &edit, &kit, |e| e);

    let bridge = AgentBridge::with_allow(registry, allow_all());

    let snap = bridge.snapshot();
    assert_eq!(snap.len(), 1);
    assert_eq!(snap[0].component, ui_sdk::ComponentKind::PasswordField);
    assert_eq!(snap[0].state.get("value"), Some(&json!(REDACTED)));

    let queried = bridge.query(Query::text("Vault password")).expect("query");
    assert_eq!(queried[0].state.get("value"), Some(&json!(REDACTED)));

    let act_res = bridge.act(vec![AgentStep::new("Vault password", "setValue").with_args(vec![json!("super-secret-value-99")])]).await;
    assert!(act_res.ok, "unexpected act error: {:?}", act_res.error);
    assert_eq!(pw.value(), "super-secret-value-99");
    let act_json = serde_json::to_string(&act_res).expect("serialize act");
    assert!(!act_json.contains("super-secret-value-99"), "password leaked in act: {act_json}");

    pw.set_value("keyboard-secret-11", ChangeSource::Keyboard);
    let changes = bridge.changes();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].value, json!(REDACTED));
    assert_eq!(changes[0].previous, json!(REDACTED));
}

#[tokio::test]
async fn ui_thread_dispatcher_call_and_inspect_return_ui_closed_promptly_after_cancel_or_close() {
    let spec = rune::AppSpec::new("Closed Loop Test", (320.0, 200.0), || 42usize, |_, _| rune::el());
    let app = rune::App::new(spec);
    let handle = app.handle();
    let cancel = CancellationToken::new();
    let dispatcher = UiThreadDispatcher::with_cancel(handle, cancel.clone());

    // Start pending call & inspect while Rune loop is NOT running, then cancel token -> must resolve promptly.
    let d_call = dispatcher.clone();
    let d_inspect = dispatcher.clone();
    let call_task = tokio::spawn(async move { d_call.call(|state, _| *state).await });
    let inspect_task = tokio::spawn(async move { d_inspect.inspect(|state| *state).await });

    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    cancel.cancel();

    let call_res = tokio::time::timeout(std::time::Duration::from_millis(500), call_task)
        .await
        .expect("call must not hang")
        .expect("join call");
    assert!(matches!(call_res, Err(RuneBridgeError::UiClosed)), "expected UiClosed, got {call_res:?}");

    let inspect_res = tokio::time::timeout(std::time::Duration::from_millis(500), inspect_task)
        .await
        .expect("inspect must not hang")
        .expect("join inspect");
    assert!(matches!(inspect_res, Err(RuneBridgeError::UiClosed)), "expected UiClosed, got {inspect_res:?}");

    // Subsequent calls after close also resolve immediately with UiClosed.
    let immediate = tokio::time::timeout(std::time::Duration::from_millis(200), dispatcher.call(|s, _| *s))
        .await
        .expect("immediate call must not hang");
    assert!(matches!(immediate, Err(RuneBridgeError::UiClosed)));

    // Dropping BridgeGuard also marks attached dispatcher closed.
    let tmp = TempDir::new().expect("tempdir");
    let bridge = AgentBridge::new(Registry::new());
    let spec2 = rune::AppSpec::new("Guard Drop Test", (320.0, 200.0), || 7usize, |_, _| rune::el());
    let app2 = rune::App::new(spec2);
    let attached = RuneAgentBridge::for_data_dir(bridge, tmp.path()).attach(app2).expect("attach");
    let attached_dispatcher = attached.dispatcher().clone();
    let (_app2, guard) = attached.into_parts();
    drop(guard);

    let after_drop = tokio::time::timeout(std::time::Duration::from_millis(200), attached_dispatcher.inspect(|s| *s))
        .await
        .expect("inspect after guard drop must not hang");
    assert!(matches!(after_drop, Err(RuneBridgeError::UiClosed)));
}

#[derive(Clone)]
struct ErgonomicsState {
    show_btn: ButtonModel,
    watch_btn: ButtonModel,
    clear_work: WorkAction,
    price: TextFieldModel,
    price_edit: TextEdit,
    pw: PasswordFieldModel,
    pw_edit: TextEdit,
    order_dlg: Dialog,
}

fn ergonomics_view(state: &ErgonomicsState, _cx: &mut Cx<ErgonomicsState>) -> El {
    let kit = Kit::neutral(true);
    let mut overlays = Vec::new();
    let page = col()
        .w_full()
        .h_full()
        .fill(kit.c.page)
        .padding(16.0)
        .gap(12.0)
        .child(
            row()
                .gap(8.0)
                .child(button::<ErgonomicsState>(&state.show_btn, &kit, ButtonVariant::Neutral))
                .child(button_with_text::<ErgonomicsState>(&state.watch_btn, "Watch", &kit, ButtonVariant::Contrast))
                .child(work_button_with_text::<ErgonomicsState>(&state.clear_work, "Clear", &kit, ButtonVariant::Outline, |_, _| {})),
        )
        .child(text_input_with_options(
            &state.price,
            &state.price_edit,
            &kit,
            TextInputOptions::new().with_prefix("$").with_suffix("USD").with_on_submit(|_, _| {}),
            |s: &mut ErgonomicsState| &mut s.price_edit,
        ))
        .child(password_input_with_options(
            &state.pw,
            &state.pw_edit,
            &kit,
            TextInputOptions::new().with_on_submit(|_, _| {}),
            |s: &mut ErgonomicsState| &mut s.pw_edit,
        ));

    dialog_with_options::<ErgonomicsState>(
        &state.order_dlg,
        &kit,
        &mut overlays,
        DialogOptions::new().with_max_width(560.0).with_hide_header(true).with_body_padding(16.0),
        |k| col().w_full().gap(6.0).child(text("Order #42").font(k.ty.body_medium).color(k.c.text_base)),
    );
    root(page, overlays)
}

#[tokio::test]
async fn ergonomic_widget_options_render_and_preserve_agent_semantics() {
    let registry = Registry::new();
    let show_btn = ButtonModel::new("show-browser", "Show browser").with_display_label("Show");
    let watch_btn = ButtonModel::new("watch-phone", "Watch iPhone 16");
    let clear_work = WorkAction::new("clear-amazon", "Clear Amazon: stopped").on_press(|_| Ok(json!(true)));
    let price = TextFieldModel::new("target-price", "Target price").with_value("249.00");
    let pw = PasswordFieldModel::new("store-pw", "Store password");
    let order_dlg = Dialog::new("order-details", "Order #42")
        .with_button(DialogButton::new("Close").closes_dialog(true))
        .with_button(DialogButton::new("Save").primary(true).closes_dialog(true));

    let _handles = [
        show_btn.register(&registry),
        watch_btn.register(&registry),
        clear_work.register(&registry),
        price.register(&registry),
        pw.register(&registry),
        order_dlg.register(&registry),
    ];

    let bridge = AgentBridge::new(registry);
    let snap = bridge.snapshot();
    assert!(snap.iter().any(|c| c.label.as_deref() == Some("Show browser")));
    assert!(snap.iter().any(|c| c.label.as_deref() == Some("Watch iPhone 16")));
    assert!(snap.iter().any(|c| c.label.as_deref() == Some("Clear Amazon: stopped")));

    // The open modal dialog makes the page behind it inert, like a browser's modal `<dialog>`.
    order_dlg.open(ui_sdk::ChangeSource::Programmatic);
    let snap = bridge.snapshot();
    let live: Vec<_> = snap.iter().filter(|c| c.off_page.is_none()).collect();
    assert_eq!(live.len(), 1, "only the open dialog stays reachable: {live:?}");
    assert_eq!(live[0].label.as_deref(), Some("Order #42"));

    let state = ErgonomicsState {
        show_btn,
        watch_btn,
        clear_work,
        price_edit: TextEdit::new(price.value()),
        price,
        pw_edit: TextEdit::new(""),
        pw,
        order_dlg,
    };

    let png = render_view_png(state, ergonomics_view, CaptureOptions::new(640, 420).with_dark(true)).expect("render ergonomic widgets PNG");
    decode_png_and_assert_non_blank(&png, 640, 420);
}

#[derive(Clone)]
struct VisualCraftState {
    dark: bool,
    open_dialog: bool,
    primary_enabled: ButtonModel,
    primary_disabled: ButtonModel,
    secondary_btn: ButtonModel,
    outline_btn: ButtonModel,
    ghost_btn: ButtonModel,
    sw_off: Switch,
    sw_on: Switch,
    seg_inline: SegmentedControl,
    seg_full: SegmentedControl,
    price: TextFieldModel,
    price_edit: TextEdit,
    qty: TextFieldModel,
    qty_edit: TextEdit,
    store: Select,
    modal: Dialog,
}

fn visual_craft_view(state: &VisualCraftState, _cx: &mut Cx<VisualCraftState>) -> El {
    let mut kit = Kit::neutral(state.dark);
    // Simulate a green-accented app theme to exercise primary flat/disabled & neutral secondary guarantees.
    kit.c.bg_accent = rune::oklch(if state.dark { 0.66 } else { 0.56 }, 0.16, 150.0);
    kit.c.bg_contrast = kit.c.bg_accent;
    kit.c.text_contrast = rune::Color::WHITE;

    let mut overlays = Vec::new();
    let page = col()
        .w_full()
        .h_full()
        .fill(kit.c.page)
        .padding(24.0)
        .gap(16.0)
        .child(text("Visual Craft Showcase").font(kit.ty.body_medium).color(kit.c.text_base))
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(button::<VisualCraftState>(&state.primary_enabled, &kit, ButtonVariant::Contrast))
                .child(button::<VisualCraftState>(&state.primary_disabled, &kit, ButtonVariant::Contrast))
                .child(button::<VisualCraftState>(&state.secondary_btn, &kit, ButtonVariant::Neutral))
                .child(button::<VisualCraftState>(&state.outline_btn, &kit, ButtonVariant::Outline))
                .child(button::<VisualCraftState>(&state.ghost_btn, &kit, ButtonVariant::Ghost)),
        )
        .child(
            row()
                .w_full()
                .gap(24.0)
                .center_y()
                .child(switch::<VisualCraftState>(&state.sw_off, &kit))
                .child(switch::<VisualCraftState>(&state.sw_on, &kit))
                .child(segmented_control_with_options::<VisualCraftState>(
                    &state.seg_inline,
                    &kit,
                    SegmentedOptions::new().with_hide_label(true),
                )),
        )
        .child(segmented_control_with_options::<VisualCraftState>(
            &state.seg_full,
            &kit,
            SegmentedOptions::new().with_hide_label(true).with_full_width(true),
        ))
        .child(
            row()
                .w_full()
                .gap(12.0)
                .items_start()
                .child(text_input_with_options(
                    &state.price,
                    &state.price_edit,
                    &kit,
                    TextInputOptions::new().with_prefix("$").with_suffix("USD"),
                    |s: &mut VisualCraftState| &mut s.price_edit,
                ))
                .child(text_input(&state.qty, &state.qty_edit, &kit, |s: &mut VisualCraftState| &mut s.qty_edit))
                .child(select::<VisualCraftState>(&state.store, &kit, &mut overlays)),
        );

    if state.open_dialog {
        dialog::<VisualCraftState>(&state.modal, &kit, &mut overlays, |k| {
            col()
                .w_full()
                .gap(12.0)
                .child(text("Adjust target price and delivery mode before saving.").font(k.ty.ui).color(k.c.text_muted))
                .child(segmented_control_with_options::<VisualCraftState>(
                    &state.seg_full,
                    k,
                    SegmentedOptions::new().with_hide_label(true).with_full_width(true),
                ))
                .child(text_input_with_options(
                    &state.price,
                    &state.price_edit,
                    k,
                    TextInputOptions::new().with_prefix("$"),
                    |s: &mut VisualCraftState| &mut s.price_edit,
                ))
        });
    }

    root(page, overlays)
}

fn decode_rgba(png_bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(Cursor::new(png_bytes));
    let mut reader = decoder.read_info().expect("valid PNG header");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("PNG buffer size")];
    let info = reader.next_frame(&mut buf).expect("decode PNG frame");
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

#[test]
fn visual_craft_light_and_dark_controls_and_dialogs_render_cleanly() {
    let make_state = |dark: bool, open_dialog: bool| VisualCraftState {
        dark,
        open_dialog,
        primary_enabled: ButtonModel::new("btn-primary", "Save changes"),
        primary_disabled: ButtonModel::new("btn-primary-dis", "Save disabled").with_disabled(true),
        secondary_btn: ButtonModel::new("btn-secondary", "Secondary"),
        outline_btn: ButtonModel::new("btn-outline", "Outline"),
        ghost_btn: ButtonModel::new("btn-ghost", "Ghost"),
        sw_off: Switch::new("sw-off", "Auto-buy OFF", false),
        sw_on: Switch::new("sw-on", "Auto-buy ON", true),
        seg_inline: SegmentedControl::new(
            "seg-inline",
            "Theme",
            vec![OptionItem::new("light", "Light"), OptionItem::new("dark", "Dark")],
            Some(if dark { "dark" } else { "light" }.to_owned()),
        ),
        seg_full: SegmentedControl::new(
            "seg-full",
            "Delivery",
            vec![OptionItem::new("any", "Any"), OptionItem::new("ship", "Shipping"), OptionItem::new("pickup", "Pickup")],
            Some("ship".to_owned()),
        ),
        price: TextFieldModel::new("price", "Target price").with_value("249.99"),
        price_edit: TextEdit::new("249.99"),
        qty: TextFieldModel::new("qty", "Max quantity").with_value("3"),
        qty_edit: TextEdit::new("3"),
        store: Select::new(
            "store",
            "Retailer",
            vec![OptionItem::new("amazon", "Amazon"), OptionItem::new("bestbuy", "Best Buy"), OptionItem::new("walmart", "Walmart")],
        )
        .with_value(Some("amazon".to_owned())),
        modal: Dialog::new("edit-watch", "Edit watch target")
            .with_description("Changes apply to all active profiles immediately.")
            .with_open(open_dialog)
            .with_button(DialogButton::new("Cancel").closes_dialog(true))
            .with_button(DialogButton::new("Disabled Save").primary(true).disabled(true))
            .with_button(DialogButton::new("Save").primary(true).closes_dialog(true)),
    };

    let mut capturer = OffscreenCapturer::new().expect("offscreen capturer");
    let cases = [
        ("light_controls.png", false, false),
        ("dark_controls.png", true, false),
        ("light_dialog.png", false, true),
        ("dark_dialog.png", true, true),
    ];

    let mut rendered = Vec::new();
    for (filename, dark, open_dialog) in cases {
        let png = capturer
            .capture_view(make_state(dark, open_dialog), visual_craft_view, CaptureOptions::new(760, 480).with_dark(dark))
            .expect("capture showcase PNG");
        decode_png_and_assert_non_blank(&png, 760, 480);
        if let Some(dir) = std::env::var_os("UI_SDK_CAPTURE_DIR") {
            std::fs::write(std::path::PathBuf::from(dir).join(filename), &png).expect("write capture");
        }
        rendered.push((filename, png));
    }

    // Verify dark dialog center pixel is distinctly brighter than its dark scrim corner pixel.
    let (w, h, dark_dlg_rgba) = decode_rgba(&rendered[3].1);
    let corner_idx = ((10 * w + 10) * 4) as usize;
    let center_idx = (((h / 2) * w + (w / 2)) * 4) as usize;
    let corner_luma = u16::from(dark_dlg_rgba[corner_idx]) + u16::from(dark_dlg_rgba[corner_idx + 1]) + u16::from(dark_dlg_rgba[corner_idx + 2]);
    let center_luma = u16::from(dark_dlg_rgba[center_idx]) + u16::from(dark_dlg_rgba[center_idx + 1]) + u16::from(dark_dlg_rgba[center_idx + 2]);
    assert!(
        center_luma > corner_luma + 30,
        "dark modal surface (luma sum {center_luma}) must be unmistakably lifted above dimmed dark backdrop (luma sum {corner_luma})"
    );

    // Verify light scrim (0.34) visibly dims the light backdrop without crushing it to dark grey.
    let (lw, _lh, light_dlg_rgba) = decode_rgba(&rendered[2].1);
    let light_corner_idx = ((10 * lw + 10) * 4) as usize;
    let light_r = light_dlg_rgba[light_corner_idx];
    assert!(
        (140..=185).contains(&light_r),
        "light modal scrim must visibly dim the light backdrop without turning dark grey (corner R={light_r})"
    );
}

fn diff_pixel_stats(a_png: &[u8], b_png: &[u8]) -> (usize, u32) {
    let (aw, ah, a) = decode_rgba(a_png);
    let (bw, bh, b) = decode_rgba(b_png);
    assert_eq!((aw, ah), (bw, bh), "compared PNG dimensions must match");
    let mut count = 0usize;
    let mut max_y = 0u32;
    for (idx, (pa, pb)) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0.iter()).enumerate() {
        if pa != pb {
            count += 1;
            let y = (idx as u32) / aw;
            if y > max_y {
                max_y = y;
            }
        }
    }
    (count, max_y)
}

#[test]
fn offscreen_capture_renders_open_menu_popover_select_and_layout_anchored_overlays() {
    #[derive(Clone)]
    struct OverlayCaptureState {
        menu: Menu,
        popover: Popover,
        select: Select,
        show_on_layout_popup: bool,
        anchor_rect: Option<[f32; 4]>,
    }

    fn overlay_capture_view(state: &OverlayCaptureState, _cx: &mut Cx<OverlayCaptureState>) -> El {
        let kit = Kit::neutral(true);
        let mut overlays = Vec::new();

        let pop_trigger = rune_kit::Button::new("Info").variant(ButtonVariant::Outline).build(&kit);
        let custom_anchor = rune::el()
            .key("custom-anchor")
            .size(100.0, 28.0)
            .radius(6.0)
            .fill(kit.c.layer_02)
            .on_layout(|s: &mut OverlayCaptureState, rect| {
                s.anchor_rect = Some(rect);
            });

        if state.show_on_layout_popup
            && let Some([x, y, _w, h]) = state.anchor_rect
        {
            overlays.push(
                rune::col()
                    .key("on-layout-popup")
                    .absolute(x, y + h + 6.0)
                    .w(180.0)
                    .h(96.0)
                    .padding(12.0)
                    .radius(8.0)
                    .fill(kit.c.surface_raised)
                    .border(1.0, kit.c.border_strong)
                    .transition(rune::Transition::opacity())
                    .token_motion(kit.motion.overlay)
                    .child(text("Anchored on frame 2").font(kit.ty.ui).color(kit.c.text_base)),
            );
        }

        let page = col().w_full().h_full().fill(kit.c.page).padding(24.0).gap(16.0).child(
            row()
                .gap(16.0)
                .items_start()
                .child(menu::<OverlayCaptureState>(&state.menu, &kit, &mut overlays, None))
                .child(popover::<OverlayCaptureState>(&state.popover, &kit, &mut overlays, pop_trigger, |pk| {
                    col()
                        .w(200.0)
                        .gap(6.0)
                        .child(text("Popover details body").font(pk.ty.ui).color(pk.c.text_base))
                        .child(text("Rendered in offscreen capture").font(pk.ty.small).color(pk.c.text_muted))
                }))
                .child(rune::el().w(200.0).child(select::<OverlayCaptureState>(&state.select, &kit, &mut overlays)))
                .child(custom_anchor),
        );

        root(page, overlays)
    }

    let make_state = || OverlayCaptureState {
        menu: Menu::new(
            "actions",
            "Row actions",
            vec![
                MenuActionItem::new("edit", "Edit watch"),
                MenuActionItem::new("pause", "Pause watch"),
                MenuActionItem::new("delete", "Delete watch").danger(true),
            ],
        ),
        popover: Popover::new("info", "Watch info").with_title("Watch info"),
        select: Select::new(
            "retailer",
            "Retailer",
            vec![OptionItem::new("amazon", "Amazon"), OptionItem::new("bestbuy", "Best Buy"), OptionItem::new("walmart", "Walmart")],
        )
        .with_value(Some("amazon".to_owned())),
        show_on_layout_popup: false,
        anchor_rect: None,
    };

    let opts = CaptureOptions::new(640, 360).with_dark(true);
    let mut capturer = OffscreenCapturer::new().expect("offscreen capturer");

    let closed_png = capturer.capture_view(make_state(), overlay_capture_view, opts.clone()).expect("closed PNG");
    decode_png_and_assert_non_blank(&closed_png, 640, 360);

    // 1. Open ui_sdk_rune::menu
    let menu_open_state = make_state();
    menu_open_state.menu.set_open(true, ChangeSource::Mouse);
    let menu_open_png = capturer.capture_view(menu_open_state, overlay_capture_view, opts.clone()).expect("open menu PNG");
    decode_png_and_assert_non_blank(&menu_open_png, 640, 360);
    let (menu_diff, menu_max_y) = diff_pixel_stats(&closed_png, &menu_open_png);
    assert!(
        menu_diff >= 2_000 && menu_max_y >= 90,
        "open menu popup must paint visibly below its trigger (differing pixels={menu_diff}, max_y={menu_max_y})"
    );

    // 2. Open ui_sdk_rune::popover
    let popover_open_state = make_state();
    popover_open_state.popover.open(ChangeSource::Mouse);
    let popover_open_png = capturer.capture_view(popover_open_state, overlay_capture_view, opts.clone()).expect("open popover PNG");
    decode_png_and_assert_non_blank(&popover_open_png, 640, 360);
    let (popover_diff, popover_max_y) = diff_pixel_stats(&closed_png, &popover_open_png);
    assert!(
        popover_diff >= 2_000 && popover_max_y >= 90,
        "open popover must paint visibly below its trigger (differing pixels={popover_diff}, max_y={popover_max_y})"
    );

    // 3. Open ui_sdk_rune::select
    let select_open_state = make_state();
    select_open_state.select.set_open(true, ChangeSource::Mouse);
    let select_open_png = capturer.capture_view(select_open_state, overlay_capture_view, opts.clone()).expect("open select PNG");
    decode_png_and_assert_non_blank(&select_open_png, 640, 360);
    let (select_diff, select_max_y) = diff_pixel_stats(&closed_png, &select_open_png);
    assert!(
        select_diff >= 2_000 && select_max_y >= 90,
        "open select dropdown must paint visibly below its trigger (differing pixels={select_diff}, max_y={select_max_y})"
    );

    // 4. Custom on_layout-anchored popup (computes anchor rect on frame 1, paints settled on frame 2)
    let mut on_layout_state = make_state();
    on_layout_state.show_on_layout_popup = true;
    let on_layout_png = capturer.capture_view(on_layout_state, overlay_capture_view, opts).expect("on_layout popup PNG");
    decode_png_and_assert_non_blank(&on_layout_png, 640, 360);
    let (on_layout_diff, on_layout_max_y) = diff_pixel_stats(&closed_png, &on_layout_png);
    assert!(
        on_layout_diff >= 2_000 && on_layout_max_y >= 90,
        "on_layout-anchored popup must paint visibly after layout warmup + settle (differing pixels={on_layout_diff}, max_y={on_layout_max_y})"
    );
}

#[derive(Clone)]
struct BlurDialogState {
    dark: bool,
    blur: Option<f32>,
    modal: Dialog,
}

fn blur_dialog_view(state: &BlurDialogState, _cx: &mut Cx<BlurDialogState>) -> El {
    let kit = Kit::neutral(state.dark);
    let mut page = col().w_full().h_full().fill(kit.c.page).padding(16.0).gap(6.0);
    for i in 0..18 {
        page = page.child(
            text(format!("$765.00  Synthetic Headphones  Apple  {i} need you  $765.00  Synthetic Headphones  Apple"))
                .font(kit.ty.body_medium)
                .color(kit.c.text_base),
        );
    }
    let mut overlays = Vec::new();
    let mut opts = DialogOptions::new();
    if let Some(b) = state.blur {
        opts = opts.with_backdrop_blur(b);
    }
    dialog_with_options::<BlurDialogState>(&state.modal, &kit, &mut overlays, opts, |k| text("Body").font(k.ty.ui).color(k.c.text_base));
    root(page, overlays)
}

/// Sum of absolute horizontal luma steps in the strip left of the dialog panel.
fn strip_edge_energy(rgba: &[u8], w: u32, h: u32, x_end: u32) -> u64 {
    let luma = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        i64::from(rgba[i]) + i64::from(rgba[i + 1]) + i64::from(rgba[i + 2])
    };
    let mut sum = 0u64;
    for y in 20..h - 20 {
        for x in 1..x_end {
            sum += (luma(x, y) - luma(x - 1, y)).unsigned_abs();
        }
    }
    sum
}

#[test]
fn modal_backdrop_blur_softens_background_text_in_offscreen_capture() {
    let mut capturer = OffscreenCapturer::new().expect("offscreen capturer");
    for dark in [false, true] {
        let make = |blur: Option<f32>| BlurDialogState {
            dark,
            blur,
            modal: Dialog::new("blur", "Watch item")
                .with_open(true)
                .with_button(DialogButton::new("Cancel").closes_dialog(true))
                .with_button(DialogButton::new("Watch").primary(true).disabled(true)),
        };
        let opts = CaptureOptions::new(760, 420).with_dark(dark);
        let blurred = capturer.capture_view(make(None), blur_dialog_view, opts.clone()).expect("blurred capture");
        let sharp = capturer.capture_view(make(Some(0.0)), blur_dialog_view, opts).expect("sharp capture");
        decode_png_and_assert_non_blank(&blurred, 760, 420);
        if let Some(dir) = std::env::var_os("UI_SDK_CAPTURE_DIR") {
            let dir = std::path::PathBuf::from(dir);
            std::fs::write(dir.join(format!("blur_dialog_{}.png", if dark { "dark" } else { "light" })), &blurred).expect("write capture");
            std::fs::write(dir.join(format!("sharp_dialog_{}.png", if dark { "dark" } else { "light" })), &sharp).expect("write capture");
        }
        let (w, h, b) = decode_rgba(&blurred);
        let (_, _, s) = decode_rgba(&sharp);
        // Panel is 480pt wide centred in 760pt, so x < 130 is page behind the scrim.
        let eb = strip_edge_energy(&b, w, h, 130);
        let es = strip_edge_energy(&s, w, h, 130);
        assert!(es > 0, "sharp backdrop must show text edges (dark={dark})");
        assert!(eb * 3 < es, "backdrop blur must soften page text behind the modal (dark={dark}): blurred={eb} sharp={es}");
        // The panel interior itself is drawn crisply (identical in both captures at its centre).
        let c = (((h / 2) * w + w / 2) * 4) as usize;
        assert_eq!(b[c..c + 4], s[c..c + 4], "panel interior must not be blurred (dark={dark})");
    }
}

#[derive(Clone)]
struct WideMenuState {
    menu: Menu,
    min_width: Option<f32>,
}

fn wide_menu_view(state: &WideMenuState, _cx: &mut Cx<WideMenuState>) -> El {
    let kit = Kit::neutral(true);
    let mut overlays = Vec::new();
    let opts = state.min_width.map_or_else(MenuOptions::new, |w| MenuOptions::new().with_min_width(w));
    let m = menu_with_options::<WideMenuState>(&state.menu, &kit, &mut overlays, None, opts);
    root(col().w_full().h_full().fill(kit.c.page).padding(24.0).child(m), overlays)
}

#[test]
fn menu_with_options_fits_wide_heading_and_honours_min_width() {
    let heading = "very.long.address+watch@example-domain.com";
    let menu = Menu::new("acct", "Account", vec![MenuActionItem::new("out", "Sign out")]).with_heading(heading);
    menu.set_open(true, ChangeSource::Mouse);
    for min_width in [None, Some(320.0)] {
        let mut rt = rune::Runtime::new(WideMenuState { menu: menu.clone(), min_width }, wide_menu_view, (640.0, 360.0), rune::Env::new(true, 1.0));
        rt.frame(1.0);
        rt.settle_all();
        rt.frame(1.0);
        let (panel, _) = rt.presented("acct-menu").expect("menu surface");
        let head = rt.elements().into_iter().find(|e| e.text.as_deref() == Some(heading)).expect("heading text");
        assert!(!head.text_cut, "menu heading must not truncate (min_width={min_width:?})");
        let heading_w = head.rect[2];
        assert!(panel[2] >= heading_w + 16.0, "menu ({}) must fit the full heading ({heading_w})", panel[2]);
        if let Some(w) = min_width {
            assert!(panel[2] >= w - 0.5, "menu ({}) must honour min width {w}", panel[2]);
        }
    }
}
