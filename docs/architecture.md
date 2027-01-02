# Whisker architecture

Whisker is a UI framework for writing applications in Rust. Its **shared
Runtime** executes application code and determines the UI's structure, styles,
and layout. A **Host** connects that Runtime to a particular platform: it owns
the window and event loop, measures platform content, and draws the UI.

**Runtime and Host are separated by responsibility, not by language or thread.**
The Web and Linux Hosts are also written in Rust. On each platform, the Host
calls into the Runtime on its UI thread, and the Runtime calls back into Host
services when it needs measurement or presentation.

This document explains that division, follows an update through the system,
and points to the code that owns each part. For building and running an
example, start with [CONTRIBUTING.md](../CONTRIBUTING.md).

## The Runtime–Host boundary

Here, **Runtime** means the shared execution and UI implementation, including
`whisker-runtime`, `whisker-engine`, `whisker-style`, and `whisker-layout`.
The crate named `whisker-runtime` supplies reactivity and orchestration; it
delegates scene management and layout to the other crates inside this boundary.

```mermaid
flowchart TB
    App["Application: components, signals, event handlers"]
    subgraph Shared["Shared Runtime — platform-independent UI rules and state"]
        Runtime["whisker-runtime: reactivity, lifecycle, events, tasks"]
        Engine["whisker-engine: scene and frame production"]
        Layout["whisker-style / whisker-layout: styles and Taffy geometry"]
        Runtime --> Engine
        Engine --> Layout
        Layout --> Engine
    end
    subgraph Platform["Host — platform implementation"]
        Loop["Window, UI event loop, input"]
        Services["Text measurement, presentation, native resources"]
    end

    Runtime -->|"runs"| App
    App -->|"state and element changes"| Runtime
    Loop -->|"lifecycle, input, frame callbacks"| Runtime
    Runtime -->|"request a frame"| Loop
    Engine -->|"measurement requests and frame packets"| Services
    Services -->|"measurements and acceptance results"| Engine
```

### Who decides what

| Concern | Shared Runtime | Host |
|---|---|---|
| Application state | Owns signals, effects, component scopes, and Rust event handlers | Delivers external events to the mounted instance |
| UI structure | Decides which elements exist, their hierarchy, and their properties | Creates the platform objects needed to represent those elements |
| Layout | Resolves styles and computes box sizes and positions with Taffy | Supplies viewport metrics and intrinsic content measurements; applies the computed geometry |
| Text | Supplies text, resolved text style, and measurement constraints | Shapes and measures text using its font system, then draws it |
| Frames | Tracks pending work, advances shared animations, and produces frame packets | Owns the clock and event loop; schedules callbacks and presents accepted frames |
| Input | Routes shared events and runs application callbacks | Receives OS/browser input and translates it into the shared model |
| Scrolling | Owns scroll content layout, List virtualization, and application scroll commands | Executes scrolling, including platform physics, and reports the actual offset |
| Native services | Dispatches module calls and delivers results to application code | Implements the service and owns its native objects and resources |

For example, the Host answers “how large is this text under these constraints?”
The Runtime uses that answer to decide where the text and its siblings belong.
The Host then draws those boxes. Measuring a leaf is a Host responsibility;
laying out the application tree is a Runtime responsibility.

On Android, queued module events are delivered before each frame is laid out,
so initial safe-area notifications are applied before presentation. The
safe-area object also sends the current window insets from its constructor, which
are applied before Rust receives the object; screens mounted during a frame do not
have to wait for an event-loop turn to reserve space for system bars and display
cutouts.

### What crosses the boundary

