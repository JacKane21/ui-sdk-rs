use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use rune::{App, AppSpec, ColorScheme, Cx, El, ScrollSpec, TextEdit, col, row, text};
use rune_kit::{ButtonVariant, Card, Kit, root};
use serde_json::json;
use ui_sdk::{
    AgentBridge, AgentPolicy, ChangeSource, Collapsible, ComponentHandle, ConfirmController, ConfirmRequest, Dialog, DialogButton, Menu, MenuActionItem, Meter, NumberInput, OptionItem, OtpInput,
    Popover, Progress, RadioGroup, RadioOption, Registry, SegmentedControl, Select, Switch, TabItem, Tabs, ToastMessage, ToastQueue, ToastTone, ToggleGroup, ToggleOption, VirtualList, WorkAction,
    allow_all,
};
use ui_sdk_rune::{
    ButtonModel, CaptureOptions, CheckboxModel, PasswordFieldModel, RuneAgentBridge, TextFieldModel, ToggleChipsLook, button, checkbox, collapsible, confirm_dialog, dialog, menu, meter, number_input,
    otp_input, password_input, popover, progress, radio_group, segmented_control, select, separator, switch, tabs, text_input, toast_region, toggle_chips, tooltip, virtual_list, work_button,
};

const WINDOW_WIDTH: f32 = 1040.0;
const WINDOW_HEIGHT: f32 = 820.0;

#[derive(Clone)]
struct DemoModels {
    theme: SegmentedControl,
    section_tabs: Tabs,
    item_name: TextFieldModel,
    account_password: PasswordFieldModel,
    verification_code: OtpInput,
    target_budget: NumberInput,
    max_units: NumberInput,
    provider_picker: Select,
    auto_sync: CheckboxModel,
    live_alerts: Switch,
    delivery_mode: RadioGroup,
    channel_chips: ToggleGroup,
    advanced_disclosure: Collapsible,
    dry_run_switch: Switch,
    row_menu: Menu,
    info_popover: Popover,
    edit_dialog: Dialog,
    open_dialog_btn: ButtonModel,
    run_check: WorkAction,
    submit_action: ButtonModel,
    hidden_debug: ButtonModel,
    confirm: ConfirmController,
    readiness_meter: Meter,
    sync_progress: Progress,
    toasts: ToastQueue,
    feed: VirtualList,
    status: Arc<Mutex<String>>,
    check_count: Arc<Mutex<u64>>,
    confirmed_count: Arc<Mutex<u64>>,
    _handles: Arc<Vec<ComponentHandle>>,
}

