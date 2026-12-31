//! One window and the runtime instance that fills it.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};

use gtk::glib::translate::ToGlibPtr;
use gtk::prelude::*;
use gtk::{gdk, glib};
use gtk4 as gtk;
use whisker::runtime::RuntimeWakeHandle;
use whisker::runtime::app_host::WindowContent;
use whisker::{ElementRegistry, RuntimeInstance, RuntimeLifecycle, SurfaceRuntime};
use whisker_driver::shared_runtime::shared_runtime;
use whisker_engine::LayoutOptions;
use whisker_protocol::{
    CapabilityEntry, CapabilitySupport, InputEvent, InputEventKind, InputPoint, NodeId, PointerId,
    PointerInput, PointerKind, ProtocolVersion, RenderCapabilities, RenderCapability, SurfaceId,
    WhiskerValue,
};
use whisker_style::StyleEnvironment;

use crate::LinuxError;
use crate::app::{AppParts, later};
use crate::node::NodeWidget;
use crate::scene::{GtkFrameSink, SharedScrollFeedback, max_scroll_offset};
use crate::text::PangoMeasurementProvider;

type ViewFrame = Box<dyn FnOnce(f64)>;

thread_local! {
    /// The open windows, the one that was active last at the end.
    static WINDOWS: RefCell<Vec<Rc<LinuxWindow>>> = const { RefCell::new(Vec::new()) };
}

#[cfg(feature = "hot-reload")]
type HotReload = whisker_dev_runtime::NativeHotReload;

#[cfg(not(feature = "hot-reload"))]
struct HotReload;

#[cfg(not(feature = "hot-reload"))]
impl HotReload {
    fn new(
        _wake: RuntimeWakeHandle,
        _content: WindowContent,
        _application_hash: fn() -> u64,
    ) -> Self {
        Self
    }

    fn apply(&mut self, _runtime: &RuntimeInstance) -> Result<bool, String> {
        Ok(false)
    }

    fn record_frame(&self, _timing: Option<whisker::runtime::FrameTiming>) {}
}

const ROOT_FONT_SIZE: f32 = 14.0;
const MOUSE_POINTER: u64 = 1;

pub(crate) fn host_capabilities() -> RenderCapabilities {
    let native = [
        RenderCapability::EllipticalBorderRadius,
        RenderCapability::VisualEffects,
        RenderCapability::TextEffects,
        RenderCapability::TextTypography,
        RenderCapability::RichText,
        RenderCapability::Cursor,
        RenderCapability::ResourceLifecycle,
        RenderCapability::LinearGradients,
        RenderCapability::RadialGradients,
        RenderCapability::ConicGradients,
        RenderCapability::BackgroundGeometry,
        RenderCapability::BackgroundLayerStacking,
        RenderCapability::BackgroundImageResources,
    ]
    .map(|capability| CapabilityEntry {
        capability,
        support: CapabilitySupport::Native,
    });
    // GSK cannot sample pixels painted behind a node.
    let emulated = CapabilityEntry {
        capability: RenderCapability::BackdropBlur,
        support: CapabilitySupport::Emulated,
    };
    RenderCapabilities::new(
        ProtocolVersion::CURRENT,
        native.into_iter().chain([emulated]),
    )
    .expect("GTK capability profile is unique")
}

pub(crate) struct LinuxWindow {
    /// Never given out twice, for wakes from other threads.
    number: u64,
    pub(crate) window: gtk::ApplicationWindow,
    surface: NodeWidget,
    runtime: RuntimeInstance,
    content: WindowContent,
    hot_reload: RefCell<HotReload>,
    feedback: SharedScrollFeedback,
    /// Borrowed while a frame runs, during which other GTK callbacks can arrive.
    frame: RefCell<FrameState>,
    frame_scheduled: Cell<bool>,
    view_frames: RefCell<Vec<ViewFrame>>,
    running_view_frames: Cell<bool>,
}

struct FrameState {
    measurements: PangoMeasurementProvider,
    frames: GtkFrameSink,
    viewport: (f32, f32, f32),
    viewport_epoch: u32,
    environment_epoch: u64,
}