| Initiator → receiver | Request | Result or later notification |
|---|---|---|
| Host → Runtime | Mount, pause, resume, unmount, or deliver input | Runtime lifecycle and application state are updated |
| Host → Runtime | `RuntimeInstance::drive_frame` with time and viewport metrics | Frame work completes; the Runtime indicates whether more work is needed |
| Runtime → Host | `RuntimeWakeHandle::wake` | The Host schedules a UI callback; this does not execute a frame on the caller's thread |
| Runtime → Host | `MeasurementProvider::measure_batch` | Measurements, or deferred completion through `measurement_ready` |
| Runtime → Host | `FrameSink::present` with a `FramePacket` | Acceptance, a snapshot request, or an error |
| Runtime → Host | A module function call or element command | A return value, async completion, or subsequent module/element event |

`MeasurementProvider` and `FrameSink` are interfaces defined by the shared
crates and implemented by Hosts. Their location in `whisker-engine` describes
what the Runtime needs; the platform implementation performs the actual work.

During `drive_frame`, the Runtime can call the Host's measurement and
presentation interfaces before returning to the Host event loop. These are
cooperating parts of one application, not separate processes or dedicated
threads. The Host owns each window's lifetime and initiates lifecycle
transitions; the Runtime implements what those transitions do to UI state.

Android, iOS, and macOS carry these interactions through the mobile FFI Driver.
Web and Linux use Rust calls directly. The Driver adapts the boundary; it
does not take over layout, scheduling policy, or platform drawing.

While its view is hidden or the app is inactive, the Android and iOS Host
keeps processing native events and task wakes without measuring or presenting
the scene. Keeping the process alive in the background still needs the
platform's own mechanism, such as an iOS background mode or an Android
foreground service.

All windows of a process share one Runtime. Detaching a view pauses only the
components of its window. While no window is on screen, the platform's event loop
drives the Runtime, so its tasks go on.

### Shared UI terms

A few terms recur throughout the implementation:

- **Retained** means that state survives between frames. The engine keeps the
  element descriptions and layout tree; it updates them when something changes.
- A **surface** is one UI tree with a viewport and a destination for its frames.
  The viewport supplies the available width, height, and display scale.
- A **frame packet** describes changes the Host should apply, such as creating
  an element, moving a box, changing text, or releasing a resource. It contains
  semantic operations, not a screenshot or a list of GPU instructions.

There is no virtual-DOM comparison of a freshly rendered application tree on
every update. Reactive dependencies identify which expressions need to run;
the engine collects the resulting element changes for presentation.

## From a tap to an updated screen

Consider a button that increments a signal displayed by a `Text` element.

1. **The Host receives input.** It translates platform input into the shared
   event model. The runtime resolves the target and invokes the Rust handler.
2. **The handler changes the signal.** Expressions that read that signal become
   eligible to run again. The runtime's wake handle asks the Host to schedule
   work on its UI event loop.
3. **The runtime applies reactive updates.** During a frame callback it advances
   animations, runs ready tasks, and flushes reactive work. A text binding emits
   a text change; it does not rebuild the entire application.
4. **The engine updates layout where needed.** A text change may affect its
   size. The layout layer calculates boxes, asking the Host for intrinsic
   measurements when necessary. Changes that affect only paint need not trigger
   a new box-layout calculation.
5. **The Host applies the frame.** The engine sends the resulting changes to the
   Host, which updates its retained views, DOM nodes, or drawing data. The engine
   advances its accepted frame revision after the Host accepts the packet.

Input handlers can flush some work during event delivery as well. The frame
callback is where ready work, layout, and presentation are brought together;
it is not the only entry point into the runtime.

An initial mount needs a full scene snapshot. Later frames usually contain
only changes. If the Host cannot apply a delta to its current revision, it can
request a new snapshot. Revision tracking keeps the producer and receiver from
silently continuing with different trees.

## Layout and drawing are separate jobs

[`whisker-style`](../crates/whisker-style/src/lib.rs) defines the shared style
values. [`whisker-layout`](../crates/whisker-layout/src/lib.rs) translates layout
inputs into a retained [Taffy](../crates/whisker-layout/Cargo.toml) tree and
calculates element sizes and positions. The tree has an internal root sized to
the viewport, so the application's root participates in ordinary flex layout.