impl DemoModels {
    fn new(registry: &Registry) -> Self {
        let status = Arc::new(Mutex::new("Ready".to_owned()));
        let check_count = Arc::new(Mutex::new(0u64));
        let confirmed_count = Arc::new(Mutex::new(0u64));

        let theme = SegmentedControl::new("theme", "Theme", vec![OptionItem::new("light", "Light"), OptionItem::new("dark", "Dark")], Some("dark".to_owned()));

        let section_tabs = Tabs::new(
            "sections",
            "Sections",
            vec![TabItem::new("controls", "Controls").with_count(12), TabItem::new("feed", "Activity Feed").with_count(200)],
            Some("controls".to_owned()),
        );

        let item_name = TextFieldModel::new("item-name", "Item title").with_placeholder("e.g. Studio Monitor").with_value("Studio Monitor Pro");
        let account_password = PasswordFieldModel::new("account-password", "Account password").with_placeholder("Enter secret password");
        let verification_code = OtpInput::new("verification-code", "Verification code", 6);
        let target_budget = NumberInput::new("target-budget", "Target budget")
            .with_min(1.0)
            .with_max(5000.0)
            .with_step(10.0)
            .with_value(Some(499.0));
        let max_units = NumberInput::new("max-units", "Quantity").with_min(1.0).with_max(20.0).with_step(1.0).with_value(Some(2.0));

        let provider_picker = Select::new(
            "provider-picker",
            "Provider",
            vec![
                OptionItem::new("north", "North"),
                OptionItem::new("east", "East"),
                OptionItem::new("west", "West"),
                OptionItem::new("central", "Central"),
            ],
        )
        .with_value(Some("north".to_owned()));

        let auto_sync = CheckboxModel::new("auto-sync", "Auto-sync enabled", false).with_description("Automatically sync changes in the background");
        let live_alerts = Switch::new("live-alerts", "Live notifications", true).with_description("Show status toasts on updates");

        let delivery_mode = RadioGroup::new(
            "delivery-mode",
            "Delivery option",
            vec![
                RadioOption::new("standard", "Standard shipping").with_description("2-3 business days"),
                RadioOption::new("express", "Express courier").with_description("Next-day delivery"),
                RadioOption::new("pickup", "Local pickup").with_description("Ready in 2 hours"),
            ],
            Some("standard".to_owned()),
        );

        let channel_chips = ToggleGroup::new(
            "channels",
            "Active channels",
            vec![
                ToggleOption::new("web", "Web").with_count(4),
                ToggleOption::new("desktop", "Desktop").with_count(2),
                ToggleOption::new("mobile", "Mobile").with_count(1),
            ],
            true,
        )
        .with_values(vec!["desktop".to_owned()]);

        let advanced_disclosure = Collapsible::new("advanced-options", "Advanced options", false);
        let dry_run_switch = Switch::new("dry-run", "Dry-run mode", false).with_description("Simulate actions without committing");

        let toasts = ToastQueue::new("notifications", "Notifications");

        let status_for_menu = Arc::clone(&status);
        let toasts_for_menu = toasts.clone();
        let row_menu = Menu::new(
            "row-actions",
            "More actions",
            vec![
                MenuActionItem::new("duplicate", "Duplicate"),
                MenuActionItem::new("archive", "Archive").disabled(true),
                MenuActionItem::new("reset", "Reset defaults")
                    .danger(true)
                    .with_policy(AgentPolicy::new().with_confirm("Reset all defaults")),
            ],
        )
        .with_heading("Quick actions")
        .on_action(move |val, _| {
            *status_for_menu.lock() = format!("Menu action: {val}");
            toasts_for_menu.push(ToastMessage::new(format!("Triggered {val}")).with_tone(ToastTone::Neutral));
            Ok(json!({ "menuAction": val }))
        });

        let info_popover = Popover::new("info-popover", "Quick tips")
            .with_title("Bridge Info")
            .with_description("Every control is registered semantically.");

        let status_for_dlg = Arc::clone(&status);
        let toasts_for_dlg = toasts.clone();
        let edit_dialog = Dialog::new("notes-dialog", "Edit notes")
            .with_description("Review or confirm workspace notes.")
            .with_button(DialogButton::new("Cancel").closes_dialog(true))
            .with_button(DialogButton::new("Save notes").primary(true).closes_dialog(true).on_press(move |_| {
                *status_for_dlg.lock() = "Notes saved".to_owned();
                toasts_for_dlg.push(ToastMessage::new("Notes saved").with_tone(ToastTone::Success));
                Ok(json!({ "saved": true }))
            }));

        let dlg_for_open = edit_dialog.clone();
        let open_dialog_btn = ButtonModel::new("open-notes", "Open notes dialog").on_press(move |source| {
            dlg_for_open.open(source);
            Ok(json!({ "dialogOpen": true }))
        });

        let status_for_check = Arc::clone(&status);
        let count_for_check = Arc::clone(&check_count);
        let provider_for_check = provider_picker.clone();
        let run_check = WorkAction::new("run-check", "Run status check").on_press(move |_source| {
            let next_count = {
                let mut count = count_for_check.lock();
                *count = count.saturating_add(1);
                *count
            };
            let provider = provider_for_check.value().unwrap_or_else(|| "north".to_owned());
            *status_for_check.lock() = format!("Check #{next_count}: Healthy on {provider}");
            Ok(json!({ "healthy": true, "provider": provider, "checks": next_count }))
        });

        let confirm = ConfirmController::new("action-confirm").with_label("Confirm action");

        let confirm_for_submit = confirm.clone();
        let status_for_submit = Arc::clone(&status);
        let confirmed_for_submit = Arc::clone(&confirmed_count);
        let item_for_submit = item_name.clone();
        let budget_for_submit = target_budget.clone();
        let submit_action = ButtonModel::new("submit-action", "Submit test action")
            .with_policy(AgentPolicy::new().with_confirm("Confirm test action"))
            .on_press(move |_source| {
                let item = item_for_submit.value();
                let budget = budget_for_submit.value().unwrap_or(0.0);
                let req = ConfirmRequest::new("Confirm test action", "Confirm")
                    .with_description(format!("Submit simulated action for {item} at ${budget:.0}?"))
                    .with_confirm_policy("Confirm test action");
                let rx = confirm_for_submit.ask(req);
                let status_done = Arc::clone(&status_for_submit);
                let count_done = Arc::clone(&confirmed_for_submit);
                std::thread::spawn(move || {
                    if let Ok(accepted) = rx.blocking_recv() {
                        if accepted {
                            let n = {
                                let mut guard = count_done.lock();
                                *guard = guard.saturating_add(1);
                                *guard
                            };
                            *status_done.lock() = format!("Test action confirmed (#{n})");
                        } else {
                            *status_done.lock() = "Test action cancelled".to_owned();
                        }
                    }
                });
                *status_for_submit.lock() = "Awaiting confirmation…".to_owned();
                Ok(json!({ "dialogOpen": true }))
            });

        let hidden_debug = ButtonModel::new("hidden-debug-reset", "Hidden Debug Reset").with_policy(AgentPolicy::new().with_hidden(true));

        let readiness_meter = Meter::new("readiness", "Readiness", 0.8).with_words("Healthy");
        let sync_progress = Progress::new("sync-progress", "Sync progress", Some(0.65)).with_show_value(true);
        let feed = VirtualList::new("activity-feed", "Activity items", 30.0, 200, 220.0, 2);

        let adv_handle = advanced_disclosure.register(registry);
        let dry_run_handle = dry_run_switch.register_child(registry, adv_handle.r#ref());

        let handles = vec![
            theme.register(registry),
            section_tabs.register(registry),
            item_name.register(registry),
            account_password.register(registry),
            verification_code.register(registry),
            target_budget.register(registry),
            max_units.register(registry),
            provider_picker.register(registry),
            auto_sync.register(registry),
            live_alerts.register(registry),
            delivery_mode.register(registry),
            channel_chips.register(registry),
            adv_handle,
            dry_run_handle,
            row_menu.register(registry),
            info_popover.register(registry),
            edit_dialog.register(registry),
            open_dialog_btn.register(registry),
            run_check.register(registry),
            submit_action.register(registry),
            hidden_debug.register(registry),
            confirm.register(registry),
            readiness_meter.register(registry),
            sync_progress.register(registry),
            toasts.register(registry),
            feed.register(registry),
        ];

        Self {
            theme,
            section_tabs,
            item_name,
            account_password,
            verification_code,
            target_budget,
            max_units,
            provider_picker,
            auto_sync,
            live_alerts,
            delivery_mode,
            channel_chips,
            advanced_disclosure,
            dry_run_switch,
            row_menu,
            info_popover,
            edit_dialog,
            open_dialog_btn,
            run_check,
            submit_action,
            hidden_debug,
            confirm,
            readiness_meter,
            sync_progress,
            toasts,
            feed,
            status,
            check_count,
            confirmed_count,
            _handles: Arc::new(handles),
        }
    }

    fn is_dark(&self) -> bool {
        self.theme.value().as_deref() != Some("light")
    }
}

#[derive(Clone)]
struct DemoState {
    models: DemoModels,
    item_edit: TextEdit,
    password_edit: TextEdit,
}

impl DemoState {
    fn new(models: DemoModels) -> Self {
        let item_edit = TextEdit::new(models.item_name.value());
        let password_edit = TextEdit::new(models.account_password.value());
        Self { models, item_edit, password_edit }
    }

