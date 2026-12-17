# Hot-reload internals

How Whisker's dev loop reflects source edits onto a running app, as it
works today. Audience: contributors hacking on `whisker-dev-server`,
`whisker-dev-runtime`, `whisker-driver`, or the vendored
`whisker-subsecond`.

## Hot Reload and Full Reload

`whisker run` watches the user crate's `src/` (plus every workspace
path-dep `src/`). There are two reload mechanisms, with one hard rule:
**saves only ever hot-reload; a Full Reload runs only when the user
presses `R`** (formerly "Tier 1" / "Tier 2" with automatic fallback —
the fallback restarted the app mid-interaction, which cost more than
it saved).

- **Full Reload** (`R`). Full `cargo build` → re-install
  (`adb install` / `simctl install`) → relaunch. 5–30 s. Always
  correct, never preserves state. The only path that picks up
  dependency-graph changes.
- **Hot Reload** (on save, or `r` to force a patch without a change).
  Rebuild *only the changed crate* into a thin patch dylib, ship it
  over a WebSocket, and swap function pointers on-device via
  `subsecond::apply_patch`. Sub-second on a warm cache. Signals,
  scroll positions, and animation phase survive because we replace
  function bodies, not the whole binary.

The per-change decision is `decide_action(kind, has_patcher)` in
`whisker-dev-server/src/lib.rs`:

| `ChangeKind` | Action |
|---|---|
| `Other` (assets, README, …) | `Ignore` |
| `CargoToml` (also `Cargo.lock`) | `PromptFullReload` — the dep graph may have moved; a patch can't reload deps |
| `RustCode` *and* a `Patcher` is available | `HotReload` |
| `RustCode`, no `Patcher` | `PromptFullReload` |

`PromptFullReload` **does not rebuild**: it prints the reason, emits
`Event::FullReloadRequired` (the TUI keeps a persistent "press R"
banner up until a Full Reload starts), and waits. Explicit commands
arrive through `DevCommand::{HotReload, FullReload}` on the channel
the CLI wires to the `r` / `R` keys.

Change classification lives in `watcher.rs` (`Change::classify` picks
the most disruptive kind among a batch). `whisker run` defaults to
`HotPatchMode::HotReload`; `--no-hot-patch` forces `FullReloadOnly`
(every save prompts).

Hot Reload never falls back to a rebuild on its own. Failure handling:

- **Infrastructure failures prompt.** Patcher init failed, no client
  `aslr_reference` yet, a multi-crate change batch, the link failed,
  the dylib couldn't be read — each reports its reason and prompts
  for `R`. The dev loop is never killed by a transient patch glitch.
- **Compile errors just wait.** When the thin rebuild's rustc exits 1
  (`RustcRejectedCode` in `hotpatch/runner.rs`), the user's code
  doesn't compile — a Full Reload would fail with the same
  diagnostics after a much longer wait. The loop reports
  `compile error — fix the code and save again` and stays put.
- **Patcher init failure isn't permanent.** If `Patcher::initialize`
  fails at startup, the loop retries it on every subsequent
  `RustCode` change (Full Reloads run with the capture shims wired,
  so the caches it reads may have been repopulated since).

## Hot Reload pipeline, end to end

### 1. The fat build doubles as a capture pass

When `hot_patch_mode == HotReload`, the *initial* build (the one
that produces the installable artifact) runs with the capture shims
wired in (`prepare_hot_reload_capture` in `lib.rs`):

- `whisker-rustc-shim` records each relevant rustc invocation's argv to
  `<workspace>/target/.whisker/cache/rustc-args/`,
  along with the `CARGO_*` / `OUT_DIR` environment cargo set for it
  (minus `CARGO_MAKEFLAGS`, whose jobserver fds die with cargo). The
  thin rebuild replays those vars so `env!("CARGO_PKG_*")` /
  `env!("OUT_DIR")` in user code still compiles under the raw
  (cargo-less) rustc spawn. Android, iOS, and macOS builds install it
  through `RUSTC_WORKSPACE_WRAPPER`; Linux, Windows and Web, whose
  generated Cargo Host takes the user crate as a path dependency,
  through `RUSTC_WRAPPER`.