Layout uses logical pixels or points. The Host handles conversion to physical
pixels and the platform's drawing APIs. Even on Web, Rust calculates the box
geometry; the browser Host positions DOM nodes using those results.

Some sizes depend on platform content. For example, Rust can constrain a text
box to a particular width, but the Host knows how its fonts shape and wrap the
text. The engine batches these measurement requests through
[`MeasurementProvider`](../crates/whisker-engine/src/layout.rs), validates the
responses, and continues layout. Measurement results can be reused while their
inputs remain valid; deferred results can request another frame when ready.

[`FrameSink`](../crates/whisker-engine/src/recording.rs) is the other main
Rust-facing boundary: it receives a complete frame packet for presentation.
The shared [`whisker-protocol`](../crates/whisker-protocol/src/lib.rs) defines
frame, measurement, input, resource, and capability types. Platform drawing
objects and Taffy's internal types do not become part of that contract.

This separation lets the platforms share layout rules while using their own
text and rendering systems. It does not promise identical font rasterization
or native scroll physics across platforms.

## State, ownership, and threads

UI state exists on both sides of the boundary. The Host retains a platform
representation of the scene, not the application's reactive state:

| Structure | Owner | Purpose |
|---|---|---|
| Reactive owner tree | Runtime (`whisker-runtime`) | Owns signals, effects, and cleanup; determines their lifetime |
| Element tree and scene | Runtime (`whisker-runtime` and `whisker-engine`) | Retains UI hierarchy, properties, styles, and event targets |
| Layout tree | Runtime (`whisker-layout`) | Retains box constraints, cached calculations, and geometry |
| Presentation state | Host | Retains native views, DOM nodes, drawing data, and resources for the accepted scene |

An `Element` is a small handle into the current runtime, not an owned native
view. Likewise, copying a signal handle does not extend the life of its owner.
When an owner is disposed, code must no longer read its signals. Pausing an
owner is different: it retains state for later resumption, which the router
uses for off-screen navigation entries. See [reactivity-design.md](reactivity-design.md)
for the lifetime and scheduling rules.

The implementation separates three responsibilities inside the runtime:

- [`RuntimeContext`](../crates/whisker-runtime/src/runtime_context.rs) contains
  the instance's reactive, task, and other runtime-local state. Entering it
  makes that state available to the APIs running on the UI thread.
- [`RuntimeInstance`](../crates/whisker-runtime/src/runtime_instance.rs) implements
  mounting, pausing, resuming, unmounting, event delivery, and frame driving
  when called by the Host.
- [`SurfaceRuntime`](../crates/whisker-runtime/src/surface_runtime.rs) connects
  element operations to the retained scene and layout engine.

UI code runs on a Host-owned UI thread. Local async tasks are polled there;
waking a task from another thread requests a UI callback rather than polling
UI code on the worker. Blocking work runs on a worker thread pool and returns
its result to the UI task. A `RuntimeDispatcher` provides an instance-specific
way to post work back to that thread.

Thread placement alone is not enough to call a native module. Module dispatch
also needs the active runtime's module Host binding. Worker code must not
assume it can use signals or native module APIs just because it has copied a
handle. The relevant boundaries are in
[`task.rs`](../crates/whisker-runtime/src/task.rs),
[`dispatch.rs`](../crates/whisker-runtime/src/dispatch.rs), and
[`module`](../crates/whisker-runtime/src/module.rs).

## What each Host implements

All Hosts implement the shared measurement, presentation, and input contracts.
They differ in how they connect to the operating system or browser.