impl LinuxWindow {
    /// Creates a window that shows nothing until [`Self::mount`].
    pub(crate) fn open(
        parts: &AppParts,
        title: &str,
        (width, height): (i32, i32),
    ) -> Result<Rc<Self>, LinuxError> {
        let surface = NodeWidget::new();
        surface.state_mut().hit_target = true;
        surface.set_hexpand(true);
        surface.set_vexpand(true);
        let [red, green, blue] = parts.background_rgb;
        surface.state_mut().background = Some(gdk::RGBA::new(
            f32::from(red) / 255.0,
            f32::from(green) / 255.0,
            f32::from(blue) / 255.0,
            1.0,
        ));

        let elements = ElementRegistry::standard_with_linked_providers()
            .map_err(|error| LinuxError(format!("build element registry: {error}")))?;
        let capabilities = host_capabilities()
            .negotiate(ProtocolVersion::CURRENT)
            .map_err(|error| LinuxError(format!("negotiate GTK Host capabilities: {error}")))?;
        let surface_id = SurfaceId::new(1).expect("the GTK surface id is non-zero");
        let viewport = (1.0, 1.0, surface.scale_factor() as f32);
        let runtime_surface = SurfaceRuntime::with_element_registry_and_protocol(
            surface_id,
            StyleEnvironment::new(viewport.0, viewport.1, viewport.2, ROOT_FONT_SIZE),
            elements.clone(),
            capabilities.protocol(),
        );
        static LAST: AtomicU64 = AtomicU64::new(0);
        let number = LAST.fetch_add(1, Ordering::Relaxed);
        let wake = RuntimeWakeHandle::new(move || {
            glib::MainContext::default().invoke(move || {
                if let Some(window) = find(|window| window.number == number) {
                    window.request_frame();
                }
            });
        });
        let runtime =
            RuntimeInstance::with_shared_context(&shared_runtime(), runtime_surface, wake.clone());
        let content = runtime.content(parts.application).ok_or_else(|| {
            LinuxError("an `app()` that returns nothing has no content for this window".into())
        })?;
        let measurements = PangoMeasurementProvider::new(crate::text::new_context());
        let frames = GtkFrameSink::new(
            surface.clone(),
            surface_id,
            elements.registrations(),
            capabilities,
            measurements.prepared(),
            measurements.context().clone(),
        );
        let window = gtk::ApplicationWindow::builder()
            .application(&parts.app)
            .title(title)
            .default_width(width)
            .default_height(height)
            .child(&surface)
            .build();
        let opened = Rc::new(Self {
            number,
            window,
            feedback: frames.feedback(),
            surface,
            runtime,
            hot_reload: RefCell::new(HotReload::new(
                wake,
                content.clone(),
                parts.application_hash,
            )),
            content,
            frame: RefCell::new(FrameState {
                measurements,
                frames,
                viewport,
                viewport_epoch: 1,
                environment_epoch: 1,
            }),
            frame_scheduled: Cell::new(false),
            view_frames: RefCell::default(),
            running_view_frames: Cell::new(false),
        });
        opened.runtime.set_host(opened.host());
        opened.connect_window();
        opened.install_input();
        WINDOWS.with_borrow_mut(|windows| windows.push(opened.clone()));
        Ok(opened)
    }

    /// What the runtime knows this window by.
    fn host(self: &Rc<Self>) -> *mut c_void {
        Rc::as_ptr(self).cast_mut().cast()
    }

    fn connect_window(self: &Rc<Self>) {
        let on_this = |run: fn(&Rc<Self>)| {
            let window = Rc::downgrade(self);
            move || {
                if let Some(window) = window.upgrade() {
                    run(&window);
                }
            }
        };
        self.surface
            .set_resize_callback(Box::new(on_this(Self::request_frame)));
        let closed = on_this(Self::closed);
        self.window.connect_close_request(move |_| {
            closed();
            glib::Propagation::Proceed
        });
        let activated = on_this(Self::activated);
        self.window.connect_is_active_notify(move |_| activated());
        let seen = on_this(Self::visibility_changed);
        self.window.connect_realize(move |window| {
            let toplevel = window.surface().and_downcast::<gdk::Toplevel>();
            if let Some(toplevel) = toplevel {
                let seen = seen.clone();
                toplevel.connect_state_notify(move |_| seen());
            }
        });
    }

    /// Builds the content and shows the window. Rust must not be running.
    pub(crate) fn mount(self: &Rc<Self>) -> Result<(), LinuxError> {
        let content = self.content.clone();
        self.runtime
            .mount(move || content())
            .map_err(|error| LinuxError(format!("mount Whisker application: {error}")))?;
        self.window.present();
        self.request_frame();
        Ok(())
    }