- `-C linker=whisker-linker-shim` — records each linker invocation's
  argv (keyed by output basename) to the linker-args cache, then
  forwards to the real linker.
- The envelope also adds `-Cdebug-assertions=on -Copt-level=0` and the
  export-dynamic link flag to every crate of the target triple.
  `-Csave-temps` is different: only the user crate's final link is ever
  replayed, so Android, iOS and macOS pass it to that crate alone
  (`cargo rustc -- -Csave-temps=y`) instead of leaving every
  dependency's intermediates on disk. Linux, Windows and Web, which
  build the user crate as a dependency of the generated host, keep it in
  `RUSTFLAGS`. The dev-server's own iOS compile runs inside the same
  envelope as xcodebuild's Build Phase, so the two share one set of
  dependency artifacts.

On iOS, when the generated Xcode project and the local Swift packages it
references are unchanged since the last successful xcodebuild,
`installer.rs` skips xcodebuild and re-embeds and re-signs the freshly
built framework instead (`ios_native_cache.rs`;
`WHISKER_NO_NATIVE_CACHE=1` always runs xcodebuild).

After that build completes the caches are populated, and
`Patcher::initialize` (`hotpatch/patcher.rs`) reads them plus the
original on-device binary's symbol table (`HotpatchModuleCache`).
Initialization is non-fatal: failure logs a warning, saves prompt for
Full Reloads, and the init is retried on later changes.

The shims are `[[bin]]` targets of the `whisker-cli` package, resolved
by `hotpatch/shim_paths.rs::resolve_shim_paths` in this order:

1. **Beside the running `whisker` binary** (`current_exe()`'s dir).
   `cargo install whisker-cli` drops all three bins into `~/.cargo/bin`
   together, so crates.io users resolve here with no workspace build.
2. **`<target>/debug/`** (`CARGO_TARGET_DIR` if set, else
   `<workspace>/target`).
3. **Build them** — `cargo build -p whisker-cli --bin whisker-rustc-shim
   --bin whisker-linker-shim`, then re-check. Only meaningful in-workspace.

### 2. Thin rebuild → patch dylib

On a `RustCode` change, `Patcher::build_patch(aslr_reference, crate_key)`
runs:

1. **`rustc --emit=obj`** for the changed crate, replaying its captured
   rustc args (`thin_build::build_obj_plan` + `run_obj_plan`) with
   `-C codegen-units=256`, so an edit re-runs LLVM only for the units
   it touches. This yields one `.o` per codegen unit, which together
   still contain every `pub fn`'s mangled symbol —
   object files are pre-link, so dead-code elimination and cdylib
   symbol stripping haven't run yet. (Going through cargo's `cdylib`
   path here would silently drop every mangled `pub fn`; that's why the
   pipeline drives `rustc`/the linker directly.)
2. **Stub object synthesis** (`stub_object`, Option B / Dioxus-style).
   For each undefined symbol the patch references, a tiny stub (ARM64
   or x86-64, chosen from the original binary) defines a trampoline to that symbol's *live runtime address* in
   the host, computed from the host's static address plus the ASLR
   slide (`aslr_reference - cache.aslr_reference`). The stub bytes are
   cached per-session keyed by the FNV-1a hash of the needed-symbol set,
   so body-only edits reuse them. On Android the host `.so` is
   also added to the link line as a `DT_NEEDED` fallback for the
   non-Text symbols the weak stubs don't cover (thread-locals, statics).
   A Linux Host is a program, which can't be a link input: its exported
   symbols resolve from the loader's global scope instead.