| Host | Runtime connection | Platform work |
|---|---|---|
| [Android](../platforms/android/runtime/) | Kotlin/JNI and the mobile FFI Driver | Android views, frame callbacks, text measurement, drawing, and native modules |
| [iOS](../platforms/ios/) | Swift and the mobile FFI Driver | UIKit views, frame callbacks, text measurement, drawing, and native modules |
| [macOS](../platforms/ios/) | Swift and the mobile FFI Driver | The iOS Host built against AppKit: AppKit views, frame callbacks, text measurement, drawing, and native modules |
| [Windows](../platforms/windows/host/) | C++/WinRT and the mobile FFI Driver | A WinUI 3 window with Composition visuals per node, Direct2D drawing, DirectWrite text measurement, and WIC image decoding; shipped as the `Whisker.WindowsHost` NuGet package that `whisker-windows` links |
| [Linux](../platforms/linux/src/lib.rs) | Direct Rust calls | GTK4 widgets placed with Rust geometry, Pango text measurement, GSK snapshot drawing, and the GLib frame clock |
| [Web](../platforms/web/src/lib.rs) | Direct Rust calls from WebAssembly | DOM presentation, browser measurement and input, `requestAnimationFrame` scheduling |

Android, iOS, macOS, and Windows need a foreign-function interface because their
launch shells are written in Kotlin, Swift, and C++:

- [`whisker-driver-sys`](../crates/whisker-driver-sys/src/lib.rs) defines the raw
  mobile ABI: C-compatible values, callbacks, and entry points. Host declarations
  are generated from this definition and checked for drift.
- [`whisker-driver`](../crates/whisker-driver/src/lib.rs) owns the opaque runtime
  handle, translates borrowed values, and adapts callbacks to the Rust runtime.

Web and Linux do not pass through this mobile ABI. They instantiate the
runtime directly and supply Rust implementations of the same Host boundaries.
Linux takes the runtime that its windows share, and its event loop, from
`whisker-driver`.

### Scrolling, lists, and platform modules

A `ScrollView` makes the boundary especially visible. The Runtime lays out its
viewport and content. During a gesture, the Host moves the content and reports
the current offset back to the Runtime; an application `scroll_to` request
travels in the opposite direction as a command. The Runtime uses reported
offsets for input routing and List reconciliation. This transient presentation
state is why a scroll is not a new flex-layout pass for every finger movement.

Pull-to-refresh follows the same split. `on_refresh` sets the ScrollView's
`enable-refresh` property, and a vertical ScrollView on iOS (`UIRefreshControl`)
or Android (`SwipeRefreshLayout`) then shows the native control and reports a
`refresh` event when the user pulls. The `refreshing` property drives the
indicator. Because the Host starts the indicator itself, the Runtime records
`refreshing = true` before calling the handler and then writes the bound value
(or `false` without a binding), so a value that never changed in the
application still reaches the Host. Web and desktop Hosts accept both
properties and never emit the event.

`List` builds on that `ScrollView` in Rust. It chooses the keyed item subtrees
to mount, keeps track of item extents, and uses spacers for unmounted ranges.
The Host receives ordinary elements; there is no separate native List protocol.
See [list-design.md](list-design.md) for virtualization and scroll reconciliation.

The crates under [`packages/`](../packages/) provide routing, animation,
widgets, and platform services on top of the public framework API. A module
can offer an object, or a View such as an image or media view. Its platform implementation supplies the native behavior while the shared
scene controls its place in the UI. Start with
[module-api-design.md](module-api-design.md) and the
[module contract](module-contract.md) when adding a module.

## How an application is built and reloaded

Application code lives in `src/`; `whisker.rs` describes app metadata and build
configuration. **Continuous Native Generation (CNG)** turns that configuration
and registered build plugins into platform projects under `gen/<platform>/`.
Generated mobile projects compose the application with the Android or iOS Host
SDK instead of containing a copy of the Host implementation.

`whisker.rs` is registered as a `[[bin]]` target in the application's own Cargo
package and calls `whisker_cng::run` from `main`. Execution evaluates its
configuration, discovers Cargo modules and CNG plugins, builds the host plugin
executables, and generates the requested projects. With no platform arguments
it generates Android, iOS, macOS, and Web projects. CNG owns Host version pins,
plugin preparation, and rendering; the CLI owns application builds and launches.