    /// Gives the content this size. GTK counts a title bar that it draws itself as a part of the
    /// window.
    pub(crate) fn set_content_size(&self, width: i32, height: i32) {
        WidgetExt::realize(&self.window);
        let title_bar =
            std::iter::successors(self.window.first_child(), |child| child.next_sibling())
                .find(|child| child.has_css_class("titlebar"));
        let title_height = title_bar.map_or(0, |bar| bar.measure(gtk::Orientation::Vertical, -1).1);
        self.window.set_default_size(width, height + title_height);
    }

    /// Ends what runs in the window. GTK closes the window itself.
    pub(crate) fn closed(self: &Rc<Self>) {
        WINDOWS.with_borrow_mut(|windows| windows.retain(|window| !Rc::ptr_eq(window, self)));
        self.runtime.set_host(std::ptr::null_mut());
        self.outside_rust(|window| {
            // Dropping the instance is enough for a window that never showed its content.
            let _ = window.runtime.unmount();
        });
    }

    fn activated(self: &Rc<Self>) {
        if !self.window.is_active() {
            return;
        }
        WINDOWS.with_borrow_mut(|windows| {
            if let Some(index) = windows.iter().position(|window| Rc::ptr_eq(window, self)) {
                windows[index..].rotate_left(1);
            }
        });
    }

    /// GTK draws no frames for a window that nobody can see, so the event loop runs its tasks.
    fn visibility_changed(self: &Rc<Self>) {
        self.outside_rust(|window| {
            let toplevel = window.window.surface().and_downcast::<gdk::Toplevel>();
            let hidden = toplevel.is_some_and(|toplevel| {
                let unseen = gdk::ToplevelState::MINIMIZED | gdk::ToplevelState::SUSPENDED;
                toplevel.state().intersects(unseen)
            });
            let changed = match (window.runtime.lifecycle(), hidden) {
                (RuntimeLifecycle::Running, true) => window.runtime.pause(),
                (RuntimeLifecycle::Paused, false) => window.runtime.resume(),
                _ => return,
            };
            if let Err(error) = changed {
                eprintln!("whisker: {error}");
            }
        });
    }

    /// Runs `work` now, or once the Rust code that is running below the caller has returned.
    fn outside_rust(self: &Rc<Self>, work: fn(&Rc<Self>)) {
        if self.runtime.is_running() {
            let window = self.clone();
            self.runtime.after_current_work(move || work(&window));
        } else {
            work(self);
        }
    }

    pub(crate) fn request_frame(self: &Rc<Self>) {
        // The tick that follows the View frames picks up anything they wake.
        if self.running_view_frames.get() || self.frame_scheduled.replace(true) {
            return;
        }
        let window = Rc::downgrade(self);
        self.surface.add_tick_callback(move |_, clock| {
            if let Some(window) = window.upgrade() {
                window.run_frame(clock.frame_time() as f64 / 1000.0);
            }
            glib::ControlFlow::Break
        });
    }

    fn run_frame(self: &Rc<Self>, timestamp_ms: f64) {
        self.frame_scheduled.set(false);
        if self
            .runtime
            .hold_frame(|message| eprintln!("whisker: {message}"))
        {
            return;
        }
        // The frame that `resume` asks for follows.
        if self.runtime.lifecycle() != RuntimeLifecycle::Running {
            return;
        }
        self.run_view_frames(timestamp_ms);
        match self.drive_frame(timestamp_ms) {
            Ok(true) => self.request_frame(),
            Ok(false) => {}
            Err(error) => eprintln!("whisker: {error}"),
        }
        if !self.view_frames.borrow().is_empty() {
            self.request_frame();
        }
    }

    fn run_view_frames(&self, timestamp_ms: f64) {
        let due = self.view_frames.take();
        if due.is_empty() {
            return;
        }
        self.running_view_frames.set(true);
        for callback in due {
            callback(timestamp_ms);
        }
        self.running_view_frames.set(false);
    }