    fn sync_from_models(&mut self) {
        self.models.item_name.sync_to_edit(&mut self.item_edit);
        self.models.account_password.sync_to_edit(&mut self.password_edit);
    }
}

fn view(state: &DemoState, _cx: &mut Cx<DemoState>) -> El {
    let dark = state.models.is_dark();
    let kit = Kit::neutral(dark);
    let mut overlays = Vec::new();

    let status_text = state.models.status.lock().clone();
    let checks = *state.models.check_count.lock();
    let confirmed = *state.models.confirmed_count.lock();

    let pop_model = state.models.info_popover.clone();
    let pop_trigger = rune_kit::Button::new("Info")
        .variant(ButtonVariant::Outline)
        .on_press(move |_s: &mut DemoState| {
            pop_model.toggle(ChangeSource::Mouse);
        })
        .build(&kit);

    let header = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(
            col().gap(2.0).child(text("ui-sdk-rune Demo").font(kit.ty.body_medium).color(kit.c.text_base)).child(
                text(format!("Status: {status_text} · Checks: {checks} · Confirmed: {confirmed}"))
                    .font(kit.ty.small)
                    .color(kit.c.text_muted),
            ),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(popover::<DemoState>(&state.models.info_popover, &kit, &mut overlays, pop_trigger, |k| {
                    text("Controls synchronize with AgentBridge.").font(k.ty.small).color(k.c.text_muted)
                }))
                .child(menu::<DemoState>(&state.models.row_menu, &kit, &mut overlays, None))
                .child(segmented_control::<DemoState>(&state.models.theme, &kit)),
        );

    let main_tabs = tabs::<DemoState>(&state.models.section_tabs, &kit, |active_tab, k| {
        if active_tab == "feed" {
            return virtual_list::<DemoState>(&state.models.feed, k, 30.0, |idx, row_kit| {
                let regions = ["North", "East", "West", "Central"];
                let region = regions[idx % regions.len()];
                let amount = 49 + (idx * 7) % 450;
                let bg = if idx % 2 == 0 { row_kit.c.bg_base } else { row_kit.c.layer_01 };
                row()
                    .w_full()
                    .px(12.0)
                    .center_y()
                    .justify_between()
                    .fill(bg)
                    .child(text(format!("#{:03} · Workspace Item {:03}", idx + 1, idx + 1)).font(row_kit.ty.ui).color(row_kit.c.text_base))
                    .child(
                        row()
                            .gap(12.0)
                            .center_y()
                            .child(text(region).font(row_kit.ty.small).color(row_kit.c.text_muted))
                            .child(text(format!("${amount}")).font(row_kit.ty.mono).color(row_kit.c.success.fg)),
                    )
            });
        }

        let form_left = col()
            .grow(1.0)
            .shrink()
            .gap(12.0)
            .child(text_input(&state.models.item_name, &state.item_edit, k, |s: &mut DemoState| &mut s.item_edit))
            .child(password_input(&state.models.account_password, &state.password_edit, k, |s: &mut DemoState| &mut s.password_edit))
            .child(otp_input::<DemoState>(&state.models.verification_code, k))
            .child(toggle_chips::<DemoState>(&state.models.channel_chips, k, ToggleChipsLook::Chips));

        let form_right = col()
            .grow(1.0)
            .shrink()
            .gap(12.0)
            .child(select::<DemoState>(&state.models.provider_picker, k, &mut overlays))
            .child(
                row()
                    .w_full()
                    .gap(12.0)
                    .child(number_input::<DemoState>(&state.models.target_budget, k))
                    .child(number_input::<DemoState>(&state.models.max_units, k)),
            )
            .child(checkbox::<DemoState>(&state.models.auto_sync, k))
            .child(switch::<DemoState>(&state.models.live_alerts, k))
            .child(radio_group::<DemoState>(&state.models.delivery_mode, k));

        let check_action = state.models.run_check.clone();
        let check_status = Arc::clone(&state.models.status);
        let check_counter = Arc::clone(&state.models.check_count);
        let check_provider = state.models.provider_picker.clone();
        let check_btn = work_button::<DemoState>(&state.models.run_check, k, ButtonVariant::Neutral, move |_s, _tx| {
            if !check_action.try_start(ChangeSource::Mouse) {
                return;
            }
            let action = check_action.clone();
            let status = Arc::clone(&check_status);
            let count = Arc::clone(&check_counter);
            let provider = check_provider.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(120));
                let next = {
                    let mut g = count.lock();
                    *g = g.saturating_add(1);
                    *g
                };
                let picked = provider.value().unwrap_or_else(|| "north".to_owned());
                *status.lock() = format!("Check #{next}: Healthy on {picked}");
                action.succeed(ChangeSource::Mouse);
            });
        });