3. **Explicit link** (`build_link_plan` + `run_link_plan`) of the thin
   objects (+ stub + extras) into a patch dylib, replaying the captured
   linker args. On macOS, `_whisker_aslr_anchor` is force-exported so
   subsecond's `dlsym(patch, …)` resolves. A patch for a Linux program
   is linked `-Bsymbolic`: the program's own exports precede the patch
   in lookup order, so an unbound call between two patched functions
   would reach the old code. On Windows the line is rebuilt for
   `link.exe` (`msvc::build_link_plan`) as a DLL that keeps only the
   system import libraries: a PE image resolves nothing against the
   program that loads it, so every Host function comes from the stubs,
   and so does the `__imp_` pointer through which MSVC code reads
   another crate's `static`.
4. **JumpTable construction** (`symbol_table` + `cache` +
   `build_jump_table`). Parse the patch dylib's symbols with the
   `object` crate, diff against the cached original, and emit a
   `subsecond_types::JumpTable` of `old_addr → new_addr` pairs.

Sub-crate patches (`crate_key != user crate`) additionally rebuild the
*user* crate's objects and link them in, because the user crate carries the
`whisker_aslr_anchor` symbol subsecond needs in the patch dylib's
`.dynsym`.

### 3. Wire format and device-side handshake

The patch is broadcast over the WebSocket at `ws://<bind>/whisker-dev`.
Connection direction is **device → host**: the on-device
`whisker-dev-runtime` dials the host's `whisker run`. The connection is
first authenticated (see [Dev-session security model](#dev-session-security-model));
every message after that travels in an authenticated envelope.

A patch envelope's payload is:

```text
[8 bytes: u64 BE — JSON header length]
[N bytes:        JSON header { "kind": "patch", "table": {...} }]
[rest:           raw patch dylib bytes (no encoding) ]
```

No base64 — the dylib ships verbatim (~tens of KB). The JumpTable's
`map` is serialized as an array of `[old, new]` pairs (JSON object keys
can only be strings, which round-trips badly through the custom
`u64`-keyed `AddressMap`); both sides share that adapter
(`server::wire_jump_table` ↔ `hot_reload::deserialize_jump_table`).

Once authenticated, the device sends a `hello` message:

```json
{ "kind": "hello", "aslr_reference": <u64> }
```

The `aslr_reference` is the device's `subsecond::aslr_reference()` —
the runtime address of the `whisker_aslr_anchor` symbol. The server
stashes it for the active development client so the patcher can compute
the ASLR slide and bake host runtime addresses into the stub objects.

**Why the handshake is needed.** The stub-asm approach (Option B)
resolves every host symbol the patch references at *build* time, baking
absolute runtime addresses into trampolines, rather than relying on
`dlopen`-time symbol resolution against the host. That only works if the
host knows the device's live load base — which is exactly
`aslr_reference`. Until a client reports its `aslr_reference`,
`lib.rs::run` withholds Hot Reload and prompts for a Full Reload. The value is
cleared on disconnect, because reusing a dead process's slide for the
next process would stamp trampolines against meaningless addresses and
crash the device.

### 4. Runtime materialises, coordinates, and applies

`whisker-dev-runtime/src/hot_reload.rs::handle_patch_frame`:

1. Parse the frame, write the dylib bytes to a fresh owner-only
   `whisker-patch-<random hex>/` directory under a writable, dlopen-able
   base (`/data/data/<pkg>/cache/` on Android, `$TMPDIR` elsewhere), and
   rewrite `table.lib` to that local path. The file is created
   exclusively, so another process cannot pre-place or swap it.
2. Publish the JumpTable as a monotonically numbered generation in the
   process-wide coordinator. A bounded history ensures multiple
   `WhiskerView` instances can each observe every patch.
3. Wake every registered runtime through its own `RuntimeWakeHandle`.

At the beginning of the next Host-driven runtime transaction,
`NativeHotReload::apply` polls that runtime's subscription. The coordinator
serialises `subsecond::apply_patch`, so the process-wide function table is
updated once even when an app owns multiple runtime instances. Each runtime
then independently calls `RuntimeInstance::remount_changed_components`, which
remounts only the components whose source changed (see below). Structural
edits (new elements, new signals) therefore reflect in every mounted tree.
State local to a remounted component is lost; state above the remount point
and in unchanged components survives.

Android and iOS call this safe point from `MobileRuntime::tick` through the
`NativeHotReload` adapter. The receiver thread never enters a runtime and
never applies code while a `subsecond::call` frame is active.

### Selecting what to remount

A patch recompiles the whole user crate, so its jump table maps *every*
function in it — the patched-function list cannot tell which component the
edit touched. Instead, `#[component]` bakes `fnv1a64` of the component fn's
tokens into a generated `__whisker_body_hash`, read through subsecond
dispatch like the props hash below. Each mount site records the value it was
built from; after a patch, `remount_changed_components` re-reads it for every
live site and remounts the ones whose value moved. A changed site whose
ancestor also changed is left to the ancestor's remount.

Two supporting pieces make the selection hold across patches:

- **Parent recording.** A site learns its parent and anchor when its body root
  is attached. `render!` builds all siblings before attaching any of them, so
  pending mounts are a list keyed by body root, not a single slot. A component
  whose body is exactly another component shares that component's root, so one
  attach finalises both sites, and remounting the inner one moves the outer
  site to the new root.
- **Forwarding earlier patches.** Components mounted after a patch run code
  from that patch dylib, and their stored hash getters and body closures hold
  that dylib's addresses. Each jump table only maps original addresses, so the
  fork's `commit_patch` also maps every address an earlier patch introduced to
  the newest version of the same original function.

### Full remount — Hot Reload's escalation path

Hot Reload has two runtime reflection strategies: the per-component
remount above (state above the remount point survives), and a **full
remount** (everything resets). Both are Hot Reload — same patch
wire format, same sub-second apply, no reinstall — the choice is made
per patch, inside each runtime, after `apply_patch`.

Per-component remount re-runs `#[component]` bodies, never `app()`
itself (outside the root fallback, `app_fn` runs only at initial mount). Two patch shapes therefore
used to apply without rendering: an edit to the `app()` body (top-level
`provide_context` values, which root component is mounted), and a patch
in an app with no top-level `#[component]` at all (no mount site to
remount). `NativeHotReload::apply` escalates
those to a full re-run:

- `#[whisker::main]` bakes an FNV-1a hash of the app fn's tokens into
  a generated `__whisker_app_body_hash` fn, read through the same
  subsecond dispatch as the app body (`call_app_hash`). After a patch,
  a changed value means the user edited `app()` itself.
- `remount_changed_components` returns `RemountStats`; `remounted == 0`
  means no mounted component can reflect the patch — the edit touched
  no component body (a helper function, a type, a constant), or only
  the application's root component, which has no parent to remount
  into — and `layout_changed > 0` means the props-layout gate below
  refused one or more sites.

### The props-layout gate

A remount re-runs the site's *stored* body closure (created at mount
time, possibly by pre-patch code) and relies on subsecond dispatch to
land in the patched inner body. That transmutes the stored closure's
captured environment into what the new code expects — sound only if
the capture layout didn't move. Two guards make it sound:

- **Forced captures.** The `#[component]` macro pins the inner
  closure's environment to *all* props (a `let _ = (&a, &b, …)` at
  the top of the dispatched closure), so the layout is a function of
  the props signature alone — not of which props the body happens to
  reference this week.
