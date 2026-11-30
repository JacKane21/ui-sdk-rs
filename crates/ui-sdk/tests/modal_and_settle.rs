//! An open modal makes the page behind it inert to agents, and `act` waits for the UI to settle
//! between steps so a later step sees what an earlier one put on the page.

use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::json;
use ui_sdk::{AgentBridge, AgentStep, ComponentHandle, ConfirmController, ConfirmRequest, Dialog, Registry, WorkAction};

fn step(r#ref: &str, action: &str) -> AgentStep {
    AgentStep {
        r#ref: r#ref.to_owned(),
        action: action.to_owned(),
        args: Vec::new(),
    }
}

fn shown(bridge: &AgentBridge) -> Vec<String> {
    bridge.snapshot().into_iter().filter(|c| c.off_page.is_none()).filter_map(|c| c.label).collect()
}

#[test]
fn open_dialog_hides_the_page_but_not_its_own_controls() {
    let registry = Registry::new();
    let page = WorkAction::new("nav-orders", "Orders").on_press(|_| Ok(json!(true)));
    let dialog = Dialog::new("settings", "Settings");
    let _page = page.register(&registry);
    let dialog_handle = dialog.register(&registry);
    let inside = WorkAction::new("sign-out", "Sign out").on_press(|_| Ok(json!(true)));
    let _inside = inside.register_child(&registry, dialog_handle.r#ref());
    let bridge = AgentBridge::new(registry);

    assert_eq!(shown(&bridge), ["Orders", "Sign out"]);

    dialog.open(ui_sdk::ChangeSource::Programmatic);
    assert_eq!(shown(&bridge), ["Settings", "Sign out"]);

    dialog.close(ui_sdk::ChangeSource::Programmatic);
    assert_eq!(shown(&bridge), ["Orders", "Sign out"]);
}

#[tokio::test]
async fn a_step_on_the_page_behind_an_open_dialog_fails() {
    let registry = Registry::new();
    let pressed = Arc::new(Mutex::new(false));
    let flag = Arc::clone(&pressed);
    let page = WorkAction::new("nav-orders", "Orders").on_press(move |_| {
        *flag.lock() = true;
        Ok(json!(true))
    });
    let _page = page.register(&registry);
    let dialog = Dialog::new("settings", "Settings").with_open(true);
    let _dialog = dialog.register(&registry);
    let bridge = AgentBridge::new(registry);

    let result = bridge.act(vec![step("Orders", "press")]).await;
    assert!(!result.ok, "{result:?}");
    assert!(!*pressed.lock());
}

#[test]
fn the_latest_modal_wins_and_closing_it_returns_to_the_one_below() {
    let registry = Registry::new();
    let dialog = Dialog::new("order", "Order 111");
    let dialog_handle = dialog.register(&registry);
    let remove = WorkAction::new("remove", "Remove order").on_press(|_| Ok(json!(true)));
    let _remove = remove.register_child(&registry, dialog_handle.r#ref());
    let confirm = ConfirmController::new("confirm");
    let _confirm = confirm.register(&registry);
    let bridge = AgentBridge::new(registry);

    dialog.open(ui_sdk::ChangeSource::Programmatic);
    let answer = confirm.ask(ConfirmRequest::new("Remove order 111?", "Remove"));
    assert_eq!(shown(&bridge), ["Remove order 111?"]);

    assert!(confirm.cancel());
    drop(answer);
    assert_eq!(shown(&bridge), ["Order 111", "Remove order"]);
}

/// Stands in for a UI thread: a press only queues registration, which `settle` applies.
#[tokio::test]
async fn act_settles_between_steps_so_the_next_step_finds_the_new_page() {
    let registry = Registry::new();
    let queued: Arc<Mutex<Vec<WorkAction>>> = Arc::new(Mutex::new(Vec::new()));
    let mounted: Arc<Mutex<Vec<ComponentHandle>>> = Arc::new(Mutex::new(Vec::new()));

    let queue = Arc::clone(&queued);
    let nav = WorkAction::new("nav-watchlist", "Watchlist").on_press(move |_| {
        queue.lock().push(WorkAction::new("buy", "Buy").on_press(|_| Ok(json!("bought nothing"))));
        Ok(json!(true))
    });
    let _nav = nav.register(&registry);
    let bridge = AgentBridge::new(registry.clone());

    let unsettled = bridge.act(vec![step("Watchlist", "press"), step("Buy", "press")]).await;
    assert!(!unsettled.ok, "without settle the second step can't see the queued page");

    let (queue, mount) = (Arc::clone(&queued), Arc::clone(&mounted));
    bridge.set_settle(Arc::new(move || {
        for action in queue.lock().drain(..) {
            mount.lock().push(action.register(&registry));
        }
        Box::pin(async {})
    }));
    queued.lock().clear();
    mounted.lock().clear();

    let settled = bridge.act(vec![step("Watchlist", "press"), step("Buy", "press")]).await;
    assert!(settled.ok, "{settled:?}");
}
