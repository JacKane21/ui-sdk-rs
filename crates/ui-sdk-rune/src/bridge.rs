use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use rune::{App, AppHandle, Cx, El, Tx};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use ui_sdk::{AgentBridge, AgentConnectionInfo, AgentServer, AgentServerConfig, CallHandler, PictureHandler, SdkError, Subscription};

use crate::error::RuneBridgeError;
use crate::picture::{CaptureOptions, OffscreenCapturer};

#[derive(Clone)]
struct UiClosedState {
    closed: Arc<AtomicBool>,
    notify: CancellationToken,
}

impl UiClosedState {
    fn new(notify: CancellationToken) -> Self {
        Self {
            closed: Arc::new(AtomicBool::new(false)),
            notify,
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire) || self.notify.is_cancelled()
    }

    fn mark_closed(&self) {
        self.closed.store(true, Ordering::Release);
        self.notify.cancel();
    }
}

/// Routes closures safely onto the Rune UI thread via [`AppHandle::update`] and awaits results
/// over a `oneshot` channel.
pub struct UiThreadDispatcher<S: 'static> {
    handle: AppHandle<S>,
    ui_closed: UiClosedState,
}

impl<S: 'static> Clone for UiThreadDispatcher<S> {
    fn clone(&self) -> Self {
        Self {
            handle: self.handle.clone(),
            ui_closed: self.ui_closed.clone(),
        }
    }
}

impl<S: 'static> UiThreadDispatcher<S> {
    #[must_use]
    pub fn new(handle: AppHandle<S>) -> Self {
        Self {
            handle,
            ui_closed: UiClosedState::new(CancellationToken::new()),
        }
    }

    /// Creates a dispatcher linked to a [`CancellationToken`] that unblocks pending calls when cancelled.
    #[must_use]
    pub fn with_cancel(handle: AppHandle<S>, cancel: CancellationToken) -> Self {
        Self {
            handle,
            ui_closed: UiClosedState::new(cancel.child_token()),
        }
    }

    #[must_use]
    pub fn handle(&self) -> &AppHandle<S> {
        &self.handle
    }

    /// Marks the UI event loop as closed so any in-flight or future `call`/`inspect` resolves
    /// immediately with [`RuneBridgeError::UiClosed`].
    pub fn close(&self) {
        self.ui_closed.mark_closed();
    }

    /// Returns `true` once the UI event loop or bridge has been closed/cancelled.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.ui_closed.is_closed()
    }

    /// Wakes the Rune UI thread and triggers an immediate redraw.
    pub fn notify(&self) {
        if !self.is_closed() {
            self.handle.update(|_, _| {});
        }
    }

    /// Runs `f` on the Rune UI thread without waiting for completion.
    pub fn dispatch(&self, f: impl FnOnce(&mut S, &mut Tx) + Send + 'static) {
        if !self.is_closed() {
            self.handle.update(f);
        }
    }

    /// Runs `f` on the Rune UI thread, triggers a redraw, and awaits its return value.
    pub async fn call<T: Send + 'static>(&self, f: impl FnOnce(&mut S, &mut Tx) -> T + Send + 'static) -> Result<T, RuneBridgeError> {
        if self.is_closed() {
            return Err(RuneBridgeError::UiClosed);
        }
        let (tx, rx) = oneshot::channel();
        self.handle.update(move |state, rune_tx| {
            let _ = tx.send(f(state, rune_tx));
        });
        tokio::select! {
            res = rx => res.map_err(|_| RuneBridgeError::UiClosed),
            () = self.ui_closed.notify.cancelled() => Err(RuneBridgeError::UiClosed),
        }
    }

    /// Runs a read-only inspection on the Rune UI thread without triggering a redraw.
    pub async fn inspect<T: Send + 'static>(&self, f: impl FnOnce(&S) -> T + Send + 'static) -> Result<T, RuneBridgeError> {
        if self.is_closed() {
            return Err(RuneBridgeError::UiClosed);
        }
        let (tx, rx) = oneshot::channel();
        self.handle.update_if(move |state, _rune_tx| {
            let _ = tx.send(f(state));
            false
        });
        tokio::select! {
            res = rx => res.map_err(|_| RuneBridgeError::UiClosed),
            () = self.ui_closed.notify.cancelled() => Err(RuneBridgeError::UiClosed),
        }
    }
}

