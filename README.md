# ui-sdk

Headless Rust UI state machines, a semantic component registry, and a localhost HTTP agent bridge, with optional Rune / `rune-kit` bindings.

## Crates

- **`crates/ui-sdk`** (`ui-sdk`): Pure Rust with zero GUI or GPU dependencies. Provides the semantic `Registry`, `AgentBridge`, `AgentServer`, safety policies (`confirm`, `secret`, `hidden`, ancestor inheritance), and headless behaviors (`ConfirmController`, `Dialog`, `Menu`, `Popover`, `Collapsible`, `Tabs`, `Switch`, `RadioGroup`, `ToggleGroup`, `SegmentedControl`, `Select`, `Autocomplete`, `NumberInput`, `OtpInput`, `WorkAction`, `VirtualList`, `Meter`, `Progress`, `ToastQueue`).
- **`crates/ui-sdk-rune`** (`ui-sdk-rune`): Thin `rune` and `rune-kit` widget wrappers, UI-thread dispatch (`UiThreadDispatcher`), offscreen PNG capture (`OffscreenCapturer`), and a live `RuneAgentBridge` + `demo` binary.

## Agent Bridge Protocol

`AgentServer` binds `127.0.0.1:0`, writes `{ "port", "token" }` atomically to `agent.json` (`0600` on Unix), and removes it on cooperative shutdown or drop. Requests require `POST` with `Authorization: Bearer <token>` and a JSON body up to 1 MiB.

| Endpoint | Purpose |
| --- | --- |
| `POST /snapshot` | Lists visible components (capped at 100, preserving open overlays) plus retired `offPage` state. |
| `POST /query` | Searches by `text`, `within`, or `kind` without opening closed popups. |
| `POST /act` | Executes steps sequentially under `ChangeSource::Agent`, auto-revealing closed disclosures, settling the UI after each step, and returns per-step diffs, `appeared`, and updated `values`. |
| `POST /changes` | Drains buffered human-originated changes (`ChangeSource::Agent` excluded). |
| `POST /tools` | Returns JSON Schema tool definitions (`snapshot`, `act`, `query`). |
| `POST /call` | Optional host RPC handler (`{ "name", "input" }`). |
| `POST /picture` | Optional PNG capture handler writing to an absolute `.png` path. |

`act` steps, `snapshot`, and `query` wait for the bridge's settle hook (`AgentBridge::set_settle`) so a step sees the page the previous one produced. `RuneAgentBridge` installs one that runs the `with_sync` hook on the UI thread, and `with_settle_until` adds an app readiness check (for example, no page load in flight), capped at `SETTLE_LIMIT`.

An open `Dialog` or `ConfirmController` is a modal layer: the most recently opened one makes every component outside its subtree inert to agents, as a browser's modal dialog does. Register a dialog's controls as its children (`register_child`) so they stay reachable; `Dialog::with_modal(false)` opts out.

## Safety Gates

Policies (`AgentPolicy`) attach to components, individual buttons/menu items, or parent container scopes (`ScopeHandle`) and propagate monotonically from ancestors:

- **`hidden`**: Excluded from `snapshot`, `query`, `changes`, and `act`. Never auto-revealed.
- **`secret`**: Non-empty values, queries, errors, and non-boolean results are redacted to `"[redacted]"`. `PasswordFieldModel` and `OtpInput` enforce `secret: true` at the type level.
- **`confirm`**: Blocked by default (`Needs a person`) unless an `AllowFn` gate approves the action; registration, visibility, revision, disabled state, and policy are re-verified after awaiting approval.

## Running the Demo

```bash
cargo run -p ui-sdk-rune --bin demo -- --data-dir /tmp/ui-sdk-demo
```

Environment variables: `UI_SDK_DATA_DIR` (checked first, overridden by `--data-dir`). Pass `--allow-confirm` to permit `confirm`-marked controls without interactive approval.

## Using `ui-sdk` and `ui-sdk-rune` in Another Workspace

Repository: [https://github.com/JacKane21/ui-sdk-rs](https://github.com/JacKane21/ui-sdk-rs)

```toml
ui-sdk = { git = "https://github.com/JacKane21/ui-sdk-rs" }
ui-sdk-rune = { git = "https://github.com/JacKane21/ui-sdk-rs" }
```

`ui-sdk-rune` depends on git revisions of `rune` and `rune-kit` that patch several upstream crates. Consumers outside this workspace must copy the `[patch.crates-io]` block from this workspace's root `Cargo.toml` into their own workspace root `Cargo.toml`. Pure-Rust consumers of `ui-sdk` need no patches.

## Development Checks

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --lib --bins -- -D clippy::unwrap_used -D clippy::expect_used -D clippy::panic -D warnings
cargo test -p ui-sdk
cargo test --workspace
```

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
