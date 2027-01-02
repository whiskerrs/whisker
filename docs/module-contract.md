# Module contract

> **Status: agreed design, implemented in part.** Objects with methods,
> handlers, `end`, and `Shared` work on Android, iOS, macOS, and the Web, and in
> Rust on every platform. Views work on every platform, and
> with `children` on Android, iOS, macOS, and Windows. An annotation or type that
> is not implemented yet is a compile error.
> [`ModuleContext` and `ViewContext`](#modulecontext) have what the contract
> lists for Android, iOS, and macOS, except for `registerForResult`. On the
> other Hosts they do not have it yet. `AppEvents` works on iOS, with the methods of the
> notification center and the two questions about the status bar, and on
> Android, with `onActivityPreCreated`. `window::open`, an `app()` that returns
> nothing, and `app::on_reopen` work on macOS, Linux, and Windows.
> Which kind of API a module should offer is described in
> [`module-api-design.md`](module-api-design.md). The implementation plan,
> the evidence behind this design, and the open questions are tracked in
> [#965](https://github.com/whiskerrs/whisker/issues/965). Syntax can still
> change while it is implemented, and each public API is reviewed again before
> it lands.

How a Whisker module connects Rust to the platform: what a module author
declares in Rust, what they write for each Host, and the rules both sides rely
on.

| Part | Contents | Read it when |
|---|---|---|
| [1. Core](#part-1-core) | The four building blocks and their rules | You write any module |
| [2. Situations](#part-2-situations) | Opt-in features built from the same four blocks | You need that feature |
| [3. Mechanism](#part-3-mechanism) | Generation, runtime rules, rendering | You work on Whisker itself |

`whisker new-module <name>` creates the crate of a View, with a class for every
platform. `--shape object` creates one of an object.

**A new requirement is first tried with the four building blocks.** An addition
must name the block it extends. A fifth block is a last resort.

# Part 1: Core

## In one sentence

**A module pairs a Rust `struct` with a class on the Host, one to one, and lets
each call functions on the other.**

```rust
#[whisker::module]
pub struct Player {
    pub status: RwSignal<PlaybackStatus>,
}

// Methods: the Host implements them, Rust calls them.
#[whisker::methods(Player)]
pub trait PlayerSpec {
    fn new(source: &str) -> Result<Self, AudioError>;
    fn play(&self);
    fn seek(&self, seconds: f64);
}

// Handlers: Rust implements them, the Host calls them.
#[whisker::handlers]
impl Player {
    fn on_status(&self, status: PlaybackStatus) {
        self.status.set(status);
    }
}
```

```kotlin
class Player(context: ModuleContext, source: String) : PlayerSpec() {
    private val exo = ExoPlayer.Builder(context.applicationContext).build()

    override fun play() = exo.play()
    override fun seek(seconds: Double) = exo.seekTo((seconds * 1000).toLong())
    override fun close() = exo.release()
    // Calls onStatus(status) when ExoPlayer reports a change.
}
```

```rust
// The app
let player = Player::new("a.mp3")?;
player.play();
```

Host code is Kotlin on Android, Swift on iOS and macOS, TypeScript on the Web,
and Rust on Linux and Windows. A rule stated for Kotlin and Swift also holds for
TypeScript unless it says otherwise.

Windows Views stay in C++ until the Windows Host is rewritten in Rust. With
`windows = { sources = "…" }` in the module's metadata, a `whisker::ModuleDefinition`
defines a view named `<crate>:<Struct>`:

- A `Prop` and an event have the name of the prop or handler in the contract, with
  `-` for `_`. `Emit("time-changed", value)` calls `time_changed`.
- A handler with several arguments takes them as an array.
- A `struct` and a `BTreeMap` are a `Value::Map`, and an enum is a string. Fields and
  cases are written as in TypeScript, such as `isPlaying` and `"aspectFit"`.
- There are no operations yet.

Whisker generates the code in between. Modules and plugins divide the work:

- A **module** connects Rust and the platform in the running app.
- A **plugin** builds the Host project from Rust at build time.

## The four building blocks

| Block | Written as | Meaning |
|---|---|---|
| **Data** | `#[whisker::data]` on a `struct` or `enum` | A value that is copied across |
| **Object** | `#[whisker::module]` on a `struct` | Paired with a Host class. One that is placed on screen uses `#[whisker::view]` |
| **Method** | `#[whisker::methods(Type)]` on a `trait` | Rust → Host. Rust calls it, the Host implements it |
| **Handler** | `#[whisker::handlers]` on an `impl` | Host → Rust. The Host calls it, Rust implements it |

Only method and handler calls cross the boundary. **Closures never do.** A
closure passed by the app stays in Rust (see [Views](#views)).

In this document, *contract* means the annotated Rust types, methods, and
handlers of a module taken together.

- Annotations go on each item. There is no enclosing `mod`, and the items can
  live in different files.
- A type has exactly one annotated `trait` and at most one annotated `impl`.
  Ordinary `impl` blocks are unlimited.
- Annotated type names are unique within the crate, because they become Kotlin
  and Swift class names.
- Annotated items do not appear inside another macro or a `#[cfg]` that depends on
  the platform, because every Host shares one contract. `#[cfg(feature = "…")]` is
  allowed. The CLI reads the source before compilation to generate the glue. For
  the same reason, write the full path, `#[whisker::module]`, rather than
  importing the name.
- Generics are not supported.

## Objects

### Creating one

| Declaration | How many exist | How Rust gets one | Example |
|---|---|---|---|
| `#[whisker::module]`, the `trait` has `new` | As many as needed | `Player::new(…)` | An audio player |
| `#[whisker::module]`, no `new` | As many as needed | A method's return value or a handler's argument | A captured photo, a discovered Bluetooth device |
| `#[whisker::view]` | One per placement | `render!` | [`Video`](#views) |

- `new` always returns `Result`, so that `ModuleError::Unavailable` can report a
  platform without an implementation.
- **The Host object need not wrap a platform component.** The contract only says
  that a class `Player` exists. Whether it uses `ExoPlayer`, or reuses one
  instance, is up to the implementation.

### Lifetime

**Rust normally decides when an object ends. The Host can also end one that the
platform takes away.** Rust holds the Host object strongly and the Host holds
Rust weakly. Holding both strongly would leak the pair. Authors see neither
reference.

- **`Player` is `Copy` and ends with the Owner that created it.** An object
  created in a component calls the Host's `close` once when that component goes
  away. Signals and `ElementRef` follow the same rule.
- The creating Owner is the component whose event handler or `async` block is
  running. An object received as a handler argument belongs to the object that
  received it. One received by a handler without `&self` is valid only for that
  call.
- **`close()` ends an object early.** Whisker adds it to every object except
  Views. It takes effect immediately even if a `Shared` holds the object
  elsewhere, where calls then report `Detached`. A second call does nothing.
- **`Shared<Photo>` keeps an object beyond its creator.** See
  [`Shared`](#shared).
- **The Host ends an object with `end()`,** which the generated base class
  provides. Examples are a closed window, or a camera taken by another app. It
  can be called from any thread and works for every object except Views, with no
  extra annotation.
- **The Host's `close` runs once whichever side ends the object**, so cleanup
  goes there and nowhere else.
- While an `async fn` uses the object, `close` waits until the call finishes or
  is cancelled. If the Host ended the object, the call is cancelled and returns
  `Detached`.
- If an `async fn` that returns an object is cancelled and the object is created
  afterwards, it is closed at once and handed to nobody.
- When the runtime ends, Views close first and the remaining objects follow,
  newest first.
- If the Host passes the same instance twice, Rust sees the same object. It ends
  when every place that received it is gone. An instance that has been closed
  cannot be passed again and throws on the Host.
- **Notifications sent from the constructor are applied before `new` returns.**
  A constructor that sends the current state therefore gives the first render
  correct values. Handlers with an answer cannot be called at this point, and
  doing so is a programming error that throws on the Host.
- The same holds for objects passed as handler arguments or `async fn` results:
  notifications sent before delivery are applied **before the receiving code
  runs**.
- Objects are used on the UI thread only.

After the end, behavior follows signals, where a `set` after disposal does
nothing:

| After the end | Behavior |
|---|---|
| Method without a return value | Does nothing |
| Method returning `Result` | `Detached` |
| Signal fields | Readable while their creator is alive |
| Notifications from the Host | Those sent before the end arrive. Later ones are dropped |

**Since any object can end at any time, a `&self` method that returns a value or
is `async` must return `Result`.** Omitting it is a compile error. For a value
that is read often, a signal field avoids the `?`.

### Keeping one per app

The contract has no annotation for objects that exist once, such as haptics. **Put an ordinary object in `runtime_local!`.**

```rust
#[whisker::module]
pub struct Links { opened: RwSignal<Vec<String>> }

whisker::runtime_local! {
    static LINKS: Result<Links, ModuleError> = Links::new();
}

pub fn links() -> Result<Links, ModuleError> { LINKS.with(|links| links.clone()) }
```

[Platform events](#platform-events) shows the `trait` and handler for this
example.

- It is created on first use and lives as long as the runtime, even if the
  component or window that used it goes away.
- **All windows share it,** because a process has one runtime.
- **On Android and iOS, `close` normally never runs for it.** The runtime ends
  with the process, which the platform stops without notice. Save data when it
  changes.
- **Do not use `LazyLock` or `static`.** Signals belong to a runtime, and each
  test uses a new one. A signal from an earlier runtime panics or writes to an
  unrelated signal. Data without signals is fine.
- State that must exist before Rust runs belongs in a Kotlin `object` or a Swift
  `static let`.

### Keeping one per window

Safe area insets and keyboard height differ between windows. **Put these in
`window_local!`, which is written like `runtime_local!`.**

In this document a *window* is one `WhiskerView` or one desktop window, not a
page inside the app.

```rust
#[whisker::data]
#[derive(Clone, Copy, Default)]
pub struct SafeAreaInsets { pub top: f64, pub leading: f64, pub trailing: f64, pub bottom: f64 }

#[whisker::module]
struct SafeArea { insets: RwSignal<SafeAreaInsets> }

#[whisker::methods(SafeArea)]
trait SafeAreaSpec { fn new() -> Result<Self, ModuleError>; }

#[whisker::handlers]
impl SafeArea {
    fn on_changed(&self, insets: SafeAreaInsets) { self.insets.set(insets); }
}

whisker::window_local! {
    static INSETS: ReadSignal<SafeAreaInsets> = match SafeArea::new() {
        Ok(area) => area.insets.read_only(),
        Err(_) => RwSignal::new(SafeAreaInsets::default()).read_only(),   // no implementation here
    };
}

pub fn safe_area_insets() -> ReadSignal<SafeAreaInsets> { INSETS.with(|insets| *insets) }
```

- It is created on first use in a window and cleaned up with that window. It
  outlives the component that first used it.
- **The call site decides the window.** In components, effects, `computed`,
  event handlers, `async` blocks, and `on_cleanup`, it is the window that
  contains the component. An effect keeps its window even when another window
  changed the signal that triggered it.
- **Calling it outside a window panics and says why.** Examples are a
  `runtime_local!` initializer, a handler of an object kept in `runtime_local!`,
  and a handler called with no window.
- Whisker's own `viewport()`, focus, and back handling are per window through the
  same mechanism.
- Do not create an object on every call instead. Called from a tap handler, the
  objects would pile up until the component goes away.

### Choosing where to keep an object

| It should last | Keep it in | Example |
|---|---|---|
| While the component exists | The component | A video on the page, a sensor observer |
| While anything uses it | `Shared` | A photo handed to the next page |
| While the window exists | `window_local!` | Safe area, keyboard height |
| As long as the process, without a window | `runtime_local!` | A `Player` that continues in the background |
| From before Rust starts | Kotlin `object`, Swift `static let` | Push token |
| After the process ends | A file or other storage | Playback position |

### `Shared`

Use it when the creator goes away first, for example when a captured photo is
handed to the next page. The Host object and its signals stay until the last
`Shared` is gone. It relates to the object as `ArcRwSignal` relates to
`RwSignal`.

```rust
photos.update(|list| list.push(photo.shared()));   // giving
let photo = photos.get()[0].get();                 // using: a Photo that ends with the using component
```

`Shared` is `Clone`. Whisker provides one generic type, so modules do not define
their own.

### Fields

The fields of the `struct` belong to Rust. The Host cannot see them.

- A field's type must refer to the same thing when copied, like a signal or an
  `EventCallback`. `Cell` and similar types are compile errors.
- A signal starts with its type's `Default`. A type without `Default` is a
  compile error.
- A different starting value needs no annotation. Implement `Default`, and use
  `Option` for a value that is not known yet:

```rust
#[whisker::data]
#[derive(Clone)]
pub struct Playback { pub volume: f64, pub at: f64 }

impl Default for Playback {
    fn default() -> Self { Self { volume: 1.0, at: 0.0 } }
}

#[whisker::view]
pub struct Video {
    pub playback: RwSignal<Playback>,          // starts at volume 1.0
    pub size: RwSignal<Option<(f64, f64)>>,    // not known yet
}
```

- For objects with `new`, the starting value is rarely visible because the Host
  sends the current state from its constructor. It is mostly visible on a View
  that is not on screen yet.
- A closure in a field may capture its own object without leaking, because the
  object is `Copy` and does not keep anything alive. Capturing a `Shared` of it
  does leak.

## Methods and handlers

### The two directions

| | Method (Rust → Host) | Handler (Host → Rust) |
|---|---|---|
| Written as | `trait` | `impl` |
| Implemented by | Kotlin, Swift, TypeScript, or a Rust Host | Rust |
| Called as | `player.play()` | `onStatus(…)` from inside the class |
| Without `&self` | Only `new` and a View's measurement | Callable with no object, even before `app()` runs ([details](#handlers-called-before-the-app-runs)) |

**A public `trait` exposes all of its methods to the app.** There is no way to
select them one by one. To expose only some, or to use Rust types such as
`Duration`, keep the `trait` private and wrap the object in a public `struct`.

```rust
#[whisker::module]
struct NativePlayer {}

#[whisker::methods(NativePlayer)]
trait NativePlayerSpec {
    fn new(source: &str) -> Result<Self, AudioError>;
    fn seek(&self, seconds: f64);
}

#[derive(Clone, Copy)]
pub struct Player(NativePlayer);

impl Player {
    pub fn new(source: &str) -> Result<Self, AudioError> { Ok(Self(NativePlayer::new(source)?)) }
    pub fn seek(&self, to: Duration) { self.0.seek(to.as_secs_f64()) }
}
```

- The wrapper cannot itself become a `Shared` or be passed to another module. The
  author adds those entry points when they are needed.
- A method marked `#[prop]` appears on the builder, not on the object.
- An ordinary `impl` holds Rust-only helpers. Their names must differ from the
  methods'.
- Handlers follow normal Rust visibility and are private without `pub`.

### Waiting

The return type alone decides who waits.

| Written as | Method | Handler |
|---|---|---|
| No return value | Runs on the UI thread and returns when done | A notification. **The Host does not wait.** Callable from any thread; runs later on the UI thread, in order |
| A return value | Runs on the UI thread and returns the value | Runs at once while the Host waits for the answer. UI thread only |
| `-> Done` | Not used | Has no answer, but the Host waits until it finishes. UI thread only |
| `async fn` | Awaits a Kotlin `suspend fun`, a Swift `async` function, or a TypeScript `Promise` | The Host awaits it the same way. Callable from any thread; runs on the UI thread |

- Slow work is an `async fn`. It starts on the UI thread, and the Host author
  moves it to another thread as needed.
- **The Host's `async` body starts after the current Rust work finishes,** never
  inside the call.
- **A method that shows platform UI and waits for it is an `async fn`, and its
  body must not block the UI thread.** On macOS, use `beginSheetModal`, not
  `runModal`. If only a blocking API exists, show it from another thread. See
  [Nested event loops](#nested-event-loops).
- An `async` call completes exactly once.
- **Dropping the future in Rust cancels the Host's work,** as far as that work
  supports cancellation. When the Host stops waiting, the Rust future is dropped.
- There is no way to block a Host thread on an `async fn`. Its body runs on the
  UI thread, so blocking that thread would never finish.
- **A handler that must finish before the Host continues returns `Done`.** The
  compiler cannot notice a forgotten one.
- Handlers with an answer may run during a render. A surface can be destroyed in
  the middle of one and has to wait for Rust to clean up. Signals changed there
  take effect in the next frame.
- A handler with an answer can overtake notifications sent earlier. Use one kind
  where order matters.
- **If the Rust object is gone, no handler runs.** A notification and a `-> Done`
  handler do nothing. A handler that returns a value gives `null` in Kotlin, `nil`
  in Swift, `undefined` in TypeScript, and `None` in Rust, so its type on the Host
  is optional: `fn frame(&self) -> bool` becomes `frame(): Boolean?`. This happens
  in ordinary use. When Rust removes a View, the platform can still ask it
  something on the way out.
- In a TypeScript method that takes `&[u8]`, copy the bytes before calling a
  handler with an answer. While they are borrowed from Rust's memory, such a call
  throws.

### Frequent notifications

Notifications are never thinned out. They all arrive in order. Repeated `set`
calls still cause a single update, so this is rarely a problem. If it is, reduce
the rate with platform settings such as a sensor interval or a minimum distance.

### Starting and stopping an observer

**An observer is an object.** Creating it starts the observation. It stops when
its creator goes away or `close()` is called.

```rust
#[whisker::module]
pub struct RouteObserver { pub route: RwSignal<String> }

#[whisker::methods(RouteObserver)]
pub trait RouteObserverSpec {
    fn new() -> Result<Self, AudioError>;
}

#[whisker::handlers]
impl RouteObserver {
    fn on_change(&self, route: String) { self.route.set(route); }
}
```

Work that runs several times in parallel is also one object each: a Firestore
listener, or a download that reports progress.

### Errors

- **A method that can fail returns `Result<T, E>`.** `E` is a `#[whisker::data]`
  type that implements `From<ModuleError>`.
- Kotlin and Swift throw the generated typed error. Any other exception becomes
  `ModuleError::Host { message }` and is converted to `E`.
- **An error is an `enum`, or a `struct` when the platform has more codes than one
  can list,** such as `AuthError { code, message }`.
- An error type extends `Exception` in Kotlin, as a `sealed class` for an `enum` and
  a `data class` for a `struct`. It conforms to `Error` in Swift. A Kotlin case
  without values is a class too, so it is written `throw AudioError.Interrupted()`.
- In TypeScript an error type is a class that extends `Error` and holds the value:
  `throw new AuthError({ code, message })`.
- **An exception from a method that does not return `Result` stops the app** with
  the original stack trace.
- A panic in a handler reaches the error boundary around the component that created
  the object. Without a boundary it stops the app. In Android and iOS release
  builds every panic stops the app, whether or not there is a boundary. A handler
  with an answer that panics gives the Host the same as one whose object is gone.
- A handler can also return `Result`. `Err` is thrown as a typed error in Kotlin
  and Swift. A notification cannot return `Result`.

```rust
pub enum ModuleError {
    /// This platform has no implementation.
    Unavailable,
    /// The object no longer exists.
    Detached,
    /// The Host threw an unexpected exception.
    Host { message: String },
}
```

## Views

A View is an object that can be placed on screen.

```rust
#[whisker::view]
pub struct Video {
    on_ended: EventCallback<f64>,
    on_navigate: EventCallback<String, bool>,
    pub position: RwSignal<f64>,
}

#[whisker::methods(Video)]
pub trait VideoSpec {
    #[prop]
    fn set_src(&self, src: &str);
    #[prop(default = false)]
    fn set_looping(&self, looping: bool);

    fn play(&self);
    fn seek(&self, seconds: f64);
}

#[whisker::handlers]
impl Video {
    fn progress(&self, at: f64) { self.position.set(at); }
    fn ended(&self, at: f64) { self.on_ended.run(at); }
    fn may_navigate(&self, url: String) -> bool {
        self.on_navigate.run(url).unwrap_or(true)   // the answer when nobody listens
    }
}
```

```rust
let video = ElementRef::<Video>::new();             // the platform video does not exist yet
render! {
    Video(element_ref: video, src: "a.mp4", on_ended: move |at| log(at))
    View(on_tap: move |_| { video.seek(0.0); }) { Text(value: "Restart") }
}
```

- A **prop** is a `set_` method marked `#[prop]`. It is optional if it has a
  `default` or its type is `Option`. Otherwise leaving it out is a compile error.
  Props accept signals.
- **There is no "clear" operation for props.** Rust always sends the default, so
  the Host only ever receives a value.
- An **event** is an `EventCallback<Argument, Answer>` field. It holds the
  closure the app passed, and a handler calls it with `run`. Unlike Whisker's
  `Callback`, it is filled in later and can be removed again. `run` returns
  `None` when it is empty.
- **State** is a signal field. The app reads `video.position` directly.
- **An object can be a prop.** A video View can receive a `Player` created
  elsewhere.
- **`props_applied`** is called once after all props of a frame have arrived.
  Implementing it is optional.
- **Everything else is a method,** also called an operation on a View. Operations
  travel with the screen update and always run after it. One whose result matters
  is an `async fn`.
- The Host cannot tell whether anyone listens to an event. For a frequent event,
  use a prop that says whether it is needed.

### Styles the View applies itself

A View that draws text needs the text style that the app wrote or a parent
passes on. `#[prop(style)]` receives one item of it:

```rust
#[prop(style)]
fn set_color(&self, color: Color);
#[prop(style)]
fn set_font_size(&self, size: f64);
```

- The name after `set_` is the one the app writes in `style:`. Another name is a
  compile error.
- The value is the computed one, so lengths are in logical pixels. It arrives
  before the first `props_applied` and whenever it changes.
- An app passes it in `style:`, not as a prop of `render!`.

| Item | Type |
|---|---|
| `color` | `Color` |
| `font_family` | `Option<&str>`. `None` is the platform's font |
| `font_size`, `letter_spacing` | `f64` |
| `font_weight` | `i32`, such as 400 |
| `font_style` | `FontStyle` |
| `line_height` | `Option<f64>`. `None` is the font's own height |
| `text_align` | `TextAlign` |
| `direction` | `Direction` |

Items that decide size and position stay with Whisker's layout and cannot be
received.

### Measurement

Layout asks a View with `#[measure]` for the size of its content when the app
does not fix it.

```rust
#[whisker::data]
#[derive(Clone)]
pub struct Badge { text: String, icon: bool }

#[measure]
fn measure(
    content: Badge,
    #[prop(style)] font_size: f64,
    space: MeasureSpace,
) -> Size;
```

- **It takes no `&self`,** because layout needs the size before the View exists.
  It is `static` in Swift and TypeScript and in the `companion object` in Kotlin.
- The first argument is what the size depends on. The app passes it to `render!`
  under that name, like a required prop, and it accepts a signal. It can be left
  out. The View itself does not receive it.
- Styles are the same as for `#[prop(style)]`.
- `MeasureSpace` has `max_width`, which is `None` without a limit and `0` when
  layout asks for the narrowest width, and `scale_factor`.
- Whisker applies a width or height that is already known and limits the answer
  to the space there is. The function only answers what the content needs.
- It runs again only when an argument, the style, or the space changes.

### References

- **Only `render!` (that is, `build()`) creates the Host object.**
  `ElementRef::<Video>::new()` points at something that is placed later. There is
  no `Video::new()`.
- **The reference holds the Rust `struct`,** with its signals and
  `EventCallback`s. That is why `video.position` is readable before the View is on
  screen. `render!` attaches the Host object to that `struct`, or creates a
  `struct` when no reference was passed. Either way there is only one.
- Closures passed by the app are removed when the View leaves the screen, because
  the signals they read can be disposed before the reference. A handler call that
  has not run by then is dropped. When the reference
  is attached again, only what that `render!` passed applies.
- **Attaching a reference to another element resets its signals to their starting
  values.** The Host object is new, so the state starts over. Otherwise a video
  reopened through `Show` would still claim to be playing.
  - The reset happens at the next attachment, not at removal, so the last values
    stay readable. Resetting on removal would bring back a View that hides itself
    when playback ends.
  - The first attachment and later prop changes do not reset anything.
  - Keep values that must survive, such as a resume position, in an app signal.
  - Do not let the reference's own signals decide which element it is attached
    to. Attaching resets them, which switches back to the first element.
- **One reference cannot be on two elements at once.** Whisker names the
  components and stops, as for a panic while rendering. It checks at the end of
  an update, because `Show` and `ForEach` clean up the old element after creating
  the new one.
- Moving a reference to the next element is fine. During a page transition both
  pages are alive, so give each page its own reference.
- There are no per-component types such as `VideoRef`. An untyped `ElementRef`
  can point at any element, and `ElementRef<Video>` converts to it.
- A reference can also point at a component. See
  [Components with operations](#components-with-operations).
- `bound()` tells whether the element is on screen, as a signal. An untyped
  reference also has `element` and `is_bound`. A typed one leaves those names to
  the View.
- The built-in `ScrollView` and `Text` have operations of their own, such as
  `ElementRef::<ScrollView>::new().scroll_to(0.0, true)`.
- References are `Copy`.
- **Operations return nothing.** Calling one while the View is not on screen does
  nothing. An operation whose effect matters is an `async fn` returning `Result`,
  which is `Detached` in that case.
- Passing a reference to a different component is a compile error.
- Write the type in `ElementRef::<Video>::new()`. Inference does not always
  succeed without it.

### `render!` and the builder

**`render!` is syntax sugar for the builder.** These two are the same:

```rust
render! { Video(src: "a.mp4", looping: true, on_ended: f) }
```

```rust
Video::builder().src("a.mp4").looping(true).on_ended(f).build()
```

- Prop functions come from the `trait` and event functions from the fields.
  Common ones such as `style` and `on_tap` come from `ElementBuilder`.
- `build()` is unavailable until every required prop is set. `render!` reports a
  missing one through the same mechanism.
- **A `#[prop]` does not become a method of `Video`.** There is no
  `video.set_looping(true)`. Pass a signal for a value that changes.
- `element_ref` can appear in any order, because events are connected in
  `build()`.
- A prop or event whose name matches a common one is a build error.

### Components with operations

A component can have operations of its own. Its author writes the struct, which
holds the references inside the component, and the component takes an
`element_ref` of that type:

```rust
#[derive(Clone, Copy, Default)]
pub struct Field { view: ElementRef<FieldView> }

impl Field {
    pub fn focus(&self) { self.view.focus(); }
}

#[component]
pub fn field(#[prop(default = ElementRef::new())] element_ref: ElementRef<Field>) -> Element {
    render! { FieldView(element_ref: element_ref.view) }
}
```

An app uses `ElementRef::<Field>::new()` in the same way as for a View, and only
sees what the `impl` makes public.

### `async fn` on a View

It always returns `Result`.

```rust
// A web view
async fn evaluate_javascript(&self, script: &str) -> Result<String, ModuleError>;
```

| Situation | Result |
|---|---|
| Called before the View is mounted | `Detached` |
| The View goes away before the screen update | `Detached`, without calling the Host |
| The View goes away while it runs | The Host's work is cancelled and `Detached` is returned |
| The caller drops the future | Not called if the update has not happened. Cancelled if it is running |
| The Host never finishes | Waits until the View goes away. There is no common timeout, because work such as recording can be long |

### Children

`children` lets a View contain any Whisker element. Rust lays the children out,
and the View gets its size from them as `View` does. Whisker puts them in
`context.container`, which the Host class places inside its own view.

```rust
#[whisker::view(children)]
pub struct Card {}

#[whisker::methods(Card)]
pub trait CardSpec {}          // empty when there are no methods or props
```

```swift
final class Card: CardSpec {
    private let blur = UIVisualEffectView(effect: UIBlurEffect(style: .regular))
    var view: UIView { blur }

    init(context: ViewContext) {
        super.init()
        blur.contentView.addSubview(context.container)
    }
}
```

```kotlin
class Card(context: ViewContext) : CardSpec() {
    override val view = MaterialCardView(context.context).apply { addView(context.container) }
}
```

```cpp
class Card : public whisker::VisualModuleView {  // whisker/visual_module.h
 public:
  explicit Card(whisker::ViewContext& context) : VisualModuleView(context) {
    auto compositor = context.Container().Compositor();
    visual_ = compositor.CreateSpriteVisual();
    visual_.Brush(compositor.CreateColorBrush({255, 255, 240, 220}));
    visual_.Children().InsertAtTop(context.Container());
  }
  winrt::Microsoft::UI::Composition::Visual Visual() override { return visual_; }

 private:
  winrt::Microsoft::UI::Composition::SpriteVisual visual_{nullptr};
};
```

- **The class adds `container` before the constructor returns.** Otherwise the
  app stops with an error that names the class. Reading `container` in a View
  without `children` stops the app too. With the `ViewContext(context)` that a
  test on Android creates, it is an empty view.
- **`container` has to cover the whole View.** It fills its superview by
  default. Space around the children is `padding` in the style of the element,
  not a margin of the Host class. A component whose content is larger than
  itself, such as a scroll view, does not fit this contract.
- The view of the class covers everything inside the border, including the
  padding. The View of a module without `children` only covers the content box.
- Rounded corners alone clip neither the children nor the view of the class,
  whose corners then cover those of the border. `overflow: hidden` clips both. The
  View of a module without `children` is always clipped.
- `visibility: hidden` also hides children that are `visible`.
- On Windows `children` and `VisualModuleView` need each other, or the app stops
  with an error that names the class. An `XamlModuleView` cannot have `children`
  because its XAML takes the pointer before them.
- `children` and `#[measure]` in one View are a compile error.
- Where no Host class exists, the children show as in a `View`.

For platform components that lay out their own children, see
[Children laid out by the Host](#children-laid-out-by-the-host).

## The Host side

- **Whisker generates a base class** (`PlayerSpec`, `VideoSpec`). It contains the
  handlers, such as `onStatus`. The author implements the methods. A missing one
  is a build error.
- **What Whisker creates receives `context` first, in every language.** That
  covers modules with `new` (`ModuleContext`) and Views (`ViewContext`). The
  contract's `new` does not mention it.
- **`context` is not passed to the base class.** Whisker connects the base class
  to the Rust object after the constructor returns. Until then the base class
  queues notifications.
- The class already has a base class, so it cannot also extend something like
  `UIViewController`. Hold one instead. In Swift, `PlayerSpec` combines a base
  class with a protocol: the protocol finds missing methods, and methods need no
  `override`. The base class inherits from `NSObject`, so it can be a platform
  delegate.
- Every object except a View must define `close`, even if it is empty. On a View
  it is optional.
- `close`, `shared`, `end`, and `from_host` are reserved names.

### Objects the author creates

An object without `new`, such as a captured photo, is created by the author and
returned from a method or passed to a handler. **Its constructor takes whatever
the author wants.**

```kotlin
class Photo(private val bitmap: Bitmap) : PhotoSpec() {
    override fun close() = bitmap.recycle()
}

override suspend fun capture(): Photo = Photo(takePicture())   // a method of Camera
```

- If it needs a `context`, the creator passes its own.
- It is connected to Rust when it is handed over.
- Whisker does not know about an object that is never handed over, and does not
  call its `close`.

### iOS and macOS

```swift
final class Player: PlayerSpec, AVAudioPlayerDelegate {
    private let player: AVAudioPlayer

    init(context: ModuleContext, source: String) throws {
        guard let url = URL(string: source) else { throw AudioError.badSource(url: source) }
        player = try AVAudioPlayer(contentsOf: url)
        super.init()
        player.delegate = self
    }

    func play() { player.play() }
    func seek(_ seconds: Double) { player.currentTime = seconds }
    func close() { player.stop() }
}
```

### Web

```ts
export class Player extends PlayerSpec {
  readonly #audio: HTMLAudioElement;

  constructor(context: ModuleContext, source: string) {
    super();
    this.#audio = new Audio(source);
    this.#audio.addEventListener("timeupdate", () => this.#report());
  }

  play() { void this.#audio.play(); }
  seek(seconds: number) { this.#audio.currentTime = seconds; }
  close() { this.#audio.pause(); }

  #report() { this.onStatus({ at: this.#audio.currentTime, playing: !this.#audio.paused }); }
}
```

- **The Web Host and Whisker's Web modules do not use `web-sys`.** Rust code that
  uses the browser itself (`wgpu`, the map worker, Hot Reload) and app code still
  may.
- `wasm-bindgen` remains as the bridge between Rust and JavaScript, as JNI is on
  Android.
- A class is in a file of the same name directly in `web/`. Its base class and the
  types of the contract are imported from `./whisker.js`, which is generated.
  Other files are free.
- Only syntax that becomes JavaScript by erasing types is allowed
  (`erasableSyntaxOnly` in `tsc`).
- **An `async` method receives an `AbortSignal` as its last argument.** It fires
  when Rust drops the future, and can be passed straight to APIs such as `fetch`.
  Leave it out when it is not needed. TypeScript passes a `signal` in the same way
  to stop waiting for an `async` handler.

```ts
async load(source: string, signal: AbortSignal) {
  const response = await fetch(source, { signal });
  …
}
```

- **The CLI erases the types itself,** so using a module from crates.io or a git
  repository needs neither Node nor `tsc`.
- **`whisker run` and `whisker build` also check local modules with `tsc`** 5.8 or
  newer and stop on an error, because erasing types would not find a missing method.
  If `tsc` is missing, they explain how to install it.
- External libraries come from npm and are listed in `package.json`, the
  counterpart of `build.gradle.kts`. A module that uses them requires a package
  manager on the app developer's machine too.

### Rust

Linux, Windows, and platform-independent implementations use Rust, and so do test
fakes. The type implements the same `trait`. Rust has no inheritance, so handlers
are called through `context.handlers` instead of a base class.

```rust
// Linux with GStreamer (excerpt)
pub struct Player { pipeline: gst::Element }

impl PlayerSpec for Player {
    fn new(context: ModuleContext<super::Player>, source: &str) -> Result<Self, AudioError> {
        let handlers = context.handlers;
        // Calls handlers.on_status(status) when playback changes.
        …
    }
    fn play(&self) { … }
    fn seek(&self, seconds: f64) { … }
}

impl Drop for Player {
    fn drop(&mut self) { … }   // stops playback
}
```

| | Kotlin, Swift, TypeScript | Rust |
|---|---|---|
| Call a handler | `onStatus(…)` on the base class | `handlers.on_status(…)` |
| Handler with an answer | Returns the value, or `null`, `nil`, or `undefined` when the object is gone | Returns `Option<Answer>`. `None` when the object is gone |
| `-> Done` handler | Returns when Rust has finished. Does nothing when the object is gone | The same |
| End from the Host | `end()` | `handlers.end()` |
| Clean up | `close`, required except on Views | `Drop`. Nothing reports a missing one |

- `Handlers<T>` is `Clone` and can be sent to any thread. It does not keep the
  Rust object alive.
- **Never call a handler on the Rust object itself** (`player.on_status(…)`).
  Platform events arrive outside Whisker or on another thread, where writing a
  signal panics.
- `context` is one more argument than the contract's `new` has. Forgetting it is a
  compile error.
- The body of an `async fn` runs outside Whisker's runtime, on the platform's UI
  event loop: GLib on Linux, `DispatcherQueue` on Windows, the main looper on
  Android, and the main run loop on iOS and macOS.
- A panic in that body reaches the caller's error boundary, like a panic in a
  synchronous method.
- A View implements `fn new(context: ViewContext<super::Video>) -> Self`. It
  returns its widget through a `trait` other than `VideoSpec`, such as
  `LinuxView::widget()`, so that test fakes do not depend on GTK. Only Linux has
  such a `trait` so far.
- An object the author creates is made with
  `super::Photo::from_host(|context| Photo { … })`. Only Rust needs the context
  here, because calling handlers requires `context.handlers`.

### What a View provides

| Host | Besides the methods |
|---|---|
| Android | `val view: android.view.View` |
| iOS, macOS | `var view: UIView` / `NSView` |
| Web | `view: HTMLElement \| SVGElement` |
| Linux | `LinuxView::widget()` |

Whisker sets the size and position. `propsApplied()` and `close()` are optional.

On Windows a View is a C++ class. It receives props and operations by name through
`ViewBuilder::Prop` and `ViewBuilder::Command`, where `set_font_size` is
`"font-size"` and `seek_to` is `"seek-to"`. An operation with several arguments gets
an array. `ViewBuilder::Measurement` answers `#[measure]` and gets a map with
`"scale-factor"`, the content, and the styles. Such a crate cannot have an `async`
operation on a View.

It calls a handler without an answer with `Emit("ended", 1.5)`, and one with an
answer with `Ask("frame", timestamp)`, which returns `std::optional<Value>`. Several
arguments are an array. A `NativeSurface` is not one of them but the last parameter of
`Ask`.

The class draws in `Draw`, or it is an `XamlModuleView` with a XAML element, or, only
with [`children`](#children), a `VisualModuleView` with a Composition visual.

On a platform without an implementation, a View is an empty box that shows its
children, if it can have them, and Whisker logs a warning once for each type. Its operations do nothing.

A View that works on every frame uses `ViewContext.requestFrame`. It calls the
callback once, before Whisker's own update of the next frame, with the time in
seconds. After the View has ended it calls nothing. A View that draws all the time
requests the next frame from the callback, and keeps one callback instead of creating
one for each frame. In C++, `RequestFrame()` leads to `OnFrame`.

### `ModuleContext`

| Host | Contents |
|---|---|
| Android | `applicationContext` (always), `currentActivity`, `launchForResult`, `registerForResult` |
| iOS, macOS | The window and view controller |
| Android, iOS, macOS | `whiskerView`. When an app embeds Whisker in part of a screen, safe area depends on its position |
| Linux | `gtk::Window` |
| Windows | The window's `HWND`, as `Option<*mut c_void>` |

`ViewContext` also has `requestFrame`, and [`container`](#children) for a View with
`children`. In C++ they are `RequestFrame()` and `Container()`.

Everything except `applicationContext` and the two result functions can be absent.
Work that needs no Activity uses `applicationContext` and never has to wait.

The `HWND` is a plain pointer because each version of the `windows` crate has its
own type. Using it would tie every module to Whisker's version.

**Where the object was created decides which window this is:**

| Created in | Activity, window, `whiskerView` |
|---|---|
| A component or `window_local!` | Those of that window |
| `runtime_local!`, or a handler called with no window | Those of the frontmost window, or none |

A View receives those of the window it is placed in.

### Testing

`cargo test` has no Host implementation, so `Player::new` returns `Unavailable`
by default. A test substitutes a fake written in Rust.

```rust
struct FakePlayer {
    handlers: Handlers<Player>,
    calls: RefCell<Vec<String>>,
}

impl PlayerSpec for FakePlayer {
    fn new(context: ModuleContext<Player>, source: &str) -> Result<Self, AudioError> {
        Ok(Self { handlers: context.handlers, calls: RefCell::default() })
    }
    fn play(&self) { self.calls.borrow_mut().push("play".into()); }
    …
}

#[whisker::test]
async fn shows_the_position() {
    let players = whisker::test::set_host::<Player, FakePlayer>();
    let label = RwSignal::new(String::new());
    app::screen(label).unwrap();                 // calls Player::new inside

    let player = &players.alive()[0];            // the fake it created
    assert_eq!(*player.calls.borrow(), ["play"]);

    player.handlers.on_status(PlaybackStatus { at: 12.0, playing: true });
    whisker::test::settled().await;              // waits until the notification takes effect
    assert_eq!(label.get_untracked(), "12s");
}
```

- **`#[whisker::test]`** creates a new runtime for each test and cleans it up. It
  accepts only an `async fn`.
- **A test runs with one window,** so functions that use `window_local!` work as
  they are.
- **`settled()`** waits until queued notifications, effects, and tasks that can
  make progress are finished. It does not wait for a `sleep` or another thread.
  Await a `JoinHandle` for that.
- `set_host` is called inside the runtime and applies only to it, so nothing
  leaks into other tests.
- `alive()` returns the fakes that have not been cleaned up, in creation order.
- **`mount(element)`** puts an element on the test's screen. A fake View receives
  its props and operations with the next frame, which `settled()` waits for. It
  does not have to return a widget.
- **If the `trait` is public, apps can write fakes too.** With a private `trait`,
  the module author provides one when it is needed.
- `whisker::test` requires the `test-util` feature of `whisker`. Listed in
  `[dev-dependencies]`, it stays out of the app build.

## Types

| Rust | Kotlin | Swift | TypeScript |
|---|---|---|---|
| `bool` | `Boolean` | `Bool` | `boolean` |
| `i32` / `i64` | `Int` / `Long` | `Int32` / `Int64` | `number` / `bigint` |
| `f32` / `f64` | `Float` / `Double` | `Float` / `Double` | `number` |
| `&str` / `String` | `String` | `String` | `string` |
| `&[u8]` (synchronous argument) | Read-only direct `ByteBuffer` | `UnsafeRawBufferPointer` | `Uint8Array` (borrowed memory) |
| `&[u8]` (async argument), `Vec<u8>` | `ByteArray` | `Data` | `Uint8Array` |
| `Option<T>` | `T?` | `T?` | `T \| undefined` |
| `Vec<T>` | `List<T>` | `[T]` | `T[]` |
| `BTreeMap<String, T>` | `Map<String, T>` | `[String: T]` | `Map<string, T>` |
| `struct` | `data class` | `struct` | `type` (object) |
| `enum` without values, `Mode::Short` | `enum class`, `Mode.Short` | `enum`, `.short` | Union of strings, `"short"` |
| `enum` with values | `sealed interface` | `enum` with associated values | Union discriminated by `type` |
| Object (`Player`) | The author's class | Same | Same |
| `Color` (`#[prop(style)]`) | `Int`, ARGB | `UIColor` / `NSColor` | `string`, `#rrggbbaa` |
| `MeasureSpace`, `Size` (`#[measure]`) | Same names, `Double` | `MeasureSpace`, `CGSize` | Same names, `number` |

- **`i64` is `bigint` in TypeScript,** because `number` is not exact beyond 2⁵³.
  Convert a browser value with `BigInt(…)`. `tsc` reports a missing conversion.
  Choose `i32` or `f64` in the contract to keep `number`.
- **There are no unsigned integers.** Kotlin makes them awkward. Use `i64`.
- **Time is seconds in `f64`.** `Duration` is not a contract type. Wrap the object
  to offer it.
- **`&[u8]` in a synchronous call is borrowed for that call only.** Whoever keeps
  it copies it. `propsApplied` is another call.
- **A prop of type `&[u8]` takes a `Vec<u8>`** or a signal of one in `render!`.
- **A Kotlin data class with a `ByteArray` compares it by identity,** as Kotlin
  does. Compare the contents with `contentEquals`.
- **Large data is copied as `Vec<u8>`.** If the copy ever matters, the answer is a
  type that wraps platform memory, not an attribute.
- **`#[whisker::data]` derives nothing.** The author writes `#[derive(…)]` as in
  ordinary Rust. Reading a value from a signal needs `Clone`, and a signal field
  also needs `Default`.
- **An `enum` with values describes data without a known shape,** such as a Firestore
  document. There is no built-in type for it.
- **Data can contain itself in a `Vec` or a `BTreeMap`,** and only directly: `Value`
  can have a `Vec<Value>`, but two types cannot contain each other.
- **The value of a case like `Text(String)` is named `value`** in Kotlin and
  TypeScript: `Param.Text("a").value`, `{ type: "text", value: "a" }`. A case takes one
  value without a name, or several with names.

### Where a type can appear

| | Argument, prop | Return value | Handler argument | Handler return value |
|---|---|---|---|---|
| Data | Yes | Yes | Yes | Yes |
| Object | Yes | Yes | Yes | No |

- Data cannot contain objects. `Option` and `Vec` can.
- Data can contain a `Vec` or a `BTreeMap` of its own type, for trees such as nested
  menus.
- A type that cannot be passed is a compile error.

These are also build errors:

| Written as | Why |
|---|---|
| A synchronous View method that returns a value | The call happens before the screen is updated |
| A `&self` method that returns a value or is `async` without `Result`, including on Views | The caller cannot prevent the platform from ending the object |
| `new` without `Result` | It could not report that the platform has no implementation |

## Crate layout

```
whisker-audio/
  Cargo.toml
  src/
    lib.rs          struct, trait, impl, data
    linux.rs        Linux implementation, behind cfg
  android/          build.gradle.kts with external libraries, and Kotlin
  apple/            Package.swift with external libraries, and Swift
  web/              package.json with external libraries, and TypeScript
```

```toml
[package.metadata.whisker.module.platforms]
android = { manifest = "android/build.gradle.kts", package = "rs.whisker.modules.audio" }
ios     = { manifest = "apple/Package.swift" }
macos   = { manifest = "apple/Package.swift" }
web     = { manifest = "web/package.json" }
linux   = { module = "linux" }                  # the module with the Rust implementation
windows = { module = "windows" }

[target.'cfg(target_os = "linux")'.dependencies]
gstreamer = "…"

[target.'cfg(target_os = "windows")'.dependencies]
windows = { version = "…", features = ["…"] }
```

- Each platform has one of two keys. **`manifest` names the build file of an
  implementation in the platform's language. `module` names a module of the crate
  that implements the contract in Rust,** and works for every platform.
- `apple/` holds what iOS and macOS share. An implementation for iOS alone is in
  `ios/`.
- The Host class has the same name as the Rust `struct`, and Whisker looks for it
  in the place given here. A wrong name fails to compile in the generated
  registration code.
- A platform that uses a platform-independent Rust implementation also names it
  with `module`.
- Dependencies under `target` do not enter builds for other platforms.
- **A View on Linux needs `whisker-linux`, which a Cargo feature adds.** Without
  it, a build script or a test that uses the crate on Linux would need GTK.

  ```toml
  [package.metadata.whisker.module.platforms]
  linux = { module = "linux", feature = "gtk" }

  [features]
  gtk = ["dep:whisker-linux"]

  [target.'cfg(target_os = "linux")'.dependencies]
  whisker-linux = { version = "…", optional = true }
  ```

  Only the application that Whisker generates turns the feature on. In `lib.rs`,
  the module is behind `#[cfg(all(target_os = "linux", feature = "gtk"))]`.
  Only `linux` can have a `feature` so far.
- App-wide settings such as permissions and Info.plist belong to a plugin.

### System libraries on Linux

**Modules declare nothing extra.** The `-sys` crates of the gtk-rs family already
list the libraries and minimum versions they need under
`package.metadata.system-deps`. `whisker run` and `whisker build` read these
first and report everything that is missing, with the module that needs it.

- Fedora installs a library by that name:
  `dnf install 'pkgconfig(gstreamer-1.0)'`. Debian and Ubuntu cannot, so a
  module's README lists the package names.
- Something needed only at run time, such as a GStreamer plugin, is unknown at
  build time. The module returns `Err` from `new`.

### GTK version

**Whisker chooses the GTK version, and modules use `whisker_linux::gtk4`.** They
do not depend on `gtk4` themselves.

- Raising the `gtk4` crate version or the minimum GTK version is a breaking
  change and never happens in a patch release.
- Crates for GStreamer or WebKitGTK must be of the same gtk-rs generation as
  Whisker's `gtk4`. For `gtk4` 0.10 these are `gstreamer` 0.24 and `webkit6` 0.5.
- Two versions of `gtk4` stop the build in Cargo. A mismatch in GStreamer alone
  does not, and shows up as a type error where frames are handed to GTK.

# Part 2: Situations

| Situation | Used for |
|---|---|
| [Handlers called before the app runs](#handlers-called-before-the-app-runs) | Background push, jobs |
| [Platform events](#platform-events) | Push tokens |
| [Opening another screen and waiting](#opening-another-screen-and-waiting) | Photo picker, permissions |
| [Children laid out by the Host](#children-laid-out-by-the-host) | Platform tabs and sheets |
| [Pointing at another View](#pointing-at-another-view) | Saving an image, anchoring a share sheet |
| [`NativeSurface`](#nativesurface) | GPU rendering |
| [Passing objects between modules](#passing-objects-between-modules) | Camera and image processing |
| [App Extensions](#app-extensions) | Widgets |
| [Which features a module needs](#which-features-a-module-needs) | Cameras, maps, Bluetooth, background audio, … |

## Handlers called before the app runs

When the platform starts a Service or background work directly, neither `app()`
nor any Rust object exists. The handler for this has no `&self`.

```rust
#[whisker::handlers]
impl Messaging {
    async fn on_background_message(message: RemoteMessage) -> Result<(), MessageError> {
        …   // calls the function the app registered
    }
}
```

```kotlin
// A suspend function, so it is called from a coroutine.
scope.launch { MessagingSpec.onBackgroundMessage(context, message) }
```

```swift
// A static function of the generated base class.
Task { try await Messaging.onBackgroundMessage(message) }
```

- It works without a window. The base creates the runtime, or uses the one that
  exists. A window opened later uses the same runtime.
- **Each call has its own Owner, which is cleaned up when the handler ends.** What
  must stay goes into `runtime_local!`. The window functions, such as
  `viewport()`, panic.
- No error boundary is above it, so a panic stops the app.
- It can return nothing, a value, or `Done`, or be an `async fn`. Only an
  `async fn` can return a `Result`, whose error is a `#[whisker::data]` type and is
  thrown on the Host. If the runtime ends first, the Host gets
  `ModuleError.Detached`, or `.detached` in Swift.
- When the Kotlin coroutine or the Swift task is cancelled, the Rust future is
  dropped.
- Android, iOS, and macOS can call one. The Web, Windows, and Linux get nothing
  generated for it.
- On Android, the `context` finds the app's Rust library, which only works in an app
  that Whisker generates. An app that embeds a `WhiskerView` can call one after the
  first view has started, and gets an `IllegalStateException` before that.
- Other modules can be called. Views cannot be used.
- **`app()` does not run, so setup needed in both cases goes into a
  `runtime_local!` initializer,** such as opening a database. It runs once,
  whichever side needs it first.
- A synchronous one is called on the UI thread only, and throws on the Host while
  Rust is already running.
- Time limits differ per platform, and the module handles them.
- It is written the same way in the app's process and in a separate one such as
  an App Extension. **A separate process shares neither signals nor objects with
  the app.** Use an App Group container or files.

### When the app supplies the code

The app decides what to do with a background message. **That is between Rust
crates, not across the boundary,** so Whisker has no feature for it. A package
defines a macro that registers the app's function at link time, and its handler
calls that function.

```rust
// The app. app() does not run.
use whisker_firebase::messaging::{RemoteMessage, background_handler};

async fn handle(message: RemoteMessage) {
    save(message).await;
}

background_handler!(handle);
```

The package chooses what the function takes and gives, how many can be registered,
and what happens without one. Two points come from Rust:

- Only a function-like macro has `$crate`, which finds the package however the app
  depends on it. An attribute needs a crate of its own and guesses the path.
- The linker leaves out a crate that the app never names, and its registration with
  it. The app itself therefore writes the macro, as in
  `background_handler!(push_kit::handle)`.

A module that only one app uses needs no macro, because its handler contains the
code.

`#[whisker::main]` has the same shape: the Host reports a new window through a
handler, and Whisker calls `app()`.

## Platform events

**Some events reach only one place in the app,** such as a tap on a notification on
iOS, or the moment before `super.onCreate` on Android, and may arrive before any Rust
object exists. Whisker gives them to every class of a module that adopts `AppEvents`.

`AppEvents` has the names and arguments of the platform, and a class writes the
methods it needs. In Swift it is a protocol of optional methods, written without
`override`. In Kotlin it is an interface whose functions do nothing by default.
**Adopting it is the whole registration;** nothing in `Cargo.toml` names the class.

Which class adopts it depends on how long the events matter.

**While Rust keeps an object:** the class of a `#[whisker::module]` or
`#[whisker::view]` adopts it. Whisker starts giving events to the object when Rust has
created it and stops when it ends.

```swift
final class StatusBar: StatusBarSpec, AppEvents {
    private var hidden = false

    func setHidden(_ hidden: Bool) { self.hidden = hidden; … }
    func prefersStatusBarHidden(_ controller: UIViewController) -> Bool { hidden }
}
```

**For the life of the process:** any other class of the module adopts it. It is not
paired with a Rust `struct`, and app developers never see it. There is one object of
it, from startup on, before Rust.

In Kotlin that is an `object`:

```kotlin
internal object SplashScreenEvents : AppEvents {
    override fun onActivityPreCreated(activity: Activity, savedInstanceState: Bundle?) {
        activity.installSplashScreen()
    }
}
```

In Swift, Whisker creates the object with `init()`, and the module's other classes
reach it as `shared`:

```swift
// Receives events and keeps state for the life of the process.
final class TapStore: NSObject, AppEvents {
    private var untaken: [String] = []
    private var open: [Taps] = []

    func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        untaken.append(response.notification.request.identifier)
        open.forEach { $0.onTap() }
        completionHandler()
    }
    func take() -> String? { untaken.isEmpty ? nil : untaken.removeFirst() }
    func add(_ taps: Taps) { open.append(taps) }
    func remove(_ taps: Taps) { open.removeAll { $0 === taps } }
}

// The ordinary object paired with Taps in Rust.
final class Taps: TapsSpec {
    init(context: ModuleContext) { super.init(); TapStore.shared.add(self) }
    func take() -> String? { TapStore.shared.take() }
    func close() { TapStore.shared.remove(self) }
}
```

```rust
#[whisker::methods(Taps)]
pub trait TapsSpec {
    fn new() -> Result<Self, ModuleError>;
    fn take(&self) -> Result<Option<String>, ModuleError>;
}

#[whisker::handlers]
impl Taps {
    fn on_tap(&self) {
        while let Ok(Some(id)) = self.take() { self.latest.set(id); }
    }
}
```

On iOS:

- **`AppEvents` has four methods today:** the two of `UNUserNotificationCenterDelegate`,
  `prefersStatusBarHidden(_:)`, and `preferredStatusBarStyle(_:)`. A method with
  another name is never called, and Swift does not report it.
- A class that writes none of them is still created. Its `init()` can do setup that must
  come before the scene connects.
- Whisker finds the classes at startup by the name of their Swift module, so a class
  with an `@objc(Name)` of its own is not found.
- A class without `NSObject` is a compile error. One without `init()` stops the app
  at startup with its name.
- `shared` of a class that Rust creates stops the app with the reason.

On Android:

- **`AppEvents` has one method today:** `onActivityPreCreated(activity, savedInstanceState)`.
- Whisker finds the classes when the app is built. A class that is neither an `object`
  nor created by Rust fails the build with its name, and so does a `private object`.

A crate can have several such classes. One that has nothing else, such as
`whisker-splash-screen`, needs no Rust declaration.

### Available events

**Whisker forwards events under the platform's own names and arguments,** one
function for each platform method. It does not combine events or give them names of
its own. It forwards an event only when both are true:

1. **It reaches one place in the app, and a module cannot receive it by itself.**
2. A module uses it.

| Platform | Available |
|---|---|
| Android | `Activity` methods: before `super.onCreate`, and `onActivityResult` |
| iOS | `UIApplicationDelegate`, `UIWindowSceneDelegate`, and `UNUserNotificationCenterDelegate` methods, and the [questions a view controller is asked](#places-that-exist-once) |
| macOS | `NSApplicationDelegate` and `UNUserNotificationCenterDelegate` methods |
| Web, Windows, Linux | None |

Everything else a module registers for itself. Examples are `NotificationCenter` on
iOS and macOS, and `BroadcastReceiver`, `ActivityLifecycleCallbacks`, and
`ComponentActivity.addOnNewIntentListener` on Android.

**There is no common event for an opened URL.** The platforms agree only on the
text. A file comes with a permission that differs between them, and an app with
several windows has to know which one received it. A module for links reads each
platform's own events and offers one API in Rust.

**A completion the platform waits for** (a silent push, a background transfer) is
reported once, after every receiver has completed, or immediately if there is
none. A push reports new data if any receiver had some, otherwise a failure if any
failed, otherwise no data.

### Places that exist once

Two rules cover several modules that want the same place.

**Where there can be only one answer, only one module may answer.** This covers
two groups:

- What iOS asks the frontmost view controller: orientation, status bar visibility
  and style, and the home indicator. In apps Whisker generates, these questions go
  to `AppEvents`.
- [Application delegate methods that return a value](#application-delegate-questions).

The rules are:

- If two classes answer the same question, **startup stops and names them all**.
- If one class has several objects, the newest one answers. Without any, the
  platform's default applies.
- When its answer changes, the module tells the platform in the usual way, such as
  `setNeedsStatusBarAppearanceUpdate()`.
- Other modules do not answer. **They call a Rust function of the responsible
  module,** for example a video module that wants landscape in full screen.
- That module decides in Rust how competing requests are ordered. Preferring the
  latest one and going back when its component is gone, as `back::on_back` does, is
  one way.
- Android has no such question, because modules set these on the Activity. The
  last one wins, so one responsible module is right there too.

**Where each event has its own owner, Whisker receives it and gives it to every
module.** This is the `UNUserNotificationCenter` delegate. Only one can be set, so
a module that set its own would cut off the others.

- Modules write methods such as `userNotificationCenter(_:willPresent:…)` in
  `AppEvents`. In apps Whisker generates, the delegate is always `WhiskerApp`.
- **A module answers with an empty value for a notification that is not its own.**
  The foreground presentation options are the union of all answers.
- Whisker reports completion once, after every module has answered. There is no time
  limit. A debug build logs the class that has not answered after five seconds, or 30
  for a remote notification.

A module sets a delegate itself when no other module uses it.

### Application delegate questions

Methods without a return value go to every module that implements them. Methods
with one are assigned as follows:

| Handled by | Methods |
|---|---|
| Whisker | On macOS, whether to quit (`applicationShouldTerminate`), whether to quit after the last window closes, and a Dock click (`applicationShouldHandleReopen`). These are not forwarded; the app decides through [windows](#apps-without-a-window) |
| Every module | iOS launch completion, opening a URL, and continuing an activity. Whisker returns `true` if any module did |
| At most one module | Everything else, such as the macOS Dock menu (`applicationDockMenu`) and printing |

### The macOS main menu

The app sets the main menu; macOS does not ask for it. **An ordinary module
provides it**: a method takes a `Vec` of items, and a handler receives the id of
the chosen one. Item shortcuts use the
[`Shortcut` type](#keys-and-shortcuts).

- Whisker's SDK provides the standard menus, such as Edit, and a menu module can
  replace them.
- Only one module may replace them. Whisker cannot detect a module that sets
  `NSApp.mainMenu` directly.
- An app can have several tray icons, so a tray icon is an ordinary object.

### Windows and Linux

There is no `AppEvents` here, because a module can register for what the platform
sends.

Opening a URL on these platforms normally starts another process. **By default an
app therefore runs once:** a second process passes its arguments to the first and
exits. The launch arrives at `app::on_reopen`. Linux tells apps apart by their
bundle ID, and Windows by the path of the executable. An app that `whisker run`
started runs beside an installed one. How a module reads the arguments is
not decided yet. A plugin registers the URL scheme with the platform.

### Receiving events

- **An event that happens once, such as a tap on a push, is kept on the Host, and
  Rust fetches it with a method.** The handler only reports that something arrived. If the notification carried the content, it would be lost when
  no object exists, and received twice when two do.
- State that can be sent again, such as keyboard height, may be passed in the
  handler. The constructor sends the current value.
- If each component creates its own object, it is undefined which one takes the
  event. In `runtime_local!` there is one, and every window sees it. Events for a
  specific window belong to a per-window object.
- The author locks state that other threads also touch.
- Something Rust never calls, such as a splash screen, can consist of an
  `AppEvents` class alone.

**A class that Rust does not create gets its object at app startup, before Rust.**
Push and authentication must receive platform callbacks before Rust runs, and a
background task can start the process with neither a window nor Rust.

```
process start ─ AppEvents objects ─ launch callbacks ─ Rust runtime ─ process end
                                                       ├ objects in runtime_local!
                                                       └ windows (come and go)
                                                          └ components, Views
```

### Embedding in an existing app

In an app Whisker generates, `MainActivity` and `AppDelegate` pass events to
Whisker. When an existing app embeds a `WhiskerView`, those classes belong to that
app, so **the app passes the events itself.**

```kotlin
// The existing app's Activity
override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
    super.onActivityResult(requestCode, resultCode, data)
    WhiskerApp.onActivityResult(this, requestCode, resultCode, data)
}
```

```swift
// The existing app's AppDelegate
func application(_ app: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken token: Data) {
    WhiskerApp.shared.application(app, didRegisterForRemoteNotificationsWithDeviceToken: token)
}
```

- **`WhiskerApp` is the only entry point, and its functions have the platform's
  names and arguments.**
- **Generated apps call the same functions,** so there is no second path that can
  break on its own.
- Whisker does not swizzle platform methods. That would change the existing app
  out of sight.
- On Android, `WhiskerApp.onActivityPreCreated` goes before the Activity's
  `super.onCreate`.
- The app passes only the events its modules need. Without them, Whisker still
  runs and the events simply do not arrive.
- Events right after launch, such as the push token, must be passed before a
  window opens. The existing app calls `WhiskerModuleBehaviors.registerAll()` first,
  at launch, which creates the `AppEvents` objects.
- The view controller and the notification delegate belong to the existing app.
  Whisker does not set them. For a question that a view controller is asked,
  `WhiskerApp` returns `nil` when no module answers.

```swift
override var prefersStatusBarHidden: Bool {
    WhiskerApp.shared.prefersStatusBarHidden(self) ?? super.prefersStatusBarHidden
}
```

## Opening another screen and waiting

Photo pickers, permission requests, sign-in, and purchases are ordinary `async fn`
on every platform.

```rust
async fn pick(&self) -> Result<Option<Photo>, PickError>;
```

On Android, `launchForResult` on `ModuleContext` opens the screen and waits.

```kotlin
override suspend fun pick(): Photo? =
    context.launchForResult(ActivityResultContracts.PickVisualMedia(), request)?.let(::toPhoto)
```

- It takes a standard `ActivityResultContract`, so screens, permissions, and
  `IntentSender` work the same way.
- It throws `ModuleError.Host` when no `ComponentActivity` shows a Whisker view, and
  the module can convert that to its own error.
- If the caller stops waiting, the result is dropped. The opened screen stays
  open.
- An old SDK that needs `startActivityForResult` uses the `onActivityResult`
  event.

On iOS, present over the view controller and turn the delegate or completion into
`async`. Nothing from Whisker is needed.

**If the Activity is destroyed while waiting, its components go away and so does
the waiting call.** A module that wants the result afterwards registers under a
name in advance.

```kotlin
private var pending: Photo? = null
private val picker = context.registerForResult("pick", ActivityResultContracts.PickVisualMedia()) { uri ->
    pending = uri?.let(::toPhoto)   // called only when nothing is waiting
}

override suspend fun pick(): Photo? = picker.launch(request)?.let(::toPhoto)
override fun pendingResult(): Photo? = pending.also { pending = null }
```

- The name is unique within the module and never changes. Android delivers the
  saved result to a registration with the same name.
- Whisker registers again for every new Activity.
- Calling `launch` again while a result is pending throws.

A call from an object in `runtime_local!` outlives the Activity. **It would never
finish, so Whisker ends the wait and returns `ModuleError::Detached` to Rust.** A
result that arrives later goes to `registerForResult`.

## Children laid out by the Host

A platform tab bar or sheet decides the position and size of its children itself.
Such a View lists its child types in `children`.

```rust
#[whisker::view(children = [Tab])]
pub struct NativeTabs { on_select: EventCallback<i32> }

#[whisker::methods(NativeTabs)]
pub trait NativeTabsSpec {
    #[prop] fn set_selected(&self, index: i32);
}

#[whisker::handlers]
impl NativeTabs {
    fn select(&self, index: i32) { self.on_select.run(index); }
}

#[whisker::view(children)]
pub struct Tab {}

#[whisker::methods(Tab)]
pub trait TabSpec {
    #[prop] fn set_title(&self, title: &str);
    #[prop] fn set_badge(&self, badge: Option<&str>);
}
```

```rust
NativeTabs(selected: index, on_select: move |i| index.set(i)) {   // only Tab here
    Tab(title: "Home") {                                          // anything here
        Header()
        ScrollView { … }
    }
    Tab(title: "Settings") { Settings() }
}
```

`Tab` is an ordinary View, not a new kind of declaration. Information about an
item is a prop of `Tab`, and any element can go inside it.

| Contract | Who lays out children | Examples |
|---|---|---|
| `children` | Rust | Cards, blur, glass |
| `children = [Type]` | The Host | Tabs, split view columns, sheets, pagers, map callouts |

**The Host class receives `insertTab(tab, index)` and `removeTab(tab)`.** Whisker
creates the **container** for each child's content, and the author puts it in the
platform component. The parent displays the child View, so the child needs no
`view` of its own.

```swift
final class Tab: TabSpec {
    let controller = UIViewController()

    init(context: ViewContext) { super.init(); controller.view = context.container }

    func setTitle(_ title: String) { controller.tabBarItem.title = title }
    func setBadge(_ badge: String?) { controller.tabBarItem.badgeValue = badge }
}
```

- **Whisker observes the container's size.** There is no function to report it,
  because a forgotten call would break the layout.
- To fit the content, as for a sheet's height, the Host chooses for each axis that
  the content decides.
- Content is not laid out until the first non-zero size arrives. Signals work in
  the meantime.
- Whisker does not pause tabs or pages that are out of sight.
- Signals, context, and inherited text style work as for other children.
- The parent's size does not come from its children. Use a style or `#[measure]`.

### Checking child types

- Only the listed types can be direct children. Components that return them,
  `ForEach`, and `Show` may be in between.
- **A wrong type stops at run time with a message such as "only `Tab` can be
  placed here".** `Children` does not reveal its types at compile time.
- Several types can be listed, as in `[A, B]`, if they are in the same crate.
- A View listed as a child type can only be placed directly under that parent.

### Components with a single content

For something like a sheet, the module's component wraps the content and the app
writes it directly.

```rust
#[component]
pub fn sheet(open: RwSignal<bool>, children: Children) -> Element {
    let content = children.clone();
    render! {
        SheetView(open: open, on_closed: move |_| open.set(false)) {
            SheetContent { Fragment { { content() } } }
        }
    }
}
```

This keeps the content while the sheet is closed. To remove it, use `Show` after
`on_closed`.

With several contents, the app writes `Tab` or `Page` itself. Wrapping each direct
child automatically would turn a component that returns two elements into two
pages.

### Events inside a container

**Events inside a container do not reach ancestors outside it,** neither while
capturing nor while bubbling. Otherwise a tap in a sheet would trigger `on_tap` on
the page below. A handler at the root of the app therefore does not see taps inside
tabs.

### When the platform changes state first

| Case | Handling |
|---|---|
| Tapping a tab, turning a page | The platform switches and sends an event. Rust copies the value to the prop |
| Swiping a sheet away, swiping back | The event is sent after it has closed. Rust updates the prop and removes the child if needed |
| Closing from Rust | A prop starts it. To remove the child, wait for the event |
| Refusing | Disable it with a prop in advance, or answer through a handler that returns a value |

If Rust does not copy the value back, the two disagree. The public component
should take an `RwSignal` and keep both sides in step.

### Items without content

Menu items and map markers are not Views. Pass a `Vec` of `struct`s with ids as a
prop, and receive the chosen id in one event.

## Pointing at another View

Saving an element as an image, or anchoring a share sheet to a button, needs
another element's platform View. A method that takes `&ElementRef` receives it on
the Host: `android.view.View`, `UIView`, `NSView`, a DOM element, or a GTK widget.

```rust
#[whisker::module]
struct Capture {}

#[whisker::methods(Capture)]
trait CaptureSpec {
    fn new() -> Result<Self, ModuleError>;
    async fn capture(&self, target: &ElementRef, format: ImageFormat) -> Result<Vec<u8>, CaptureError>;
}
```

```kotlin
override suspend fun capture(target: View, format: ImageFormat): ByteArray { … }
```

```rust
let card = ElementRef::<View>::new();
render! {
    View(element_ref: card) { … }
    Button(on_tap: move |_| save(card.into()))
}
```

This is the untyped `ElementRef`, which typed references convert to.

| Where | Used for | When the target is not on screen |
|---|---|---|
| An `async fn`, on a View or not | Saving an image, anchoring a sheet or menu | `Detached`, without calling the Host |
| A View operation without a result | The same | Nothing happens |
| A View prop, `Option<&ElementRef>` | Something that keeps pointing, such as the source of an iOS zoom transition | The Host receives "none" |

- **The Host receives it after the screen update.** For a method outside a View,
  the glue waits for the update to finish.
- The work is not cancelled if the target goes away later. The result of a share
  sheet still matters after its button is gone.
- An old `ElementRef` whose window has been destroyed is `Detached`.
- A prop is delivered after all changes of the frame. Whisker sends it again when
  the target disappears or is recreated.
- **It is the View of the whole element, including background and children.**
- **The module only looks at it.** It must not change its position, parent,
  transform, or gestures. The compiler cannot prevent this.
- Elements inside a container, such as a sheet, can be targets too.

These are build errors:

| Written as | Why |
|---|---|
| A method outside a View that takes `ElementRef` and is not `async` | It has to wait for the screen update |
| An `async fn` that takes `ElementRef` without returning `Result` | The target may not be on screen |
| A prop of type `ElementRef` without `Option` | The Host could not learn that the target is gone |

## `NativeSurface`

A GPU render target is a value Whisker provides. `handle()` returns what it is on the
platform, to pass it to libraries such as wgpu.

| Platform | The Host passes | `SurfaceHandle` |
|---|---|---|
| Android | `android.view.Surface` | `AndroidNativeWindow`, an `ANativeWindow` |
| iOS, macOS | `CAMetalLayer` | `CoreAnimationLayer` |
| Web | `HTMLCanvasElement` | `WebCanvas` |
| Windows | A handle from `DCompositionCreateSurfaceHandle` | `DCompSurfaceHandle` |
| Linux | A `NativeSurface` | `Dmabuf`, which takes finished frames to GTK. This is **the opposite direction** from the others |

- **Only a handler that returns `Done` can take one**, and only one. The View that
  passes it knows when Rust has it.
- Whisker converts it and releases it when the last clone is gone.
- The platform can take the target away before that. The View then calls a handler that
  returns `Done`, such as `destroyed`, and Rust stops drawing before it returns.

```rust
#[whisker::view]
pub struct SurfaceView { /* EventCallback fields */ }

#[whisker::methods(SurfaceView)]
pub trait SurfaceViewSpec {}

#[whisker::handlers]
impl SurfaceView {
    fn created(&self, surface: NativeSurface, width: i32, height: i32) -> Done { … }
    fn resized(&self, width: i32, height: i32) -> Done { … }
    /// Returns true to request another frame.
    fn frame(&self, time: f64) -> bool { … }
    fn destroyed(&self) -> Done { … }
}
```

## Passing objects between modules

An object can be an argument or a result of another module's method.

```rust
// The camera module
use whisker_photo::Photo;

async fn take_photo(&self) -> Result<Photo, CameraError>;
```

A photo can go to an image View or an image processing module without being written
to a file.

## App Extensions

An App Extension, such as a widget, runs in its own process and cannot use some
APIs, for example `UIApplication.shared`. A module that supports extensions says so
for `ios` and `macos`:

```toml
ios = { manifest = "ios/Package.swift", app_extension = true }
```

- **Without it, the module cannot be used in an extension,** so an unchecked
  module does not slip in.
- Extension code that depends on a module without the mark is a build error that
  names the module.
- The Swift code of a marked module is compiled with the check for APIs that
  extensions cannot use.
- An extension links only the modules it uses.

| | Inside an extension |
|---|---|
| Per-process state on the Host | Exists separately from the app's. Nothing in memory is shared |
| Exchanging data with the app | Through an App Group container, configured by a plugin |
| `ModuleContext` | Has no window or view controller |
| Platform events | Launch and push tokens do not arrive |
| Views | Cannot be used. Widgets display only SwiftUI |

An Android Service runs in the app's process by default and needs no mark.

## Which features a module needs

| Module | Written with |
|---|---|
| Haptics, storage, paths | Methods on one object in `runtime_local!` |
| Keyboard, safe area | An object in `window_local!` and handlers |
| Location, sensors | An observer object. The platform's settings control the rate |
| Camera | Objects for the session and for each photo |
| Bluetooth | Objects for devices, services, and characteristics. Discovered devices arrive as handler arguments, and disconnecting is a handler of the device |
| Video calls | An object for each track, passed to a View as a prop |
| Files and large transfers | An object for the file, read by calling `async fn read(&self)` repeatedly |
| Purchases, photo picker, share sheet | `async fn`, with `launchForResult` or `registerForResult` on Android |
| Platform maps | `async fn` on the View, markers as a `Vec` of `struct`s, callouts as `children = [Type]` |
| Bottom sheets, platform tabs, split views, pagers | `children = [Type]` |
| Background work, push | An `async fn` handler without `&self` |

### Audio that continues in the background

| Task | Written with |
|---|---|
| Continue after the window closes | A `Player` in `runtime_local!` |
| Show the position | Its signals. A reopened window reads the same ones |
| Lock screen and headset buttons | The Host receives them through `MediaSession` or `MPRemoteCommandCenter` and calls a handler with `&self` |
| A button pressed when no process exists | An Android Service calls a handler without `&self` |
| Declaring the Service, permission for background playback | The module's `AndroidManifest.xml`; a plugin sets `UIBackgroundModes` |

The contract does not say whether Rust or the platform picks the next track:

| Who picks | Written with | Suits |
|---|---|---|
| The platform | A method that passes the list to `ExoPlayer` or `AVQueuePlayer` | A fixed list. It advances even when Rust is not running |
| Rust | A handler for the end of a track, and a method that passes the next one | Tracks chosen on the spot, such as recommendations |

`whisker-audio` will start with the first form.

# Part 3: Mechanism

## Overview

```
app ──▶ a module's struct, trait, impl (Rust, by the author)
            │
    ┌───────┴──────────┐
    ▼                  ▼
generated glue     a Rust implementation, called directly
    │              (Linux, Windows, platform-independent)
    ▼
Kotlin / Swift / TypeScript (by the author)
```

| Layer | Contents |
|---|---|
| The app and modules | audio, haptics, push, … |
| `whisker.ui`, itself a module | Windows, frames, rendering, measurement, input, `View` / `Text` / `ScrollView` |
| The base | Loading the Rust library and starting the runtime; registering classes and checking contracts; running on the UI thread and waking Rust; object identity, lifetime, and value conversion |

Only the base stays outside the module mechanism, because it starts that
mechanism. **Modules do not depend on `whisker.ui`** unless they have a View.
Signals, layout, and animation are ordinary Rust libraries, not contracts.

**The contract has two levels: objects, then Views.** `whisker.ui` creates and
updates Views with the frames that its `Window` applies. So `Window` and the code that
applies a frame use only objects, with their methods and handlers. They never use
`#[whisker::view]` or `ElementRef`, or the mechanism would depend on itself.

### Runtime and windows

**A process has one runtime. Components belong to a window and are cleaned up with
it.**

| | Scope |
|---|---|
| Runtime, `runtime_local!` | Process, shared by all windows |
| `app()`, components, Views, layout, `window_local!` | Window |

- **Whoever needs the runtime first starts it,** whether a `WhiskerView` or a
  handler called by a Service. Both use the same entry point, which creates one
  runtime no matter how often it is used.
- **Nothing relies on Android's `Application` class.** In an existing app it does
  not belong to Whisker.
- A reopened window runs `app()` from the beginning, as does a recreated Activity.
  Elements are not carried over.
- **An ordinary app can briefly have two windows.** Android may create the new
  Activity before destroying the old one.
- When all windows are closed, the runtime and `runtime_local!` stay. There is no
  public function that ends only the runtime.
- Each Owner remembers its window. Children inherit it, and
  `Owner::detached_root()` takes it from where it is called. The contents of
  `runtime_local!` belong to no window.
- Cleanup runs inside the window it belongs to. Closing a window cleans up its
  components first and then `window_local!`.

Embedding stays a matter of adding a `WhiskerView`:

```kotlin
container.addView(WhiskerView(context))
```

Two of them each show `app()` and share `runtime_local!`. Closing Whisker's window
and returning to the existing app does not stop, for example, music kept in
`runtime_local!`.

## Generation and linking

`whisker run` and `whisker build`:

1. find modules among the dependencies;
2. find annotated items in each crate's source and generate the Kotlin, Swift, and
   TypeScript base classes and glue;
3. place the glue under the app's `gen/`. The Host files stay in the module and are
   compiled together with the glue;
4. generate the registration of all classes. Rust implementations need neither
   this nor glue: the annotated `trait` refers to them;
5. add everything to the Gradle and Xcode projects. On the Web, add the JavaScript
   with types erased.

- A check value confirms that the types read from source match those the compiler
  saw. It is compared when Rust first creates an object of a class, and when the
  Host calls a handler without `&self`, so that startup does no work for modules the
  app has not used.
- Generated code is not committed, and crates from crates.io are not modified.
- `Package.swift` and `build.gradle.kts` do not mention the glue. Gradle gets an
  extra source folder. SwiftPM only compiles files below a package, so `gen/`
  contains a folder with the glue and links to the module's own files.
- `whisker module generate` writes the same files locally for editor completion. It
  is optional.
- A standard plugin, `whisker-modules`, links the modules, so that they reach the
  Host project by the plugin mechanism like everything else.
- **The CLI aligns every module's Whisker SDK version with the app's.** Glue uses
  the SDK and breaks when versions differ. A module states versions only for its
  external libraries.

## Runtime rules

| Topic | Rule |
|---|---|
| Threads | The UI thread. Exceptions: notifications, and starting and completing `async` calls, work from any thread |
| Order | Notifications and `async` completions arrive in the order they were sent. A handler with an answer can overtake them |
| Reentrancy | While Rust runs on the UI thread, the Host can synchronously call only an object's handler with an answer. A synchronous handler without `&self` is called only when Rust is not running |
| View operations | Always run after props changed earlier in the same work |
| Exceptions and panics | Never cross a language boundary |
| Contract mismatch | Creating the first object of a class, or calling a handler without `&self`, stops the app, names the class, and asks for a rebuild |
| Hot Reload | Applies to Rust bodies. A contract change needs a rebuild |
| Calls that take `ElementRef` | Reach the Host after the screen update, and not at all without a target |
| Size of a Host container | A change lays out at once if Rust is idle, otherwise once right after the current work |
| Closing a window | Cleans up its Views, then objects created by its components, then `window_local!`, newest first |
| Ending the runtime | Cleans up the remaining windows, then `runtime_local!`, newest first. On Android and iOS this normally does not run |
| Object ids | Never reused within a process, so an old object cannot point at a new one |

A module's contract and its implementations ship in one crate, so contracts have no
version of their own.

### Nested event loops

A platform dialog or menu shown synchronously runs an event loop before it returns.
If that happens inside a method Rust called, the next frame arrives while Rust is
running. This is mostly a macOS and Windows matter.

**One gate at the base's entry checks whether Rust is running before anything
touches the runtime.**

- Input and notifications wait there and are delivered right after the current work,
  in the order they arrived.
- Frames merge into one, which runs at the next screen update.
- Pausing, resuming, and ending wait too. When the runtime ends, the screen goes away
  at once and the Host is not called again. Rust cleans up right after the current
  work.
- Object handlers with an answer still pass.
- `async` bodies of Hosts written in Rust wait until the current work ends.
- Rust is not asked whether it uses a wheel event or
  [a key](#keys-and-shortcuts): the answer is "no", and the platform handles it.

Making such a method `async` is not enough. If its body blocks inside a job on the
macOS main queue, frames continue, but every other `Task` and `DispatchQueue.main`
job waits until the dialog closes. Hence the rule under [Waiting](#waiting).

- An external library may still block, so **on iOS and macOS the base wakes Rust
  through the run loop's common modes, not the main queue.**
- The compiler cannot enforce the rule. In development, a frame that arrives while
  Rust is running logs a warning with the name of the blocking method.

## Below the boundary

Authors do not see this layer.

- Methods and handlers are called by number. Names are looked up only during
  registration.
- A method's numbers, booleans, and cases of an `enum` without values are passed
  directly. A handler's arguments are packed into one byte buffer, like a `struct`.
- Strings are `jstring` on Android, and a pointer and length on iOS.
- A `struct`, `enum` with values, `Option`, list, or map is packed into one byte
  buffer, because creating objects one by one through JNI is slow.
- A typed error is packed with a number that identifies its type, so a method that
  throws an error of another method gives `ModuleError::Host`.
- The transport is a table of C functions on iOS, static JNI methods on Android,
  and `wasm-bindgen` on the Web.

## Built-in elements and rendering

**The Host's built-in elements (`View`, `Text`, and `ScrollView`) use the same
contract as every module.** `List` is built on `ScrollView` in Rust. `Image` and
`Input` are ordinary modules.

`whisker.ui` merges scroll notifications into one per frame before sending them,
adding up the distances and keeping the moment the finger lifts separate.

### Windows and frames

Besides elements, the contract of `whisker.ui` contains (excerpt):

```rust
#[whisker::module]
pub struct Window {}

#[whisker::methods(Window)]
pub trait WindowSpec {
    /// Opens a window from Rust.
    fn new(options: WindowOptions) -> Result<Self, UiError>;
    fn request_frame(&self);
    fn measure(&self, requests: &[u8]) -> Vec<u8>;
    fn present(&self, frame: &[u8]);
    /// Says in advance whether closing has to be confirmed.
    fn set_close_guarded(&self, guarded: bool);
    /// The shortcuts that are active now. The Host matches keys against them.
    fn set_shortcuts(&self, shortcuts: Vec<ShortcutEntry>);
}

#[whisker::handlers]
impl Window {
    /// Called when the Host has created a window.
    fn created(window: Window, metrics: WindowMetrics) { … }
    /// Called synchronously by the Host on every frame.
    fn frame(&self, input: FrameInput) -> FrameResult { … }
    fn event(&self, event: WindowEvent) -> Done { … }
    /// Returns true if the window may close.
    async fn confirm_close(&self) -> bool { … }
    /// Asks from the focused element outward. Returns true if the key was used.
    fn key(&self, event: KeyEvent, target: Option<ElementId>) -> bool { … }
    fn shortcut(&self, id: u32) { … }
}
```

- **The entry point is the creation of a window, not a frame.** `created` starts
  that window's `app()`. A recreated Activity calls it with a new `Window`. Only a
  window opened from Rust starts with `new` instead.
- **`Window` has no special rules.** When the platform closes it, the Host calls
  `event`, waits for Rust to clean up, and then calls `end()`. `whisker.ui` keeps
  the received `Window` as a `Shared`.
- The Host's `close` decides what `close()` from Rust does: it closes a desktop
  window and does nothing on a phone.

### Apps without a window

A desktop app can run with no window, for example as a tray icon. **The return type
of `app()` decides this.** There is no setting for it.

| Written as | At startup | Ends |
|---|---|---|
| `fn app() -> Element` | Opens one window | When the last window closes |
| `fn app()`, returning nothing | Opens no window | When the app calls `app::exit()` |

```rust
#[whisker::main]
fn app() {
    TRAY.with(|_| ());              // shows the tray icon
    app::on_reopen(show_main);      // a Dock click, a second launch
    show_main();                    // to open a window at startup as well
}

fn show_main() {
    if let Some(window) = MAIN.with(Cell::get) {
        return window.focus();
    }
    let _ = window::open(WindowOptions::new("Notes"), || {
        MAIN.with(|main| main.set(Some(window::current())));
        on_cleanup(|| MAIN.with(|main| main.set(None)));
        render! { Home() }
    });
}
```

- **`window::open` takes the window and its content together.** It works with both
  forms of `app()` and returns `Err` on Android, iOS, and the Web.
- The Quit menu and logging out end the app in both forms.
- An `app()` that returns nothing is a build error on Android, iOS, and the Web. An
  app that shares code writes two under `cfg`. Any other return type is a compile
  error.
- **`app::on_reopen` treats a Dock click on macOS and a second launch on Windows and
  Linux as the same thing.** It runs even while a window is open, so the example
  keeps its window in `MAIN`, a `runtime_local!`. Without a registration, Whisker
  brings the existing window to the front.
- `app::exit()` ends a desktop app. On Android it does what the back button does when
  nothing handles it. On iOS and the Web it does nothing.

### Confirming that a window may close

This lets an app stop a window from closing over unsaved changes. The app registers
**only while it is needed**.

```rust
let guard = window::on_close(async move || {
    ask_to_save().await != Choice::Cancel    // true: it may close
});
// Drop the guard once the changes are saved.
```

- Without a registration the window closes at once. The guard works like the one
  from `back::on_back`.
- Several in one window are asked newest first, and one refusal is enough. If a
  guard is dropped while it is being asked, it counts as no objection.
- **Quitting asks every window that has one, and quits only when all agree.** If one
  refuses, no window closes.
- Another attempt to close while asking adds no question and shares the answer.
- Unlike `on_back`, registrations on pages that are out of sight are asked too, so
  that no changes are lost.
- **Closing or exiting from app code does not ask.** Neither does quitting without
  any window, since a registration belongs to one.

**The platform wants its answer at once and cannot wait for an `async` one.**
`set_close_guarded` therefore tells the Host in advance. If it is set, the Host
first answers "do not close", calls `confirm_close`, and closes the window itself if
the answer is `true`. After that, closing continues as usual through `event` and
`end()`.

| Case | Behavior |
|---|---|
| Closing a window, the Quit menu | As above |
| Logging out on macOS | `terminateLater` holds the logout, and the Host answers before the deadline. It is not used for the Quit menu: when quitting starts inside a main-queue job, no `Task` runs and the answer never comes |
| Logging out on Windows | `WM_QUERYENDSESSION` is refused at once with a reason, and then the app asks. The user can end the app without waiting |
| Logging out on Linux | Only where the desktop has session management |
| Web | `beforeunload` shows the browser's own dialog. The registered code does not run |
| Android, iOS | Nobody asks. Save when the window goes to the background |

An exit requested from Rust happens after the current Rust work, in a new turn of
the event loop.

### Keys and shortcuts

Key events and shortcuts are separate.

| | Key event | Shortcut |
|---|---|---|
| Used for | Moving through a list, sending with Enter, games | Cmd+S to save, Cmd+K to search |
| Written on | An element | The window |
| Matched by | App code | The Host, because each platform treats keyboard layouts differently |

```rust
// Keys on an element. Returning true stops the event here.
render! {
    View(
        focusable: true,
        on_key_down: move |e: KeyEvent| match e.key {
            Key::Down => { select_next(); true }
            _ => false,
        },
    ) { … }
}

// A shortcut on the window. Dropping the guard removes it.
const SAVE: Shortcut = Shortcut::new(Key::Char('s')).primary();
let guard = window::on_shortcut(SAVE, move || save());
```

- `primary()` is Cmd on Apple platforms and Ctrl elsewhere.
- `on_shortcut` follows `back::on_back`: the newest registration of a key wins, and
  those on pages out of sight are inactive.
- `KeyEvent` has the key, its physical position (`code`), the modifiers, and whether
  it is a repeat.
- **Every View has `focusable`, `focus()`, `blur()`, `on_focus`, `on_blur`,
  `on_key_down`, and `on_key_up`.** Module authors do not write them.
- `on_key_up` may never arrive, for example when the user switches to another app
  while holding the key.

A key goes through these steps:

1. **While an input method is composing, every key belongs to it.** Whisker does not
   see them.
2. **`on_key_down` is asked from the focused element outward,** before the focused
   View handles the key itself, even if that View comes from a module.
3. Shortcuts.
4. The platform's menu.
5. What the focused component normally does, such as typing.

**While a text field has focus, the keys it needs for typing and standard editing
are never shortcuts.** Copy, paste, undo, and moving the caret belong to the field.

- **iOS:** a text field receives keys first. Whisker's `Input` and focusable Views
  ask Whisker before using them. For platform components such as a web view, only
  unused keys arrive.
- **Web:** keys the browser takes, such as Ctrl+W, do not arrive.
- **Embedding:** Whisker receives keys only while focus is inside the `WhiskerView`.
- A shortcut that works while another app is in front is an ordinary module.
- Key events cannot be used to build a text field, because they do not cover
  composition. Use `Input` or a module View.

### What every View shares

Position, size, background, transform, opacity, clipping, accessibility, hit
testing, taps, focus, and keys apply to a map or a text field as much as to `View`.
**Whisker implements these once, in a common contract `Element` that every View
inherits.** Module authors do not write them.

`whisker.ui` keeps a table of elements for each window and resolves an `ElementRef`
to a platform View. The module receives only the View.

### Containers for children laid out by the Host

`children = [Type]` needs two things from `whisker.ui`:

- **Size.** A change of the container's size reaches Rust the way a window's size
  does.
- **Touch.** A platform sheet is outside the `WhiskerView`, so the container receives
  touches itself, and hit testing uses its coordinates.

In Rust, the content stays in the same tree. The container's size is fixed to what
the Host reports and does not take part in the layout around it. Outer hit testing
does not look inside it, and coordinates inside start at the container.

### Frame transport

Creating and reordering Views, props, operations, and calls to the common contract
are sent to the Host as one batch per frame (`present`), packed into one byte buffer,
so that no object is created per operation. Its layout belongs to `whisker.ui` and is
not part of the contract that the two sides check against each other.

**Rust checks every change before it enters a batch, and the Host reads the batch
once.** A batch that the Host cannot apply is a bug in Whisker, and it stops the app,
because the screen would be half updated. Rebuilding the screen instead would lose
scroll positions, typed text, and the state of videos.

The Hosts of Linux and the Web are Rust, so they get a frame as Rust values instead of
bytes. They can still reject it, and Rust then sends the whole screen again.

**This batch is not another contract. It is how View contracts are carried.**
Built-in elements and module Views take the same path, so there is no shortcut for
built-in ones.

`Text` has one exception, `children = rich_text`, which only `whisker.ui` can use.
Drawing reuses the measured paragraph, and Views can sit inside the text, so it is
tied to Whisker's internals.

# What the design leaves out

| Not included | Why |
|---|---|
| Closures across the boundary, and subscriptions | Handlers cover calls from the Host, and an object's lifetime covers starting and stopping |
| Making every call from the Host synchronous | Each module would have to move notifications to the UI thread itself, and more calls would interrupt running Rust code |
| Delivering only the latest value | Repeated `set` calls already cause one update, and platform settings reduce the rate |
| Data borrowed for one call, as an attribute | It would only serve speed, and copying is fast enough. It can be added without breaking contracts |
| A stream type | Calling an `async fn` repeatedly is enough, and the reader sets the pace |
| Modules calling each other freely in Kotlin or Swift | Rust connects modules. Only objects are passed between them |
| Convenience types such as `Duration` | There would be no end to them. A public `struct` can wrap the object |
| An annotation for objects that exist once | `runtime_local!` is enough. An annotation would need its own rules for lifetime, state, and answers |
| Combining all answers to a question such as orientation | "Portrait only" and "landscape only" together allow nothing |
| Forwarding the quit question to every module | It would be unclear who refused. The app knows about unsaved changes |
| Registering in advance which keys to consume | Rust runs on the UI thread, so `on_key_down` can answer at once |
| A setting for running without a window | Separate settings for startup and exit can contradict each other. The return type of `app()` decides both |
| A public function that ends only the runtime | Nothing needs it. Windows clean up their components, and `close()` ends an object |
| Providing per-window values through a wrapper component | A module cannot put context around the whole window, so every app would have to wrap `app()` |
| An attribute for a signal's starting value | `impl Default` is enough |
| `pub fn` inside a `trait` | It is not valid Rust and would be confused with it |
| An annotation for objects the Host may end | Forgetting it would crash at run time. Disconnecting devices make it the general case |
| Objects that end with their last clone | A closure captures only the fields it uses, so showing just a signal would end the object while in use |
| Handles without methods | The same thing would be described in the contract and again in the public API |
| A `mod` around the contract | Annotations on each item are enough |
| An annotation for handlers that run before the app | Leaving out `&self` says it |
| A reference type per View, such as `VideoRef` | `ElementRef<Video>` is enough |
| Declarations such as `extern "Java"` | One contract serves several platforms, Rust implementations, and test fakes |
| Declaring functions one by one | A `trait` can be implemented by Hosts and fakes alike |
| Passing the place for children as a prop | It cannot express a changing number of children or props for each |
| Pointing at a View by a string id | Mistakes and duplicates would not be found at compile time |
| Passing only another View's position | Not enough to save an image or run a zoom transition |
| A Web Host in Rust with `web-sys` | It differs from other Hosts, needs another way to call handlers, and is slow when it calls the DOM one step at a time |
| Kotlin or Swift as the source of truth | There are several Hosts, and they would drift apart |

## Not covered

| Case | What it would need |
|---|---|
| Another module using the `UIScrollView` inside Whisker's `ScrollView` | A way to pass a platform component from inside an element. `ElementRef` gives only the outer View |
| Drawing in Rust relative to an element's position on screen | A Rust API for that position, separate from this contract |
| Processing a camera feed on the GPU before showing it | Passing platform images to the GPU without a copy |
| Synthesizing audio in real time | Using the platform's audio API directly from Rust. Delays are not acceptable, so it does not go through a contract |
| Showing different content in each embedded `WhiskerView` | A way to choose the content. All of them show the same `app()` |
| Whisker Views in App Extensions that have UI, such as a keyboard | Not investigated |
| Arbitrating gestures with platform components, such as a pager against horizontal scrolling | A design for the input system |
| Nesting SwiftUI or Compose components of different modules directly | A View contract for SwiftUI and Compose. Whisker elements can be placed inside each of them |
| Writing a widget's UI in Rust | A plugin that creates the target, and a separate library |