- **Layout hash.** The macro bakes `fnv1a64(props signature tokens)`
  into a generated `__whisker_props_hash` fn, folding in each prop
  type's `size_of`/`align_of` at runtime (so a change to a prop
  type's *definition* — struct fields behind an unchanged signature —
  also shifts the patch's value). The mount records the value; after
  a patch, the remount re-reads it through dispatch and
  **refuses** any site whose value moved, reporting it in
  `RemountStats::layout_changed`. The native adapter escalates those to a
  full remount, where fresh patched code rebuilds all props from
  scratch.

Residual gap: a prop type whose definition changes without moving its
size or alignment (e.g. two `u32` fields swapped) still slips through
the hash. The signature-token part catches renames/retypes at the
declaration; byte-identical-layout semantic swaps are on the user.

Either condition calls `RuntimeInstance::remount_root`: dispose the current
application owner (contexts, signals, effects, and descendants cascade),
invoke the retained app function under a fresh owner, and replace the root
tree in the existing runtime instance. All reactive state is lost by design,
but the process, Host surface, and dev-session WebSocket survive, so it is
still sub-second rather than a Full Reload reinstall.

The vendored `whisker-subsecond` (`[lib] name = "subsecond"`,
`crates/whisker-subsecond/`) is a fork of Dioxus's subsecond 0.7.9. It
forwards earlier patches' addresses (see "Selecting what to remount"),
and upstream anchors its ASLR-slide lookup on
`dlsym(RTLD_DEFAULT, "main")`, which is ambiguous in Whisker's
dylib-based Android runtime (multiple `main` symbols can coexist in one
linker namespace). The fork anchors on the unique `whisker_aslr_anchor`
symbol that `#[whisker::main]` emits (`whisker-macros/src/lib.rs`:
`#[no_mangle] pub extern "C" fn whisker_aslr_anchor() -> c_int { 0 }`).