    fn drive_frame(&self, timestamp_ms: f64) -> Result<bool, LinuxError> {
        let current = (
            self.surface.width() as f32,
            self.surface.height() as f32,
            self.surface.scale_factor() as f32,
        );
        if current.0 <= 0.0 || current.1 <= 0.0 {
            return Ok(false);
        }
        if let Err(error) = self.hot_reload.borrow_mut().apply(&self.runtime) {
            eprintln!("whisker: hot reload failed: {error}");
        }
        self.dispatch_provider_events(timestamp_ms)?;
        let mut frame = self.frame.borrow_mut();
        let FrameState {
            measurements,
            frames,
            viewport,
            viewport_epoch,
            environment_epoch,
        } = &mut *frame;
        if current != *viewport {
            *viewport = current;
            *viewport_epoch = viewport_epoch.wrapping_add(1).max(1);
            *environment_epoch = environment_epoch.wrapping_add(1).max(1);
        }
        let drive = self
            .runtime
            .drive_frame(
                timestamp_ms,
                StyleEnvironment::new(viewport.0, viewport.1, viewport.2, ROOT_FONT_SIZE),
                *environment_epoch,
                *viewport_epoch,
                measurements,
                frames,
                LayoutOptions::default(),
            )
            .map_err(|error| LinuxError(format!("drive GTK frame: {error}")))?;
        drop(frame);
        self.hot_reload.borrow().record_frame(drive.timing);
        Ok(drive.needs_frame)
    }

    fn dispatch_provider_events(&self, timestamp_ms: f64) -> Result<(), LinuxError> {
        let events = self.feedback.borrow_mut().take_events();
        for event in events {
            let presentation = self.feedback.borrow_mut().take_presentation_updates();
            self.runtime
                .dispatch_input_with_presentation(
                    &InputEvent {
                        presentation_revision: None,
                        surface: self.runtime.surface().surface(),
                        timestamp_ms,
                        kind: InputEventKind::Named(event.name),
                        pointer: None,
                        target: Some(event.target),
                        detail: event.detail,
                    },
                    &presentation,
                )
                .map_err(|error| LinuxError(format!("dispatch GTK element event: {error}")))?;
        }
        Ok(())
    }

    pub(crate) fn dispatch_pointer(
        &self,
        kind: InputEventKind,
        pointer: PointerInput,
        timestamp_ms: f64,
    ) -> Result<(), LinuxError> {
        let presentation = self.feedback.borrow_mut().take_presentation_updates();
        let event = InputEvent {
            presentation_revision: None,
            surface: self.runtime.surface().surface(),
            timestamp_ms,
            kind,
            pointer: Some(pointer),
            target: None,
            detail: WhiskerValue::Null,
        };
        self.runtime
            .dispatch_input_with_presentation(&event, &presentation)
            .map(|_| ())
            .map_err(|error| LinuxError(format!("dispatch GTK pointer input: {error}")))
    }

    /// Dispatches a wheel with deltas in logical pixels and returns whether a catching listener took
    /// it, in which case the Host must not scroll.
    pub(crate) fn dispatch_wheel(
        &self,
        point: InputPoint,
        delta: [f32; 2],
        ctrl_key: bool,
        timestamp_ms: f64,
    ) -> Result<bool, LinuxError> {
        if self.runtime.is_running() {
            return Ok(false);
        }
        let mut detail = vec![
            ("deltaX", WhiskerValue::Float(f64::from(delta[0]))),
            ("deltaY", WhiskerValue::Float(f64::from(delta[1]))),
            ("ctrlKey", WhiskerValue::Bool(ctrl_key)),
        ];
        if !ctrl_key
            && let Some((scroller, _)) =
                scroller_at(&self.surface, &self.frame.borrow().frames, point, delta)
        {
            detail.push(("scroller", WhiskerValue::Int(scroller.get() as i64)));
        }
        let presentation = self.feedback.borrow_mut().take_presentation_updates();
        let event = InputEvent {
            presentation_revision: None,
            surface: self.runtime.surface().surface(),
            timestamp_ms,
            kind: InputEventKind::Wheel,
            pointer: Some(PointerInput {
                id: PointerId::new(1).expect("non-zero"),
                kind: PointerKind::Mouse,
                position: point,
                buttons: 0,
                changed_button: -1,
            }),
            target: None,
            detail: WhiskerValue::map(detail),
        };
        self.runtime
            .dispatch_input_with_presentation(&event, &presentation)
            .map(|dispatch| dispatch.caught)
            .map_err(|error| LinuxError(format!("dispatch GTK wheel input: {error}")))
    }