type SyncFn<S> = Arc<dyn Fn(&mut S, &mut Tx) + Send + Sync>;

type ReadyFn<S> = Arc<dyn Fn(&S) -> bool + Send + Sync>;

/// Longest one agent settle waits for [`RuneAgentBridge::with_settle_until`] to report ready.
pub const SETTLE_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

const SETTLE_POLL: std::time::Duration = std::time::Duration::from_millis(16);

type PictureBuilder<S> = Box<dyn FnOnce(UiThreadDispatcher<S>, Option<SyncFn<S>>, mpsc::Sender<CaptureRequest>) -> PictureHandler>;

type CaptureJob = Box<dyn FnOnce(&mut OffscreenCapturer) -> Result<Vec<u8>, RuneBridgeError> + Send>;

struct CaptureRequest {
    job: CaptureJob,
    reply: oneshot::Sender<Result<Vec<u8>, RuneBridgeError>>,
}

struct PictureWorker {
    tx: mpsc::Sender<CaptureRequest>,
    thread: Option<JoinHandle<()>>,
}

impl PictureWorker {
    fn spawn() -> Result<Self, RuneBridgeError> {
        let (tx, rx) = mpsc::channel::<CaptureRequest>();
        let thread = std::thread::Builder::new()
            .name("ui-sdk-rune-picture".to_owned())
            .spawn(move || {
                let mut capturer: Option<OffscreenCapturer> = None;
                while let Ok(req) = rx.recv() {
                    let result = match capturer.as_mut() {
                        Some(cap) => (req.job)(cap),
                        None => match OffscreenCapturer::new() {
                            Ok(mut created) => {
                                let res = (req.job)(&mut created);
                                capturer = Some(created);
                                res
                            }
                            Err(err) => Err(err),
                        },
                    };
                    let _ = req.reply.send(result);
                }
            })
            .map_err(|err| RuneBridgeError::Runtime(format!("failed to spawn picture worker: {err}")))?;
        Ok(Self { tx, thread: Some(thread) })
    }

    fn sender(&self) -> mpsc::Sender<CaptureRequest> {
        self.tx.clone()
    }