## Why dylib, not cdylib or staticlib

The user crate is built as a Rust **`dylib`** (still a `.so` on Android,
`.dylib` on iOS), not `cdylib` and not `staticlib`:

- **`cdylib` strips symbols.** rustc unconditionally injects
  `-Wl,--exclude-libs,ALL` for `cdylib`, which removes every mangled
  Rust symbol from `.dynsym` (a cdylib is meant to expose only its
  `#[no_mangle] extern "C"` C-ABI surface). subsecond resolves patch
  references against the host's *dynamic* symbol table, so it needs
  those mangled symbols present. Switching `cdylib → dylib` took the
  hello-world `.dynsym` from ~175 entries to ~2000.
- **`staticlib` has no `.dynsym` at all.** subsecond's whole model —
  `apply_patch` rewriting host fn pointers and the patch dylib
  resolving symbols against the host — requires a real dynamic symbol
  table. A static archive can't provide one.

One side effect of the `dylib` switch: rustc auto-generates a
version-script that localizes the C++ bridge's JNI exports (`Java_*`,
`JNI_OnLoad`). `whisker-build/src/android.rs::cargo_build_dylib` passes
a second `--version-script` listing those names in `global:`; lld unions
multiple anonymous version-scripts additively, re-exporting them.
`whisker-driver-sys/build.rs` no longer emits the old
`rustc-link-arg-cdylib` directives (silently dropped for non-cdylib
consumers).

## Dev-session security model

The patch channel `dlopen`s whatever bytes it receives, so only the app
launched by the current `whisker run` session may receive patches, and
only from that session's server. The shared protocol lives in
[`whisker-dev-protocol`](../crates/whisker-dev-protocol/src/lib.rs); the
server and the runtime own the sockets.

- **Loopback bind by default.** `whisker run --bind` defaults to
  `127.0.0.1:9876`. On Android the device reaches the host through
  `adb reverse tcp:9876 tcp:<dev_port>` (set up by the installer); the
  app reads `WHISKER_DEV_ADDR` or falls back to `127.0.0.1:9876`.
- **Request origin policy.** `server.rs::validate_request` runs before
  the static files and the WebSocket handler and answers `403` unless:
  - `Host` names the bound IP and port, or `localhost` with the bound
    port for a loopback or wildcard bind. DNS names, including mDNS names
    such as `mac.local`, are refused so DNS rebinding cannot reach the
    server; a portless `Host` means port 80.
  - `Origin`, when present, is exactly `http://<Host>`. Pages served over
    `https` (and so `wss` sockets), opaque `null` origins and every other
    origin are refused.
  - A WebSocket upgrade without `Origin` comes from a native client, which
    is allowed only when the session has a secret.

  Android requests arrive with the device-side `Host` `127.0.0.1:9876`
  whatever `--bind` says, because the app always dials that address
  through `adb reverse`. For the Android target `whisker run` sets
  `Config::forwarded_authorities` to `127.0.0.1:9876` and
  `localhost:9876` (`ANDROID_DEVICE_PORT`), which the server accepts in
  addition to the bound authority when bound to a loopback or wildcard
  address. They are an IP literal and `localhost`, so they do not let an
  attacker-controlled name through. A LAN-IP bind gets no forwarded
  authority; `adb reverse` cannot reach it anyway.