The application depends on `whisker-cng` with default features disabled. Its
non-default `whisker-config` feature enables `whisker-cng/generate` and is required
by the configuration binary. CNG keeps the configuration types and `run`
interface available for rust-analyzer while Cargo discovery, image processing,
and the renderer implementation are disabled. Plugin crates added with `cargo
add` participate in the same application's editor dependency graph.

The CLI calls `whisker_cng::generate` to compile and execute the configuration
program in a generated Cargo package under `target/.whisker/generator`. This
avoids compiling the application library, which a direct `cargo run` of the
application's configuration bin also compiles. The generated package uses the
application's resolved CNG dependency and discovered plugin dependencies;
arbitrary application dependencies and features are not inherited. Each
dependency keeps its resolved source (registry version, git reference, or path)
so it unifies with the application's `[patch]` entries, and the package starts
from the application's `Cargo.lock` so git branches stay on the locked commits.
Legacy `configure(&mut Config)` files receive an entry point that calls
`whisker_cng::run`.
There is no configuration-only execution mode or configuration-output cache.

Whisker first declares the standard project of each platform, and each plugin then
edits it: plugins that `whisker.rs` does not name run in name order, those it names
run after them in the order it is written, and a later plugin wins. A plugin that
reads the result of another one names it in `after`, which takes precedence over
that order. Generation prints each value of one plugin that a later one changed.
`app.project` in `whisker.rs` edits the project in the same way, without a crate.

Each execution performs generation and its fingerprint checks. After all requested
projects succeed, CNG atomically publishes `target/.whisker/generation.json`
containing application identity, configuration, and generated project paths. CLI
invocations additionally use unique completion-report paths so a failed generator
cannot be mistaken for a successful earlier invocation. The CLI consumes this
report instead of generating a second time. `whisker doctor` can inspect the last
completed report without executing user code. Generated packages, reports, and
build caches under `target/.whisker/` are disposable and are not committed.

Compiled output — the application's own artifacts, the generator and CNG
plugin builds, and the Web and desktop build trees — goes to Cargo's target
directory as `cargo metadata` reports it, so `CARGO_TARGET_DIR` or
`build.target-dir` lets several applications share one. Per-application state
(hot reload captures and patches, Xcode DerivedData, generation reports) stays
under the workspace's own `target/.whisker/`, so applications sharing a target
directory never overwrite each other's.