    fn shutdown(mut self) {
        drop(self.tx);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Builder connecting a Rune [`App`] to a live [`AgentBridge`] and [`AgentServer`].
pub struct RuneAgentBridge<S: 'static> {
    bridge: AgentBridge,
    server_config: AgentServerConfig,
    on_sync: Option<SyncFn<S>>,
    ready: Option<ReadyFn<S>>,
    picture_builder: Option<PictureBuilder<S>>,
    handle_signals: bool,
    #[cfg(test)]
    on_signal_quit: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl<S: 'static> RuneAgentBridge<S> {
    #[must_use]
    pub fn new(bridge: AgentBridge, server_config: AgentServerConfig) -> Self {
        Self {
            bridge,
            server_config,
            on_sync: None,
            ready: None,
            picture_builder: None,
            handle_signals: true,
            #[cfg(test)]
            on_signal_quit: None,
        }
    }

    /// Convenience constructor writing `<data_dir>/window/agent.json`.
    #[must_use]
    pub fn for_data_dir(bridge: AgentBridge, data_dir: impl Into<PathBuf>) -> Self {
        let agent_json_path = data_dir.into().join("window").join("agent.json");
        Self::new(bridge, AgentServerConfig::new(agent_json_path))
    }

    /// Configures a host `/call` RPC handler on the underlying [`AgentServerConfig`].
    #[must_use]
    pub fn with_call_handler(mut self, handler: CallHandler) -> Self {
        self.server_config = self.server_config.with_call_handler(handler);
        self
    }

    /// Registers a UI-thread synchronization hook invoked on every registry change and before
    /// `/picture` captures (for example to sync `rune::TextEdit` buffers or color scheme).
    #[must_use]
    pub fn with_sync(mut self, f: impl Fn(&mut S, &mut Tx) + Send + Sync + 'static) -> Self {
        self.on_sync = Some(Arc::new(f));
        self
    }

    /// Makes each agent settle also wait (up to [`SETTLE_LIMIT`]) until `ready` holds after a sync,
    /// for apps whose page fills in from work the UI thread started, such as host calls.
    #[must_use]
    pub fn with_settle_until(mut self, ready: impl Fn(&S) -> bool + Send + Sync + 'static) -> Self {
        self.ready = Some(Arc::new(ready));
        self
    }

    /// Enables or disables automatic `SIGINT`/`SIGTERM` -> `AppHandle::quit()` + server shutdown.
    #[must_use]
    pub const fn with_signal_shutdown(mut self, enabled: bool) -> Self {
        self.handle_signals = enabled;
        self
    }

    /// Configures `/picture` by snapshotting render state `P` on the Rune UI thread and rendering
    /// `view(&P, cx)` offscreen via Rune's [`OffscreenCapturer`].
    #[must_use]
    pub fn with_picture_view<P, F>(mut self, view: fn(&P, &mut Cx<P>) -> El, snapshot: F) -> Self
    where
        P: Send + 'static,
        F: Fn(&S) -> (P, CaptureOptions) + Send + Sync + 'static,
    {
        let snapshot = Arc::new(snapshot);
        self.picture_builder = Some(Box::new(move |dispatcher, on_sync, worker_tx| {
            Arc::new(move || {
                let dispatcher = dispatcher.clone();
                let on_sync = on_sync.clone();
                let snapshot = Arc::clone(&snapshot);
                let worker_tx = worker_tx.clone();
                Box::pin(async move {
                    let (state_snap, options) = dispatcher
                        .call(move |state, tx| {
                            if let Some(sync) = on_sync {
                                sync(state, tx);
                            }
                            snapshot(state)
                        })
                        .await
                        .map_err(SdkError::from)?;

                    let (reply_tx, reply_rx) = oneshot::channel();
                    let job: CaptureJob = Box::new(move |capturer| capturer.capture_view(state_snap, view, options));
                    worker_tx
                        .send(CaptureRequest { job, reply: reply_tx })
                        .map_err(|_| SdkError::Server("Picture capture worker is closed".to_owned()))?;

                    let png_bytes = reply_rx
                        .await
                        .map_err(|_| SdkError::Server("Picture capture worker dropped reply".to_owned()))?
                        .map_err(SdkError::from)?;
                    Ok(png_bytes)
                })
            })
        }));
        self
    }

    /// Attaches the bridge to `app`, starts the background Tokio [`AgentServer`] thread, wires
    /// UI-thread redraws and clean shutdown, and returns [`AttachedRuneApp`].
    pub fn attach(mut self, app: App<S>) -> Result<AttachedRuneApp<S>, RuneBridgeError> {
        let app_handle = app.handle();
        let cancel = CancellationToken::new();
        let dispatcher = UiThreadDispatcher::with_cancel(app_handle.clone(), cancel.clone());
        let ui_closed = dispatcher.ui_closed.clone();

        let picture_worker = if let Some(builder) = self.picture_builder.take() {
            let worker = PictureWorker::spawn()?;
            let handler = builder(dispatcher.clone(), self.on_sync.clone(), worker.sender());
            self.server_config = self.server_config.with_picture_handler(handler);
            Some(worker)
        } else {
            None
        };

        // Agent steps run on the server thread while the UI applies their effects on its own: each
        // step, snapshot and query waits for a UI-thread round trip that runs the sync hook after
        // every update queued so far (including the subscription syncs below).
        let dispatcher_for_settle = dispatcher.clone();
        let sync_for_settle = self.on_sync.clone();
        let ready_for_settle = self.ready.clone();
        self.bridge.set_settle(Arc::new(move || {
            let dispatcher = dispatcher_for_settle.clone();
            let sync = sync_for_settle.clone();
            let ready = ready_for_settle.clone();
            Box::pin(async move {
                let deadline = tokio::time::Instant::now() + SETTLE_LIMIT;
                loop {
                    let (sync, ready) = (sync.clone(), ready.clone());
                    let settled = dispatcher
                        .call(move |state, tx| {
                            if let Some(sync) = sync {
                                sync(state, tx);
                            }
                            ready.is_none_or(|ready| ready(state))
                        })
                        .await;
                    if settled.unwrap_or(true) || tokio::time::Instant::now() >= deadline {
                        return;
                    }
                    tokio::time::sleep(SETTLE_POLL).await;
                }
            })
        }));

        // Keep the live Rune window synchronized and redrawn on every registry change.
        let dispatcher_for_sub = dispatcher.clone();
        let sync_for_sub = self.on_sync.clone();
        let subscription = self.bridge.subscribe(Arc::new(move |_change| {
            let sync = sync_for_sub.clone();
            dispatcher_for_sub.dispatch(move |state, tx| {
                if let Some(sync) = sync {
                    sync(state, tx);
                }
            });
        }));

        let (started_tx, started_rx) = mpsc::sync_channel::<Result<AgentConnectionInfo, RuneBridgeError>>(1);
        let cancel_for_thread = cancel.clone();
        let bridge_for_thread = self.bridge.clone();
        let config_for_thread = self.server_config.clone();
        let handle_for_signals = app_handle.clone();
        let handle_signals = self.handle_signals;
        #[cfg(test)]
        let on_signal_quit = self.on_signal_quit.take();

        let server_thread = std::thread::Builder::new()
            .name("ui-sdk-rune-server".to_owned())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
                    Ok(rt) => rt,
                    Err(err) => {
                        let _ = started_tx.send(Err(RuneBridgeError::Runtime(err.to_string())));
                        return;
                    }
                };

                runtime.block_on(async move {
                    let server = match AgentServer::start(bridge_for_thread, config_for_thread, cancel_for_thread.clone()).await {
                        Ok(srv) => srv,
                        Err(err) => {
                            let _ = started_tx.send(Err(RuneBridgeError::Sdk(err)));
                            return;
                        }
                    };

                    let info = AgentConnectionInfo {
                        port: server.port(),
                        token: server.token().to_owned(),
                    };
                    let _ = started_tx.send(Ok(info));

                    let signal_task = if handle_signals {
                        let sig_cancel = cancel_for_thread.clone();
                        Some(tokio::spawn(async move {
                            if wait_for_shutdown_signal(&sig_cancel).await {
                                sig_cancel.cancel();
                                #[cfg(test)]
                                if let Some(hook) = on_signal_quit {
                                    hook();
                                }
                                handle_for_signals.quit();
                            }
                        }))
                    } else {
                        None
                    };

                    cancel_for_thread.cancelled().await;
                    server.shutdown().await;

                    if let Some(task) = signal_task {
                        let _ = task.await;
                    }
                });
            })
            .map_err(|err| RuneBridgeError::Runtime(format!("failed to spawn server thread: {err}")))?;

        let connection = started_rx.recv().map_err(|_| RuneBridgeError::Runtime("server thread exited before reporting startup".to_owned()))??;

        let cancel_for_close = cancel.clone();
        let ui_closed_for_close = ui_closed.clone();
        let app = app.on_display_close(move || {
            ui_closed_for_close.mark_closed();
            cancel_for_close.cancel();
        });

        let guard = BridgeGuard {
            connection,
            cancel,
            ui_closed,
            server_thread: Some(server_thread),
            picture_worker,
            _subscription: subscription,
        };

        Ok(AttachedRuneApp { app, dispatcher, guard })
    }
}