        let submit_btn = tooltip(
            "submit-tip",
            "Requires confirmation when allow gate is off",
            button::<DemoState>(&state.models.submit_action, k, ButtonVariant::Contrast),
            false,
            k,
            &mut overlays,
        );

        let actions_row = row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(check_btn)
            .child(button::<DemoState>(&state.models.open_dialog_btn, k, ButtonVariant::Outline))
            .child(submit_btn)
            .child(button::<DemoState>(&state.models.hidden_debug, k, ButtonVariant::GhostMuted));

        let meters_row = row()
            .w_full()
            .gap(16.0)
            .child(col().grow(1.0).child(meter(&state.models.readiness_meter, k)))
            .child(col().grow(1.0).child(progress(&state.models.sync_progress, k)));

        let adv = collapsible::<DemoState>(&state.models.advanced_disclosure, k, |inner_kit| {
            col().w_full().py(6.0).child(switch::<DemoState>(&state.models.dry_run_switch, inner_kit))
        });

        Card::new()
            .accent(k.c.bg_accent)
            .title("Workspace Configuration", None)
            .child(row().w_full().gap(20.0).items_start().child(form_left).child(form_right))
            .child(separator(None, false, k))
            .child(meters_row)
            .child(adv)
            .child(actions_row)
            .build(k)
    });

    dialog::<DemoState>(&state.models.edit_dialog, &kit, &mut overlays, |k| {
        text("Controlled dialog body with Escape dismissal and footer buttons.").font(k.ty.ui).color(k.c.text_muted)
    });
    confirm_dialog::<DemoState>(&state.models.confirm, &kit, &mut overlays);
    toast_region::<DemoState>(&state.models.toasts, &kit, &mut overlays);

    let page = col()
        .w_full()
        .h_full()
        .fill(kit.c.page)
        .padding(20.0)
        .gap(16.0)
        .scroll(ScrollSpec::default())
        .child(header)
        .child(main_tabs);

    root(page, overlays)
}