Cargo never deletes a unit once its hash changes, so after each successful
Android, iOS or macOS build whisker records the units the build used (from
cargo's JSON messages) in a manifest under `<target>/.whisker-gc/` and deletes
the units of that `<target>/<triple>/<profile>` directory no live manifest
references, holding cargo's `.cargo-lock` while it does. Manifests of other
workspaces protect their units; they expire after 14 days or when their
workspace is gone, and anything written in the last ten minutes is kept for
concurrent builds. `target/<profile>`, which also serves `cargo test` and
`clippy`, is never swept. `whisker clean` runs the sweep on demand (`--all`
also drops the workspace's `target/.whisker/`), and `WHISKER_NO_GC=1` turns the
automatic sweep off.

This sweep is interim: it stands in for Cargo's own build-dir garbage
collection ([rust-lang/cargo#17889](https://github.com/rust-lang/cargo/issues/17889))
and should be removed once that is stable. It only understands the classic
flat layout and skips a directory in Cargo's new build-dir layout. On Windows,
where the `.cargo-lock` cannot be taken, the sweep is always deferred.

The tooling has a different lifetime from the shipped UI runtime:

| Tooling crate | Responsibility |
|---|---|
| [`whisker-cli`](../crates/whisker-cli/) | Executes the application generator, then coordinates builds and launches |
| [`whisker-config`](../crates/whisker-config/) | Defines the configuration consumed by generation and builds |
| [`whisker-cng`](../crates/whisker-cng/) and [`whisker-plugin`](../crates/whisker-plugin/) | Discover modules, build and apply plugins, and generate platform projects |
| [`whisker-build`](../crates/whisker-build/) | Compiles and packages application artifacts with the target toolchain |
| [`whisker-dev-server`](../crates/whisker-dev-server/) | Coordinates the native development session, watching, patch delivery, and reload commands |
| [`whisker-dev-protocol`](../crates/whisker-dev-protocol/) | Authenticates the development channel between `whisker-dev-server` and the app's `whisker-dev-runtime` |

`whisker run` generates the target project, builds and launches it, then watches
for changes. Hot Reload compiles eligible Rust edits into patches and applies
them to the running process. The native patch path uses `whisker-subsecond`;
Web uses WebAssembly side modules. Development support is feature-gated and is
not needed by the release application.

Hot Reload and Full Reload are distinct operations. In the native development
loop, dependency changes or an unavailable patch path prompt for an explicit
Full Reload (`R`), which rebuilds and relaunches the app. A patch may also remount
components, so preserving the process does not guarantee that all component
state survives. Native hot patching supports Android, macOS, and the iOS
Simulator; iOS hardware has additional code-loading restrictions. Details and
platform differences belong in [hot-reload-internals.md](hot-reload-internals.md).

## Where to start when changing the framework

| Change | Start here |
|---|---|
| Element builders, `render!`, or `css!` authoring | [`whisker`](../crates/whisker/src/lib.rs), [`whisker-macros`](../crates/whisker-macros/), [`whisker-css`](../crates/whisker-css/) |
| Reactive dependencies or component lifetime | [`whisker-runtime/src/reactive`](../crates/whisker-runtime/src/reactive/) |
| Scheduling, lifecycle, input, or module dispatch | [`whisker-runtime`](../crates/whisker-runtime/src/lib.rs) |
| Style semantics | [`whisker-style`](../crates/whisker-style/src/lib.rs) |
| Box layout and layout invalidation | [`whisker-layout`](../crates/whisker-layout/src/lib.rs) |
| Scene changes, measurement coordination, or frame production | [`whisker-engine`](../crates/whisker-engine/src/lib.rs) |
| A shared Host contract | [`whisker-protocol`](../crates/whisker-protocol/src/lib.rs), then the affected Hosts |
| Mobile ABI conversion | [`whisker-driver`](../crates/whisker-driver/src/lib.rs) and [`whisker-driver-sys`](../crates/whisker-driver-sys/src/lib.rs) |
| A platform's visible behavior | Its implementation under [`platforms/`](../platforms/) |
| Application-facing modules or widgets | [`packages/`](../packages/) |

Core tests can exercise the runtime and engine with a Rust-only recording Host.
[Host conformance scenarios](../tests/host-conformance/README.md) exercise the
platform side with shared frame and input fixtures. Full-stack tests then check
that the two sides work together. A layout calculation, a correct frame packet,
and correct pixels on a device are separate things to verify.

For focused explanations, continue with [reactivity](reactivity-design.md),
[lists](list-design.md), [routing](router-design.md), or
[animation](animation-design.md). These documents describe the current design;
issues, PRs, and Git history preserve the discussions behind it.

## Gradle wrapper integrity

The generated wrapper pins `distributionSha256Sum` to Gradle's official checksum
for the selected binary ZIP. Update the URL and checksum together when deliberately
changing Gradle versions. The wrapper verifies downloaded distributions before use.

## Android cleartext policy

The generated main manifest denies cleartext traffic by default. A debug-only
manifest overlay enables development connections; release variants do not include
that overlay. Applications that require production HTTP must set
`android:usesCleartextTraffic` or `android:networkSecurityConfig` on the main
manifest's `application` element themselves, for example with `app.project`;
`whisker.rs` has no setting for it. Verify the final merged manifest when using
plugins that supply network security configuration or application-attribute
overrides.