    /// Scrolls the native ScrollView under `point` and returns whether one took the delta.
    fn scroll_at(self: &Rc<Self>, point: InputPoint, delta: [f32; 2]) -> bool {
        let Ok(frame) = self.frame.try_borrow() else {
            // The frame that is running below ends before the next turn of the event loop.
            let window = self.clone();
            self.runtime.after_current_work(move || {
                later(move || {
                    if window.scroll_at(point, delta) {
                        window.request_frame();
                    }
                });
            });
            return true;
        };
        scroller_at(&self.surface, &frame.frames, point, delta)
            .is_some_and(|(id, offset)| frame.frames.scroll_to(id, offset))
    }

    fn update_cursor(&self, point: InputPoint) {
        let node = self
            .surface
            .hit_test(point.x, point.y)
            .and_then(|widget| widget.state().id);
        let name = node.and_then(|node| {
            let frame = self.frame.try_borrow().ok()?;
            frame.frames.cursor_for(node)
        });
        self.surface.set_cursor_from_name(name);
    }

    fn install_input(self: &Rc<Self>) {
        // Some backends, such as Broadway, deliver wheel events without a position.
        let last_pointer = Rc::new(Cell::new(InputPoint { x: 0.0, y: 0.0 }));
        let legacy = gtk::EventControllerLegacy::new();
        {
            let window = Rc::downgrade(self);
            let last_pointer = Rc::clone(&last_pointer);
            legacy.connect_event(move |_, event| {
                if let Some(window) = window.upgrade()
                    && let Some((kind, pointer)) = translate_pointer(&window.surface, event)
                {
                    last_pointer.set(pointer.position);
                    if kind == InputEventKind::PointerMove {
                        window.update_cursor(pointer.position);
                    }
                    let timestamp_ms = f64::from(event.time());
                    if let Err(error) = window.dispatch_pointer(kind, pointer, timestamp_ms) {
                        eprintln!("whisker: {error}");
                    }
                }
                glib::Propagation::Proceed
            });
        }
        self.surface.add_controller(legacy);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        let window: Weak<Self> = Rc::downgrade(self);
        scroll.connect_scroll(move |controller, dx, dy| {
            let Some(window) = window.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let wheel = controller.unit() == gdk::ScrollUnit::Wheel;
            let step = if wheel { 48.0 } else { 1.0 };
            let delta = [dx as f32 * step, dy as f32 * step];
            let point = controller
                .current_event()
                .and_then(|event| surface_point(&window.surface, &event))
                .unwrap_or_else(|| last_pointer.get());
            let ctrl_key = controller
                .current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK);
            let timestamp_ms = f64::from(controller.current_event_time());
            let moved = window
                .dispatch_wheel(point, delta, ctrl_key, timestamp_ms)
                .map(|caught| caught || window.scroll_at(point, delta))
                .unwrap_or_else(|error| {
                    eprintln!("whisker: {error}");
                    false
                });
            if moved {
                window.request_frame();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.surface.add_controller(scroll);
    }
}

fn find(is_it: impl Fn(&LinuxWindow) -> bool) -> Option<Rc<LinuxWindow>> {
    WINDOWS.with_borrow(|windows| windows.iter().find(|window| is_it(window)).cloned())
}

/// The open window that the runtime knows by `host`.
pub(crate) fn window_of(host: *mut c_void) -> Option<Rc<LinuxWindow>> {
    find(|window| std::ptr::eq(window, host.cast_const().cast()))
}

pub(crate) fn frontmost_window() -> Option<Rc<LinuxWindow>> {
    WINDOWS.with_borrow(|windows| windows.last().cloned())
}

pub(crate) fn close_all_windows() {
    while let Some(window) = frontmost_window() {
        window.closed();
        window.window.destroy();
    }
}

/// Calls `callback` with the frame clock time in milliseconds on the next frame, before Whisker
/// applies that frame's updates, so what it publishes lands in the same frame.
///
/// The frame is that of the window whose Rust code is running, or of the frontmost window. The
/// callback runs outside Whisker's commit, so it may update the runtime.
pub fn request_view_frame(callback: impl FnOnce(f64) + 'static) {
    push_view_frame(Box::new(callback));
}

pub(crate) fn push_view_frame(callback: ViewFrame) {
    let window = window_of(whisker::runtime::window_host()).or_else(frontmost_window);
    if let Some(window) = window {
        window.view_frames.borrow_mut().push(callback);
        window.request_frame();
    }
}

/// The innermost enabled ScrollView under `point` that can still move by `delta`, and the offset
/// it would move to.
fn scroller_at(
    surface: &NodeWidget,
    frames: &GtkFrameSink,
    point: InputPoint,
    delta: [f32; 2],
) -> Option<(NodeId, [f32; 2])> {
    let mut node = surface
        .hit_test(point.x, point.y)
        .and_then(|widget| widget.state().id);
    while let Some(id) = node {
        let scroll = frames.widget(id).and_then(|widget| {
            widget
                .state()
                .scroll
                .map(|scroll| (scroll, max_scroll_offset(widget)))
        });
        if let Some((scroll, max)) = scroll
            && scroll.enabled
        {
            let axis = usize::from(!scroll.horizontal);
            let amount = if delta[axis] == 0.0 {
                delta[1 - axis]
            } else {
                delta[axis]
            };
            let target = (scroll.offset[axis] + amount).clamp(0.0, max[axis]);
            if target != scroll.offset[axis] {
                let mut offset = scroll.offset;
                offset[axis] = target;
                return Some((id, offset));
            }
        }
        node = frames.parent(id);
    }
    None
}

fn surface_point(widget: &NodeWidget, event: &gdk::Event) -> Option<InputPoint> {
    let (x, y) = event.position()?;
    let native = widget.native()?;
    let (offset_x, offset_y) = native.surface_transform();
    let point = native.compute_point(
        widget,
        &gtk::graphene::Point::new((x - offset_x) as f32, (y - offset_y) as f32),
    )?;
    Some(InputPoint {
        x: point.x(),
        y: point.y(),
    })
}

fn button_bit(button: u32) -> (i16, u32) {
    match button {
        1 => (0, 1),
        2 => (1, 4),
        3 => (2, 2),
        8 => (3, 8),
        9 => (4, 16),
        _ => (-1, 0),
    }
}

fn held_buttons(state: gdk::ModifierType) -> u32 {
    [
        (gdk::ModifierType::BUTTON1_MASK, 1),
        (gdk::ModifierType::BUTTON2_MASK, 4),
        (gdk::ModifierType::BUTTON3_MASK, 2),
        (gdk::ModifierType::BUTTON4_MASK, 8),
        (gdk::ModifierType::BUTTON5_MASK, 16),
    ]
    .into_iter()
    .filter(|(mask, _)| state.contains(*mask))
    .fold(0, |buttons, (_, bit)| buttons | bit)
}

fn translate_pointer(
    widget: &NodeWidget,
    event: &gdk::Event,
) -> Option<(InputEventKind, PointerInput)> {
    let position = surface_point(widget, event)?;
    let held = held_buttons(event.modifier_state());
    let mouse = |changed_button: i16, buttons: u32| PointerInput {
        id: PointerId::new(MOUSE_POINTER).expect("mouse pointer id is non-zero"),
        kind: PointerKind::Mouse,
        position,
        buttons,
        changed_button,
    };
    let touch = |buttons: u32| {
        let sequence = event.event_sequence();
        let sequence: *const gdk::ffi::GdkEventSequence = sequence.to_glib_none().0;
        let sequence = sequence as usize as u64;
        PointerInput {
            id: PointerId::new(sequence.wrapping_add(2).max(2)).expect("touch id is non-zero"),
            kind: PointerKind::Touch,
            position,
            buttons,
            changed_button: if buttons == 0 { 0 } else { -1 },
        }
    };
    match event.event_type() {
        gdk::EventType::ButtonPress => {
            let button = event.downcast_ref::<gdk::ButtonEvent>()?.button();
            let (changed, bit) = button_bit(button);
            Some((InputEventKind::PointerDown, mouse(changed, held | bit)))
        }
        gdk::EventType::ButtonRelease => {
            let button = event.downcast_ref::<gdk::ButtonEvent>()?.button();
            let (changed, bit) = button_bit(button);
            Some((InputEventKind::PointerUp, mouse(changed, held & !bit)))
        }
        gdk::EventType::MotionNotify => Some((InputEventKind::PointerMove, mouse(-1, held))),
        gdk::EventType::TouchBegin => Some((InputEventKind::PointerDown, touch(1))),
        gdk::EventType::TouchUpdate => Some((InputEventKind::PointerMove, touch(1))),
        gdk::EventType::TouchEnd => Some((InputEventKind::PointerUp, touch(0))),
        gdk::EventType::TouchCancel => Some((InputEventKind::PointerCancel, touch(0))),
        _ => None,
    }
}