struct CliArgs {
    data_dir: PathBuf,
    allow_confirm: bool,
}

fn parse_args() -> CliArgs {
    let mut data_dir = std::env::var_os("UI_SDK_DATA_DIR")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("THREEBG_DATA_DIR").filter(|v| !v.is_empty()))
        .map(PathBuf::from);
    let mut allow_confirm = false;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data-dir" => {
                if let Some(val) = args.next() {
                    data_dir = Some(PathBuf::from(val));
                }
            }
            "--allow-confirm" | "--allow-all" => {
                allow_confirm = true;
            }
            _ => {}
        }
    }

    let data_dir = data_dir.unwrap_or_else(|| std::env::temp_dir().join("ui-sdk-rune-demo"));
    CliArgs { data_dir, allow_confirm }
}

fn fallback_state() -> DemoState {
    let registry = Registry::new();
    DemoState::new(DemoModels::new(&registry))
}

fn main() -> ExitCode {
    let cli = parse_args();
    let registry = Registry::new();
    let models = DemoModels::new(&registry);

    let bridge = if cli.allow_confirm {
        AgentBridge::with_allow(registry.clone(), allow_all())
    } else {
        AgentBridge::new(registry.clone())
    };

    let init_models = models.clone();
    let spec = AppSpec::new("ui-sdk-rune Demo", (WINDOW_WIDTH, WINDOW_HEIGHT), fallback_state, view);
    let app = App::new(spec).init(move || DemoState::new(init_models)).args(Vec::<String>::new());

    let app_handle = app.handle();
    let attached = match RuneAgentBridge::for_data_dir(bridge, &cli.data_dir)
        .with_sync(move |state: &mut DemoState, _tx| {
            state.sync_from_models();
            let scheme = if state.models.is_dark() { ColorScheme::Dark } else { ColorScheme::Light };
            app_handle.set_color_scheme(scheme);
        })
        .with_picture_view(view, |state: &DemoState| {
            let mut snap = state.clone();
            snap.sync_from_models();
            let opts = CaptureOptions::new(WINDOW_WIDTH as u32, WINDOW_HEIGHT as u32).with_dark(snap.models.is_dark());
            (snap, opts)
        })
        .attach(app)
    {
        Ok(attached) => attached,
        Err(err) => {
            eprintln!("demo bridge startup failed: {err}");
            return ExitCode::FAILURE;
        }
    };

    if let Err(err) = attached.run() {
        eprintln!("demo exited with error: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