/// Active background [`AgentServer`] + capture worker guard.
///
/// Shuts down cooperatively via [`CancellationToken`], deletes `agent.json`, and joins background
/// threads when [`BridgeGuard::shutdown`] is called or when dropped.
pub struct BridgeGuard {
    connection: AgentConnectionInfo,
    cancel: CancellationToken,
    ui_closed: UiClosedState,
    server_thread: Option<JoinHandle<()>>,
    picture_worker: Option<PictureWorker>,
    _subscription: Subscription,
}

impl BridgeGuard {
    #[must_use]
    pub fn connection_info(&self) -> &AgentConnectionInfo {
        &self.connection
    }

    #[must_use]
    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    /// Cooperatively shuts down the server and capture worker and waits for clean exit.
    pub fn shutdown(mut self) {
        self.stop_now();
    }

    fn stop_now(&mut self) {
        self.ui_closed.mark_closed();
        self.cancel.cancel();
        if let Some(thread) = self.server_thread.take() {
            let _ = thread.join();
        }
        if let Some(worker) = self.picture_worker.take() {
            worker.shutdown();
        }
    }
}

impl Drop for BridgeGuard {
    fn drop(&mut self) {
        self.stop_now();
    }
}

/// A Rune [`App`] wired to a running [`AgentServer`] and [`UiThreadDispatcher`].
pub struct AttachedRuneApp<S: 'static> {
    app: App<S>,
    dispatcher: UiThreadDispatcher<S>,
    guard: BridgeGuard,
}