- **Per-session secret.** `whisker run` generates a 32-hex-character
  secret (128 bits from the operating-system CSPRNG,
  `whisker_dev_protocol::generate_secret`) for every native target and
  delivers it out of band:
  - **iOS Simulator / host:** the `WHISKER_DEV_TOKEN` env var, set via
    `SIMCTL_CHILD_WHISKER_DEV_TOKEN` (the `SIMCTL_CHILD_<NAME>`
    convention surfaces `<NAME>` inside the launched app).
  - **Android:** the `debug.whisker_dev_token` system property, set
    with `adb shell setprop` and verified with `getprop` (the app process
    doesn't inherit adb-set env vars). `whisker-dev-runtime` reads it via
    `__system_property_get`.

  On Android, both the `adb reverse` and the property must succeed
  before every launch, including relaunches without a reinstall;
  otherwise the launch fails. Without randomness the CLI refuses to start
  instead of using a guessable secret.
- **Mutual authentication.** The secret never crosses the wire. The app
  sends a challenge with a fresh 256-bit nonce; the server answers with
  its own nonce and an HMAC-SHA256 proof over both nonces; the app checks
  that proof before sending its own. Proofs use separate server and
  client domains, so neither can be reflected. A substituted server
  therefore learns nothing about the app: no ASLR reference, logs, or
  traces are sent before the server is verified. Handshake messages are
  at most 4 KiB and skip WebSocket ping/pong frames, and either side
  drops a connection that hasn't authenticated within five seconds.
- **Authenticated envelopes.** Every later message is
  `[version:1][kind:1][sequence:u64 BE][payload][HMAC:32]`. Kind 1 carries
  a patch, kind 2 UTF-8 JSON (hello, logs, traces, control). The tag
  covers the direction, both nonces, and every preceding byte, and each
  direction must use the next sequence number without wrapping.
  Modified, replayed, reordered, reflected, and cross-session envelopes
  close the connection before patch metadata is parsed or a library is
  written.
- **Bounded reads.** An envelope is at most 256 MiB; text payloads and
  patch metadata at most 1 MiB. The server caps every client message at
  1 MiB plus the envelope overhead, because clients never send patches.
  The runtime reads at most 8 KiB, enough for the HTTP upgrade response
  and the server proof, until the server is authenticated; the server
  sends nothing between its proof and accepting the client's, so that
  cap is lifted with nothing buffered past it. A patch that doesn't fit
  one envelope is dropped with a warning and needs a Full Reload.
- **Browsers only get WebAssembly.** The Web target runs without a
  secret in browser-only, same-origin mode: only a page served by the
  dev server itself can open the socket, and native clients, which send
  no `Origin`, are refused at the upgrade. Clients of a secret-less
  server receive reload requests and side modules that pass `wasmparser`
  validation (`PatchSender::send_web`), never native libraries. Their
  `hello` cannot set the stored `aslr_reference`; the server records `0`,
  since the web patcher needs the handshake but not a slide. Native hot
  patching therefore always requires a secret.
- **Visible failures.** There is no version negotiation: a CLI and a
  runtime built from different protocol versions fail the handshake. The
  runtime writes the reason (stale secret, version mismatch, timeout,
  protocol violation) to stderr, once per distinct reason, which reaches
  logcat or the system log; an unreachable server is not reported. The
  server shows rejected handshakes as warnings, also once per reason.

HMAC authenticates the connection but does not encrypt it. The
operating system's debug transport and the provisioned secret are
trusted: anyone who can read the Android debug property can impersonate
that session's server or app.

Device log lines and stream names pass through `strip_controls` before
reaching the TUI or plain terminal output: C0, DEL and C1 controls and
bidirectional formatting characters are removed, and tabs are kept in
the line.

## On-screen status badge

A Hot Reload build draws a small badge in the bottom-left corner of the
app, so the state of the patch channel is visible without the terminal:

| Badge | Meaning |
|---|---|
| green `hot reload ready` | authenticated to `whisker run`, no patch applied yet |
| green `hot reload #N` | `N` patches applied in this process |
| grey `hot reload offline` | nothing answers at the development address |
| red `hot reload off: not launched by whisker run` | the process has no session secret |
| red `hot reload rejected` | the server refused this app (another session's secret, or a protocol error) |
| red `… · patch failed` | the latest patch could not be staged or applied |

The receiver and `apply_pending_patch` publish those states through
`whisker_dev_runtime::status`. On native Hosts
`whisker::__main_runtime::call_user_app` appends the badge to the element the
application returns (`whisker::dev_indicator`), so one implementation serves
Android, iOS, macOS, Linux and Windows and a root remount rebuilds it. It is
an absolutely positioned child that ignores pointer events: the root keeps
its viewport sizing and taps pass through. A root that takes no element
children shows no badge. On Web the development bootstrap `whisker run`
injects into `index.html` draws the same badge as a DOM element; the Web
Host reports each patch's outcome to it with a `whisker-hot-patch-applied`
or `whisker-hot-patch-failed` window event once the patch has committed.

Both exist only under the `hot-reload` feature, which `whisker run` enables
and release builds never do (see [Release environment boundary](#release-environment-boundary)).

`whisker run`'s plain output reports the same link from the host side: a
`server  ws://… · N client(s)` line on every connect and disconnect.

## Known boundaries

- **iOS hardware is unsupported** for Hot Reload: `mmap(PROT_WRITE |
  PROT_EXEC)` is blocked by Apple's W^X policy, so `apply_patch` can't
  run. Targets are macOS, Linux, Windows, Android, and the iOS Simulator.
- **Windows reads symbols from PDBs.** A PE image has no symbol table, so
  the capture build links with `/EXPORT:whisker_aslr_anchor`, `/OPT:NOREF`
  and `/INCREMENTAL:NO`, and both the program and each patch DLL are read
  through their PDBs.
- **Web patches WebAssembly side modules.** `whisker run web` owns the Cargo,
  wasm-bindgen, static-server, and WebSocket loop. Rust edits are compiled as
  PIC side modules and applied through subsecond's indirect function table;
  explicit Full Reloads rebuild and reload the browser document.
- **`Cargo.toml` / `Cargo.lock` edits** always need a Full Reload —
  the patcher can't reload dependencies.
- **Multi-crate change batches** can't be expressed as a single patch
  (one crate per patch), so they prompt for a Full Reload.
- **Per-component remount loses local state.** A patch that changes a
  component's source re-mounts it; signals owned by that component
  reset. State held above the remount point (context, parent signals)
  and in unchanged components survives.
- **Edits outside component bodies remount the root.** Changing a helper
  function, type, or constant leaves every component hash unchanged, and
  editing the application's root component has no parent to remount into;
  both fall back to a full remount, which resets all state.

## Compiler environment capture

Thin rebuild capture persists only Cargo package metadata, crate and binary names,
manifest paths, the Cargo executable, and OUT_DIR. Registry configuration,
authentication tokens, arbitrary CARGO_* variables, and jobserver descriptors
are excluded. Do not use secret environment variables as compile-time app data.

## Release environment boundary

Release archive and Gradle launch commands remove `WHISKER_FEATURES` from their
environment. The generated Xcode script and the Gradle Rust build task also ignore
and remove that variable for Release builds, including IDE builds using a reused
Gradle daemon. Explicit application Cargo features remain application configuration;
this boundary prevents the development CLI's environment injection from carrying
hot-reload into release builds.