impl<S: 'static> AttachedRuneApp<S> {
    #[must_use]
    pub fn connection_info(&self) -> &AgentConnectionInfo {
        self.guard.connection_info()
    }

    #[must_use]
    pub fn dispatcher(&self) -> &UiThreadDispatcher<S> {
        &self.dispatcher
    }

    #[must_use]
    pub fn app_handle(&self) -> AppHandle<S> {
        self.dispatcher.handle().clone()
    }

    #[must_use]
    pub fn cancel_token(&self) -> CancellationToken {
        self.guard.cancel_token()
    }

    /// Splits out the configured [`App`] and [`BridgeGuard`] for further `App` customization.
    #[must_use]
    pub fn into_parts(self) -> (App<S>, BridgeGuard) {
        (self.app, self.guard)
    }

    /// Runs the Rune event loop until exit, then cleanly shuts down the [`AgentServer`] and
    /// removes `agent.json`.
    pub fn run(self) -> Result<(), RuneBridgeError> {
        let run_result = self.app.try_run().map_err(RuneBridgeError::App);
        self.dispatcher.close();
        self.guard.shutdown();
        run_result
    }
}

async fn wait_for_shutdown_signal(cancel: &CancellationToken) -> bool {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        let ctrl_c = tokio::signal::ctrl_c();
        tokio::pin!(ctrl_c);
        tokio::select! {
            () = cancel.cancelled() => false,
            _ = &mut ctrl_c => true,
            _ = async {
                if let Some(term) = sigterm.as_mut() {
                    let _ = term.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => true,
        }
    }

    #[cfg(not(unix))]
    {
        let ctrl_c = tokio::signal::ctrl_c();
        tokio::pin!(ctrl_c);
        tokio::select! {
            () = cancel.cancelled() => false,
            _ = &mut ctrl_c => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use rune::{App, AppSpec, el};
    use tempfile::TempDir;
    use tokio_util::sync::CancellationToken;
    use ui_sdk::{AgentBridge, Registry};

    use super::{RuneAgentBridge, wait_for_shutdown_signal};

    #[tokio::test]
    async fn wait_for_shutdown_signal_returns_false_on_cancel() {
        let cancel = CancellationToken::new();
        let cancel_clone = cancel.clone();
        let handle = tokio::spawn(async move { wait_for_shutdown_signal(&cancel_clone).await });
        tokio::time::sleep(Duration::from_millis(15)).await;
        cancel.cancel();

        let from_os_signal = tokio::time::timeout(Duration::from_millis(500), handle)
            .await
            .expect("signal waiter must exit promptly")
            .expect("join waiter");
        assert!(!from_os_signal, "cancel token firing must NOT report an OS shutdown signal");
    }

    #[tokio::test]
    async fn cancelling_bridge_guard_token_stops_server_and_cleans_agent_json_without_quitting_app() {
        let tmp = TempDir::new().expect("tempdir");
        let agent_json = tmp.path().join("window").join("agent.json");

        let registry = Registry::new();
        let bridge = AgentBridge::new(registry);
        let spec = AppSpec::new("Cancel Test", (320.0, 200.0), || (), |_, _| el());
        let app = App::new(spec);

        let quit_called = Arc::new(AtomicBool::new(false));
        let quit_flag = Arc::clone(&quit_called);

        let mut builder = RuneAgentBridge::for_data_dir(bridge, tmp.path()).with_signal_shutdown(true);
        builder.on_signal_quit = Some(Arc::new(move || {
            quit_flag.store(true, Ordering::SeqCst);
        }));

        let attached = builder.attach(app).expect("attach bridge");
        let port = attached.connection_info().port;
        assert!(agent_json.exists(), "agent.json must exist while server runs");
        assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok(), "server port must accept connections");

        let (_app, guard) = attached.into_parts();
        // Cancel the bridge token without dropping `guard` yet.
        guard.cancel_token().cancel();

        // Wait up to 2s for background server task to stop and delete `agent.json`.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while agent_json.exists() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(!agent_json.exists(), "cancelling BridgeGuard::cancel_token must remove agent.json");

        // Server socket must stop listening too.
        let mut closed = false;
        while tokio::time::Instant::now() < deadline {
            if tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err() {
                closed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(closed, "server must stop listening after cancel_token is cancelled");

        // Join background thread cleanly and confirm app quit was NEVER invoked.
        guard.shutdown();
        assert!(!quit_called.load(Ordering::SeqCst), "cancelling BridgeGuard::cancel_token must NOT call AppHandle::quit()");
    }
}
