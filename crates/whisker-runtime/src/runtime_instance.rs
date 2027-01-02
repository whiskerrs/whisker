//! Host-driven lifecycle and frame execution for one application surface.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::error::Error;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::RuntimeContext;
use crate::app_host::{self, Application, WindowContent};
use crate::frame_timing::{FrameTiming, TimedProvider, now_if};
use crate::module::{ModuleHost, with_module_host};
use crate::reactive::{self, Owner};
use crate::runtime_wake::{RuntimeWake, RuntimeWakeHandle};
use crate::view::{self, Element};
use crate::window::{self, Window};
use crate::{
    InputDispatch, ResourceEventApply, RuntimeFrame, RuntimeFrameError, RuntimeInputError,
    RuntimeResourceError, SurfaceRuntime,
};
use whisker_engine::whisker_layout::LayoutSize;
use whisker_engine::whisker_protocol::{
    ApplyResult, HostPresentationUpdate, InputEvent, InputEventKind, InputPoint, MeasurementReady,
    NodeId, PointerId, PointerInput, PointerKind, ResourceEvent, WhiskerValue,
};
use whisker_engine::whisker_style::StyleEnvironment;
use whisker_engine::{DeferredMeasurementApply, FrameSink, LayoutOptions, MeasurementProvider};

/// Lifecycle of one Host-mounted runtime instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeLifecycle {
    /// Allocated but application code has not run.
    Created,
    /// Mounted and eligible to receive input and frames.
    Running,
    /// Retained but not eligible for frame delivery.
    Paused,
    /// Disposed permanently.
    Unmounted,
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;
    use crate::element::ElementTag;
    use crate::module::{ModuleHost, ModuleSubscription, PlatformModule, with_module_host};
    use crate::reactive::{__reset_for_tests, RwSignal, effect};
    use crate::view::{
        BindType, append_child, create_element, remove_child, set_attribute, set_event_listener,
        set_pointer_capture, set_specified_style,
    };
    use whisker_engine::whisker_protocol::{
        InputEventKind, MeasuredSize, MeasurementKey, MeasurementMetrics, MeasurementRequestId,
        ResourceFailureCode, ResourceId, SurfaceId,
    };
    use whisker_style::{SpecifiedStyle, StyleEnvironment, StyleNumber, StyleProperty, StyleValue};

    #[test]
    fn background_drive_resumes_a_task_started_by_a_module_event() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(79).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let wake_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake = std::sync::Arc::clone(&wake_count);
        let runtime = RuntimeInstance::new(
            surface,
            RuntimeWakeHandle::new(move || {
                wake.fetch_add(1, Ordering::Relaxed);
            }),
        );
        let modules = ModuleHost::new(|_, _, _, _, _| false, |_, _, _| {});
        let observed = Rc::new(Cell::new(0));
        let subscription = Rc::new(RefCell::new(None::<ModuleSubscription>));
        let (sender, receiver) = futures_channel::oneshot::channel();

        with_module_host(&modules, || {
            runtime
                .mount({
                    let observed = Rc::clone(&observed);
                    let subscription = Rc::clone(&subscription);
                    move || {
                        let signal = RwSignal::new(0);
                        let receiver = RefCell::new(Some(receiver));
                        effect(move || observed.set(signal.get()));
                        *subscription.borrow_mut() =
                            Some(PlatformModule::named("demo").on_event("command", move |_| {
                                let receiver = receiver.borrow_mut().take().unwrap();
                                crate::task::spawn_local(async move {
                                    signal.set(receiver.await.unwrap());
                                });
                            }));
                        create_element(ElementTag::View)
                    }
                })
                .unwrap();
        });

        assert!(
            runtime
                .dispatch_module_event(&modules, "demo", "command", WhiskerValue::Null)
                .unwrap()
        );
        with_module_host(&modules, || runtime.drive_background()).unwrap();
        assert_eq!(observed.get(), 0);

        let before = wake_count.load(Ordering::Relaxed);
        std::thread::spawn(move || sender.send(1).unwrap())
            .join()
            .unwrap();
        assert!(wake_count.load(Ordering::Relaxed) > before);
        assert_eq!(observed.get(), 0);
        with_module_host(&modules, || runtime.drive_background()).unwrap();
        assert_eq!(observed.get(), 1);

        runtime.context.enter(|| subscription.borrow_mut().take());
        runtime.unmount().unwrap();
    }

    #[test]
    fn idle_background_drive_does_not_wake_the_runtime_again() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(80).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let wake_count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake = std::sync::Arc::clone(&wake_count);
        let runtime = RuntimeInstance::new(
            surface,
            RuntimeWakeHandle::new(move || {
                wake.fetch_add(1, Ordering::Relaxed);
            }),
        );
        let modules = ModuleHost::new(|_, _, _, _, _| false, |_, _, _| {});
        with_module_host(&modules, || {
            runtime.mount(|| create_element(ElementTag::View)).unwrap();
        });
        with_module_host(&modules, || runtime.drive_background()).unwrap();

        // A Host schedules another background drive for every wake, so an idle
        // drive must not wake the runtime or it never stops driving.
        let before = wake_count.load(Ordering::Relaxed);
        for _ in 0..3 {
            with_module_host(&modules, || runtime.drive_background()).unwrap();
        }
        assert_eq!(wake_count.load(Ordering::Relaxed), before);

        runtime.unmount().unwrap();
    }

    #[test]
    fn one_input_event_commits_once_for_text_and_style_updates() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(77).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let runtime = RuntimeInstance::new(surface.clone(), RuntimeWakeHandle::new(|| {}));
        runtime
            .mount(|| {
                let root = create_element(ElementTag::View);
                let first = create_element(ElementTag::Text);
                let first_text = create_element(ElementTag::RawText);
                let second = create_element(ElementTag::Text);
                let second_text = create_element(ElementTag::RawText);
                append_child(first, first_text);
                append_child(second, second_text);
                append_child(root, first);
                append_child(root, second);
                set_event_listener(
                    root,
                    "scroll",
                    BindType::Bind,
                    Box::new(move |_| {
                        set_attribute(first_text, "text", "first-updated");
                        set_attribute(second_text, "text", "second-updated");
                        let style = SpecifiedStyle::new().push(
                            StyleProperty::Opacity,
                            StyleValue::Number(StyleNumber::new(0.5)),
                        );
                        set_specified_style(first, &style);
                        set_specified_style(second, &style);
                    }),
                );
                root
            })
            .unwrap();

        surface.reset_subtree_commit_count();
        runtime
            .dispatch_input(&InputEvent {
                presentation_revision: None,
                surface: surface.surface(),
                timestamp_ms: 1.0,
                kind: InputEventKind::Named("scroll".to_owned()),
                pointer: None,
                target: surface.root(),
                detail: WhiskerValue::Null,
            })
            .unwrap();

        assert_eq!(surface.subtree_commit_count(), 1);
    }

    #[test]
    fn mounting_many_styled_elements_commits_once() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(83).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        surface.reset_subtree_commit_count();
        let runtime = RuntimeInstance::new(surface.clone(), RuntimeWakeHandle::new(|| {}));
        runtime
            .mount(|| {
                let root = create_element(ElementTag::View);
                for index in 0..256 {
                    let child = create_element(ElementTag::View);
                    set_specified_style(
                        child,
                        &SpecifiedStyle::new().push(
                            StyleProperty::Opacity,
                            StyleValue::Number(StyleNumber::new(index as f32 / 256.0)),
                        ),
                    );
                    append_child(root, child);
                }
                root
            })
            .unwrap();

        assert_eq!(surface.subtree_commit_count(), 1);
    }

    #[test]
    fn one_input_event_can_style_and_release_an_element_in_the_same_batch() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(77).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let runtime = RuntimeInstance::new(surface.clone(), RuntimeWakeHandle::new(|| {}));
        runtime
            .mount(|| {
                let root = create_element(ElementTag::View);
                let transient_owner = Owner::new(None);
                let transient = transient_owner.with(|| create_element(ElementTag::View));
                append_child(root, transient);
                set_event_listener(
                    root,
                    "dismiss",
                    BindType::Bind,
                    Box::new(move |_| {
                        let style = SpecifiedStyle::new().push(
                            StyleProperty::Opacity,
                            StyleValue::Number(StyleNumber::new(0.0)),
                        );
                        set_specified_style(transient, &style);
                        remove_child(root, transient);
                        transient_owner.dispose();
                    }),
                );
                root
            })
            .unwrap();

        runtime
            .dispatch_input(&InputEvent {
                presentation_revision: None,
                surface: surface.surface(),
                timestamp_ms: 1.0,
                kind: InputEventKind::Named("dismiss".to_owned()),
                pointer: None,
                target: surface.root(),
                detail: WhiskerValue::Null,
            })
            .expect("releasing a just-styled element must not poison the mutation batch");
    }

    #[test]
    fn module_events_run_inside_the_owning_runtime_context() {
        __reset_for_tests();
        let first_surface = SurfaceRuntime::new(
            SurfaceId::new(77).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let second_surface = SurfaceRuntime::new(
            SurfaceId::new(78).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let first = RuntimeInstance::new(first_surface, RuntimeWakeHandle::new(|| {}));
        let second = RuntimeInstance::new(second_surface, RuntimeWakeHandle::new(|| {}));
        let first_host = ModuleHost::new(|_, _, _, _, _| false, |_, _, _| {});
        let second_host = ModuleHost::new(|_, _, _, _, _| false, |_, _, _| {});
        let first_observed = Rc::new(Cell::new(0));
        let second_observed = Rc::new(Cell::new(0));
        let first_subscription = Rc::new(RefCell::new(None::<ModuleSubscription>));
        let second_subscription = Rc::new(RefCell::new(None::<ModuleSubscription>));

        with_module_host(&first_host, || {
            first
                .mount({
                    let observed = Rc::clone(&first_observed);
                    let subscription = Rc::clone(&first_subscription);
                    move || {
                        let signal = RwSignal::new(0_i64);
                        effect(move || observed.set(signal.get()));
                        *subscription.borrow_mut() = Some(PlatformModule::named("demo").on_event(
                            "tick",
                            move |payload| match payload {
                                WhiskerValue::Int(value) => signal.set(value),
                                _ => panic!("expected integer module payload"),
                            },
                        ));
                        create_element(ElementTag::View)
                    }
                })
                .unwrap();
        });
        with_module_host(&second_host, || {
            second
                .mount({
                    let observed = Rc::clone(&second_observed);
                    let subscription = Rc::clone(&second_subscription);
                    move || {
                        let signal = RwSignal::new(0_i64);
                        effect(move || observed.set(signal.get()));
                        *subscription.borrow_mut() = Some(PlatformModule::named("demo").on_event(
                            "tick",
                            move |payload| match payload {
                                WhiskerValue::Int(value) => signal.set(value),
                                _ => panic!("expected integer module payload"),
                            },
                        ));
                        create_element(ElementTag::View)
                    }
                })
                .unwrap();
        });

        assert!(
            first
                .dispatch_module_event(&first_host, "demo", "tick", WhiskerValue::Int(11))
                .unwrap()
        );
        assert_eq!(first_observed.get(), 11);
        assert_eq!(second_observed.get(), 0);

        assert!(
            second
                .dispatch_module_event(&second_host, "demo", "tick", WhiskerValue::Int(22))
                .unwrap()
        );
        assert_eq!(first_observed.get(), 11);
        assert_eq!(second_observed.get(), 22);

        first
            .context
            .enter(|| first_subscription.borrow_mut().take());
        second
            .context
            .enter(|| second_subscription.borrow_mut().take());
    }

    #[test]
    fn one_drive_alternates_between_posted_closures_and_the_tasks_they_wake() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(81).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let runtime = RuntimeInstance::new(surface, RuntimeWakeHandle::new(|| {}));
        runtime.mount(|| create_element(ElementTag::View)).unwrap();
        let order = Arc::new(std::sync::Mutex::new(Vec::new()));
        runtime.context.enter(|| {
            let dispatcher = crate::runtime_dispatcher().unwrap();
            for step in 0..3 {
                let (sender, receiver) = futures_channel::oneshot::channel();
                let seen = Arc::clone(&order);
                crate::task::spawn_local(async move {
                    let _ = receiver.await;
                    seen.lock().unwrap().push(format!("task {step}"));
                });
                let seen = Arc::clone(&order);
                dispatcher.post(move || {
                    seen.lock().unwrap().push(format!("closure {step}"));
                    let _ = sender.send(());
                });
                dispatcher.post_tasks();
                dispatcher.post_tasks();
            }
        });

        runtime.drive_background().unwrap();

        assert_eq!(
            *order.lock().unwrap(),
            [
                "closure 0",
                "task 0",
                "closure 1",
                "task 1",
                "closure 2",
                "task 2"
            ]
        );
    }

    #[test]
    fn reentrant_host_events_are_queued_and_drained_in_fifo_order() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(80).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake_count = Arc::clone(&wakes);
        let runtime = RuntimeInstance::new(
            surface.clone(),
            RuntimeWakeHandle::new(move || {
                wake_count.fetch_add(1, Ordering::Relaxed);
            }),
        );
        let modules = ModuleHost::new(|_, _, _, _, _| false, |_, _, _| {});
        let order = Rc::new(RefCell::new(Vec::new()));
        let subscription = Rc::new(RefCell::new(None::<ModuleSubscription>));
        with_module_host(&modules, || {
            runtime
                .mount({
                    let order = Rc::clone(&order);
                    let subscription = Rc::clone(&subscription);
                    move || {
                        let root = create_element(ElementTag::View);
                        let input_order = Rc::clone(&order);
                        set_event_listener(
                            root,
                            "queued-input",
                            BindType::Bind,
                            Box::new(move |_| input_order.borrow_mut().push("input")),
                        );
                        let module_order = Rc::clone(&order);
                        *subscription.borrow_mut() = Some(PlatformModule::named("demo").on_event(
                            "queued-module",
                            move |_| {
                                module_order.borrow_mut().push("module");
                            },
                        ));
                        root
                    }
                })
                .unwrap();
        });

        let queued_input = InputEvent {
            presentation_revision: None,
            surface: surface.surface(),
            timestamp_ms: 1.0,
            kind: InputEventKind::Named("queued-input".to_owned()),
            pointer: None,
            target: surface.root(),
            detail: WhiskerValue::Null,
        };
        runtime.context.enter(|| {
            assert!(runtime.dispatch_input(&queued_input).unwrap().queued);
            assert!(
                runtime
                    .dispatch_module_event(&modules, "demo", "queued-module", WhiskerValue::Null,)
                    .unwrap()
            );
            assert!(order.borrow().is_empty());
            assert_eq!(runtime.pending_host_events.borrow().len(), 2);
        });

        runtime
            .dispatch_input(&InputEvent {
                kind: InputEventKind::Named("drain".to_owned()),
                timestamp_ms: 2.0,
                ..queued_input
            })
            .unwrap();
        assert_eq!(*order.borrow(), ["input", "module"]);
        assert!(runtime.pending_host_events.borrow().is_empty());
        assert!(wakes.load(Ordering::Relaxed) >= 3);

        runtime.context.enter(|| subscription.borrow_mut().take());
    }

    #[test]
    fn reentrant_measurement_and_resource_completions_report_queued() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(81).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let runtime = RuntimeInstance::new(surface, RuntimeWakeHandle::new(|| {}));
        runtime.mount(|| create_element(ElementTag::View)).unwrap();
        let ready = MeasurementReady {
            key: MeasurementKey::new(1).unwrap(),
            request_id: MeasurementRequestId::new(1).unwrap(),
            environment_epoch: 1,
            metrics: MeasurementMetrics {
                paragraph: None,
                inline_placements: Vec::new(),
                size: MeasuredSize::new(10.0, 10.0),
                first_baseline: None,
                last_baseline: None,
                overflow: None,
                prepared_content: None,
            },
        };
        let resource = ResourceEvent::Failed {
            resource: ResourceId::new(1).unwrap(),
            generation: 1,
            code: ResourceFailureCode::Decode,
            diagnostic: Some("failed".to_owned()),
        };

        runtime.context.enter(|| {
            assert_eq!(
                runtime.measurement_ready(&ready).unwrap(),
                DeferredMeasurementApply::Queued
            );
            assert_eq!(
                runtime.dispatch_resource_event(&resource).unwrap(),
                ResourceEventApply::Queued
            );
            assert_eq!(runtime.pending_host_events.borrow().len(), 2);
        });
        runtime.pending_host_events.borrow_mut().clear();
    }

    #[test]
    fn stale_explicit_input_target_is_an_unhandled_event() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(82).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let runtime = RuntimeInstance::new(surface.clone(), RuntimeWakeHandle::new(|| {}));
        runtime.mount(|| create_element(ElementTag::View)).unwrap();

        let dispatch = runtime
            .dispatch_input(&InputEvent {
                presentation_revision: None,
                surface: surface.surface(),
                timestamp_ms: 1.0,
                kind: InputEventKind::Click,
                pointer: None,
                target: Some(NodeId::new(u64::MAX).unwrap()),
                detail: WhiskerValue::Null,
            })
            .unwrap();
        assert_eq!(dispatch, InputDispatch::default());
    }

    #[test]
    fn touch_whose_target_is_removed_continues_on_its_nearest_ancestor() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(83).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let runtime = RuntimeInstance::new(surface.clone(), RuntimeWakeHandle::new(|| {}));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let child = Rc::new(Cell::new(None));
        runtime
            .mount({
                let seen = Rc::clone(&seen);
                let child = Rc::clone(&child);
                move || {
                    let root = create_element(ElementTag::View);
                    let leaf = create_element(ElementTag::View);
                    append_child(root, leaf);
                    child.set(Some(leaf));
                    for name in ["touchmove", "touchend"] {
                        let seen = Rc::clone(&seen);
                        set_event_listener(
                            root,
                            name,
                            BindType::Bind,
                            Box::new(move |_| seen.borrow_mut().push(name)),
                        );
                    }
                    set_event_listener(
                        root,
                        "unmount-leaf",
                        BindType::Bind,
                        Box::new(move |_| remove_child(root, leaf)),
                    );
                    root
                }
            })
            .unwrap();
        let leaf = surface.node_of(child.get().unwrap()).unwrap();
        let touch = |kind, target| InputEvent {
            presentation_revision: None,
            surface: surface.surface(),
            timestamp_ms: 1.0,
            kind,
            pointer: Some(PointerInput {
                id: PointerId::new(1).unwrap(),
                kind: PointerKind::Touch,
                position: InputPoint { x: 5.0, y: 5.0 },
                buttons: 1,
                changed_button: 0,
            }),
            target,
            detail: WhiskerValue::Null,
        };

        runtime
            .dispatch_input(&touch(InputEventKind::PointerDown, Some(leaf)))
            .unwrap();
        runtime
            .dispatch_input(&InputEvent {
                kind: InputEventKind::Named("unmount-leaf".to_owned()),
                pointer: None,
                target: surface.root(),
                ..touch(InputEventKind::PointerMove, None)
            })
            .unwrap();
        runtime
            .dispatch_input(&touch(InputEventKind::PointerMove, None))
            .unwrap();
        runtime
            .dispatch_input(&touch(InputEventKind::PointerUp, None))
            .unwrap();

        assert_eq!(*seen.borrow(), ["touchmove", "touchend"]);
    }

    #[test]
    fn captured_pointer_is_routed_to_its_capture_element_until_it_goes_up() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(84).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let runtime = RuntimeInstance::new(surface.clone(), RuntimeWakeHandle::new(|| {}));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let pressed = Rc::new(Cell::new(None));
        let captured = Rc::new(Cell::new(None));
        runtime
            .mount({
                let seen = Rc::clone(&seen);
                let pressed = Rc::clone(&pressed);
                let captured = Rc::clone(&captured);
                move || {
                    let root = create_element(ElementTag::View);
                    let under_finger = create_element(ElementTag::View);
                    let gesture = create_element(ElementTag::View);
                    append_child(root, under_finger);
                    append_child(root, gesture);
                    pressed.set(Some(under_finger));
                    for (element, name) in [(under_finger, "under-finger"), (gesture, "gesture")] {
                        let seen = Rc::clone(&seen);
                        set_event_listener(
                            element,
                            "touchmove",
                            BindType::Bind,
                            Box::new(move |_| seen.borrow_mut().push(name)),
                        );
                    }
                    for (element, name) in [
                        (under_finger, "under-finger cancelled"),
                        (root, "root cancelled"),
                    ] {
                        let seen = Rc::clone(&seen);
                        set_event_listener(
                            element,
                            "touchcancel",
                            BindType::Bind,
                            Box::new(move |_| seen.borrow_mut().push(name)),
                        );
                    }
                    set_event_listener(
                        root,
                        "capture",
                        BindType::Bind,
                        Box::new(move |_| captured.set(Some(set_pointer_capture(gesture, 1)))),
                    );
                    root
                }
            })
            .unwrap();
        let under_finger = surface.node_of(pressed.get().unwrap()).unwrap();
        let touch = |kind, target| InputEvent {
            presentation_revision: None,
            surface: surface.surface(),
            timestamp_ms: 1.0,
            kind,
            pointer: Some(PointerInput {
                id: PointerId::new(1).unwrap(),
                kind: PointerKind::Touch,
                position: InputPoint { x: 5.0, y: 5.0 },
                buttons: 1,
                changed_button: 0,
            }),
            target,
            detail: WhiskerValue::Null,
        };
        let capture = InputEvent {
            kind: InputEventKind::Named("capture".to_owned()),
            pointer: None,
            target: surface.root(),
            ..touch(InputEventKind::PointerMove, None)
        };

        runtime.dispatch_input(&capture).unwrap();
        assert_eq!(captured.get(), Some(false), "no pointer is down yet");

        runtime
            .dispatch_input(&touch(InputEventKind::PointerDown, Some(under_finger)))
            .unwrap();
        runtime.dispatch_input(&capture).unwrap();
        assert_eq!(captured.get(), Some(true));
        runtime
            .dispatch_input(&touch(InputEventKind::PointerMove, None))
            .unwrap();
        runtime
            .dispatch_input(&touch(InputEventKind::PointerUp, None))
            .unwrap();

        runtime
            .dispatch_input(&touch(InputEventKind::PointerDown, Some(under_finger)))
            .unwrap();
        runtime
            .dispatch_input(&touch(InputEventKind::PointerMove, None))
            .unwrap();

        assert_eq!(
            *seen.borrow(),
            ["under-finger cancelled", "gesture", "under-finger"]
        );
    }

    #[test]
    fn capture_does_not_outlive_a_sequence_the_host_never_ended() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(85).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let runtime = RuntimeInstance::new(surface.clone(), RuntimeWakeHandle::new(|| {}));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let pressed = Rc::new(Cell::new(None));
        runtime
            .mount({
                let seen = Rc::clone(&seen);
                let pressed = Rc::clone(&pressed);
                move || {
                    let root = create_element(ElementTag::View);
                    let under_finger = create_element(ElementTag::View);
                    let gesture = create_element(ElementTag::View);
                    append_child(root, under_finger);
                    append_child(root, gesture);
                    pressed.set(Some(under_finger));
                    for (element, name) in [(under_finger, "under-finger"), (gesture, "gesture")] {
                        let seen = Rc::clone(&seen);
                        set_event_listener(
                            element,
                            "touchmove",
                            BindType::Bind,
                            Box::new(move |_| seen.borrow_mut().push(name)),
                        );
                    }
                    set_event_listener(
                        root,
                        "capture",
                        BindType::Bind,
                        Box::new(move |_| {
                            set_pointer_capture(gesture, 1);
                        }),
                    );
                    root
                }
            })
            .unwrap();
        let under_finger = surface.node_of(pressed.get().unwrap()).unwrap();
        let touch = |kind, target| InputEvent {
            presentation_revision: None,
            surface: surface.surface(),
            timestamp_ms: 1.0,
            kind,
            pointer: Some(PointerInput {
                id: PointerId::new(1).unwrap(),
                kind: PointerKind::Touch,
                position: InputPoint { x: 5.0, y: 5.0 },
                buttons: 1,
                changed_button: 0,
            }),
            target,
            detail: WhiskerValue::Null,
        };
        let capture = InputEvent {
            kind: InputEventKind::Named("capture".to_owned()),
            pointer: None,
            target: surface.root(),
            ..touch(InputEventKind::PointerMove, None)
        };
        let press_capture_move = |runtime: &RuntimeInstance| {
            runtime
                .dispatch_input(&touch(InputEventKind::PointerDown, Some(under_finger)))
                .unwrap();
            runtime.dispatch_input(&capture).unwrap();
            runtime
                .dispatch_input(&touch(InputEventKind::PointerMove, None))
                .unwrap();
        };

        press_capture_move(&runtime);
        runtime
            .dispatch_input(&touch(InputEventKind::PointerDown, Some(under_finger)))
            .unwrap();
        runtime
            .dispatch_input(&touch(InputEventKind::PointerMove, None))
            .unwrap();
        assert_eq!(*seen.borrow(), ["gesture", "under-finger"]);

        seen.borrow_mut().clear();
        press_capture_move(&runtime);
        surface.clear_active_pointers();
        runtime
            .dispatch_input(&touch(InputEventKind::PointerDown, Some(under_finger)))
            .unwrap();
        runtime
            .dispatch_input(&touch(InputEventKind::PointerMove, None))
            .unwrap();
        assert_eq!(*seen.borrow(), ["gesture", "under-finger"]);
    }

    #[test]
    fn root_remount_replaces_only_the_instance_application_tree() {
        __reset_for_tests();
        let surface = SurfaceRuntime::new(
            SurfaceId::new(79).unwrap(),
            StyleEnvironment::new(320.0, 100.0, 1.0, 14.0),
        );
        let wake_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake_observer = Arc::clone(&wake_count);
        let runtime = RuntimeInstance::new(
            surface.clone(),
            RuntimeWakeHandle::new(move || {
                wake_observer.fetch_add(1, Ordering::Relaxed);
            }),
        );
        let first = runtime.mount(|| create_element(ElementTag::View)).unwrap();
        let second = runtime
            .remount_root(|| create_element(ElementTag::Text))
            .unwrap();

        assert_ne!(first, second);
        assert_eq!(runtime.lifecycle(), RuntimeLifecycle::Running);
        assert!(wake_count.load(Ordering::Relaxed) >= 2);
        runtime.unmount().unwrap();
    }
}

/// A lifecycle operation that is invalid in the current state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeLifecycleError {
    /// State observed by the rejected operation.
    pub state: RuntimeLifecycle,
    /// Operation that was rejected.
    pub operation: &'static str,
}

impl fmt::Display for RuntimeLifecycleError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "cannot {} a Whisker runtime in {:?} state",
            self.operation, self.state
        )
    }
}

impl Error for RuntimeLifecycleError {}

/// Failure while delivering one Host event to a runtime instance.
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeEventError {
    /// Event delivery is invalid for the current lifecycle.
    Lifecycle(RuntimeLifecycleError),
    /// Validation, hit testing, or listener lookup failed.
    Input(RuntimeInputError),
    /// Resource completion validation or generation matching failed.
    Resource(RuntimeResourceError),
    /// Re-entrant Host callbacks exceeded the bounded per-instance queue.
    HostEventQueueFull {
        /// Maximum number of callbacks retained until the current runtime
        /// turn reaches a safe drain point.
        limit: usize,
    },
}

impl fmt::Display for RuntimeEventError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Whisker runtime event error: {self:?}")
    }
}

impl Error for RuntimeEventError {}

/// Outcome of one Host frame callback.
#[derive(Clone, Debug, PartialEq)]
pub struct RuntimeDrive {
    /// Measurement, layout, and presentation performed during the callback.
    pub frame: RuntimeFrame,
    /// Whether the Host should schedule another VSync after this callback.
    pub needs_frame: bool,
    /// Phase durations, present only while frame timing is on.
    pub timing: Option<FrameTiming>,
}

/// Failure while validating lifecycle or producing a frame.
#[derive(Clone, Debug, PartialEq)]
pub enum RuntimeDriveError<MeasurementError, SinkError> {
    /// Frame delivery is invalid for the current lifecycle.
    Lifecycle(RuntimeLifecycleError),
    /// Measurement, layout, or presentation failed.
    Frame(RuntimeFrameError<MeasurementError, SinkError>),
    /// An ordered Host callback failed while being drained at a safe point.
    HostEvent(RuntimeEventError),
    /// Host viewport values could not be applied to the retained style environment.
    Environment(crate::RuntimeBindingError),
    /// Rust-owned transition sampling could not update the retained scene.
    Motion(crate::RuntimeBindingError),
    /// Reactive rendering could not commit its retained-scene transaction.
    Binding(crate::RuntimeBindingError),
}

impl<MeasurementError: fmt::Debug, SinkError: fmt::Debug> fmt::Display
    for RuntimeDriveError<MeasurementError, SinkError>
{
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Whisker runtime drive error: {self:?}")
    }
}

impl<MeasurementError, SinkError> Error for RuntimeDriveError<MeasurementError, SinkError>
where
    MeasurementError: Error + 'static,
    SinkError: Error + 'static,
{
}

/// One window of a Host-driven Whisker application.
///
/// The instance owns no thread or event loop. The Host retains this value and
/// calls [`Self::drive_frame`] from its UI frame callback.
pub struct RuntimeInstance {
    context: Rc<RuntimeContext>,
    /// Whether the runtime ends with this window.
    owns_context: bool,
    window: Rc<Window>,
    surface: SurfaceRuntime,
    wake: RuntimeWakeHandle,
    owner: Cell<Option<Owner>>,
    lifecycle: Cell<RuntimeLifecycle>,
    /// A frame arrived while Rust was running.
    frame_waiting: Rc<Cell<bool>>,
    pending_host_events: RefCell<VecDeque<PendingHostEvent>>,
    activations: RefCell<ActivationRecognizer>,
    wake_enabled: Arc<AtomicBool>,
    frame_timing: Cell<bool>,
    /// `None` for a window that the app did not open itself.
    content: Option<WindowContent>,
}

enum PendingHostEvent {
    Presentation(Vec<HostPresentationUpdate>),
    Input {
        event: InputEvent,
        presentation: Vec<HostPresentationUpdate>,
    },
    Module {
        modules: Rc<ModuleHost>,
        module: String,
        event: String,
        payload: WhiskerValue,
    },
    Measurement(MeasurementReady),
    Resource(ResourceEvent),
}

/// Runs effects and ready tasks, and the `waiting` posted closures that come after them.
pub(crate) fn run_tasks(mut waiting: usize) {
    loop {
        reactive::flush();
        crate::task::run_until_stalled();
        if waiting == 0 {
            break;
        }
        waiting = crate::dispatch::continue_dispatches(waiting);
    }
    reactive::flush();
}

const HOST_EVENT_QUEUE_CAP: usize = 4096;
#[derive(Clone, Debug)]
struct ActivationCandidate {
    presentation_revision: Option<u64>,
    target: NodeId,
    /// The target's ancestors at pointer-down, nearest first.
    ancestors: Vec<NodeId>,
    /// Another element captured the pointer and the target was told the touch is over.
    handed_off: bool,
    origin: InputPoint,
    started_at_ms: f64,
    pointer_kind: PointerKind,
    pointer: PointerInput,
    longpress_pending: bool,
    longpress_fired: bool,
    cancelled: bool,
}

struct RecognizedActivation {
    tap: InputEvent,
    emits_click: bool,
}

fn merge_input_dispatch(dispatch: &mut InputDispatch, synthesized: InputDispatch) {
    dispatch.target = synthesized.target.or(dispatch.target);
    dispatch.consumed |= synthesized.consumed;
    dispatch.listener_count += synthesized.listener_count;
    dispatch.queued |= synthesized.queued;
    dispatch.caught |= synthesized.caught;
}

#[derive(Default)]
struct ActivationRecognizer {
    pointers: HashMap<PointerId, ActivationCandidate>,
}

impl ActivationRecognizer {
    // Touch and pen contacts keep the node selected by pointer-down for their
    // whole active sequence. This gives raw touch listeners the same stable
    // target as implicit pointer capture without changing mouse hover routing.
    // A target removed mid-sequence hands the contact to its nearest ancestor
    // still in the tree, so a gesture listening above it sees the sequence end.
    fn implicit_capture_target(
        &self,
        event: &InputEvent,
        is_attached: impl Fn(NodeId) -> bool,
    ) -> Option<NodeId> {
        let pointer = event.pointer?;
        if !matches!(pointer.kind, PointerKind::Touch | PointerKind::Pen)
            || !matches!(
                event.kind,
                InputEventKind::PointerMove
                    | InputEventKind::PointerUp
                    | InputEventKind::PointerCancel
            )
        {
            return None;
        }
        let candidate = self.pointers.get(&pointer.id)?;
        std::iter::once(candidate.target)
            .chain(candidate.ancestors.iter().copied())
            .find(|node| is_attached(*node))
            .or(Some(candidate.target))
    }

    /// The contacts another element has captured since the last call, with their pointer-down targets.
    fn take_handed_off(
        &mut self,
        capture_target: impl Fn(PointerId) -> Option<NodeId>,
    ) -> Vec<(PointerInput, NodeId)> {
        self.pointers
            .iter_mut()
            .filter_map(|(id, candidate)| {
                let captured_by = capture_target(*id)?;
                if candidate.handed_off || captured_by == candidate.target {
                    return None;
                }
                candidate.handed_off = true;
                candidate.cancelled = true;
                Some((candidate.pointer, candidate.target))
            })
            .collect()
    }

    fn set_capture_ancestors(&mut self, pointer: PointerId, ancestors: Vec<NodeId>) {
        if let Some(candidate) = self.pointers.get_mut(&pointer) {
            candidate.ancestors = ancestors;
        }
    }

    fn observe(
        &mut self,
        event: &InputEvent,
        hit_target: Option<NodeId>,
        accepts_longpress: bool,
    ) -> Option<RecognizedActivation> {
        if matches!(&event.kind, InputEventKind::Named(name) if name == "selectionchange") {
            if let WhiskerValue::Map(fields) = &event.detail {
                if matches!((fields.get("start"), fields.get("end")), (Some(WhiskerValue::Int(start)), Some(WhiskerValue::Int(end))) if *start >= 0 && end > start)
                {
                    for candidate in self
                        .pointers
                        .values_mut()
                        .filter(|candidate| Some(candidate.target) == hit_target)
                    {
                        candidate.cancelled = true;
                    }
                }
            }
        }
        let pointer = event.pointer?;
        match event.kind {
            InputEventKind::PointerDown => {
                let multiple_contacts = !self.pointers.is_empty();
                if multiple_contacts {
                    for candidate in self.pointers.values_mut() {
                        candidate.cancelled = true;
                    }
                }
                if let Some(target) = hit_target {
                    self.pointers.insert(
                        pointer.id,
                        ActivationCandidate {
                            target,
                            ancestors: Vec::new(),
                            handed_off: false,
                            origin: pointer.position,
                            started_at_ms: event.timestamp_ms,
                            presentation_revision: event.presentation_revision,
                            pointer_kind: pointer.kind,
                            pointer,
                            longpress_pending: accepts_longpress
                                && matches!(pointer.kind, PointerKind::Touch | PointerKind::Pen),
                            longpress_fired: false,
                            cancelled: multiple_contacts,
                        },
                    );
                }
                None
            }
            InputEventKind::PointerMove => {
                let candidate = self.pointers.get_mut(&pointer.id)?;
                candidate.pointer = pointer;
                let dx = pointer.position.x - candidate.origin.x;
                let dy = pointer.position.y - candidate.origin.y;
                if dx * dx + dy * dy > TAP_SLOP * TAP_SLOP {
                    candidate.cancelled = true;
                }
                None
            }
            InputEventKind::PointerCancel => {
                self.pointers.remove(&pointer.id);
                None
            }
            InputEventKind::PointerUp => {
                let candidate = self.pointers.remove(&pointer.id)?;
                let elapsed = event.timestamp_ms - candidate.started_at_ms;
                let dx = pointer.position.x - candidate.origin.x;
                let dy = pointer.position.y - candidate.origin.y;
                if candidate.cancelled
                    || candidate.longpress_fired
                    || dx * dx + dy * dy > TAP_SLOP * TAP_SLOP
                    || !(0.0..=TAP_TIMEOUT_MS).contains(&elapsed)
                    || hit_target != Some(candidate.target)
                {
                    return None;
                }
                Some(RecognizedActivation {
                    tap: InputEvent {
                        presentation_revision: candidate.presentation_revision,
                        surface: event.surface,
                        timestamp_ms: event.timestamp_ms,
                        kind: InputEventKind::Tap,
                        pointer: Some(pointer),
                        target: Some(candidate.target),
                        detail: WhiskerValue::Null,
                    },
                    emits_click: candidate.pointer_kind == PointerKind::Mouse,
                })
            }
            _ => None,
        }
    }

    fn has_pending_longpress(&self) -> bool {
        self.pointers.values().any(|candidate| {
            candidate.longpress_pending && !candidate.cancelled && !candidate.longpress_fired
        })
    }

    fn take_longpresses(
        &mut self,
        timestamp_ms: f64,
        surface: whisker_engine::whisker_protocol::SurfaceId,
    ) -> Vec<InputEvent> {
        self.pointers
            .values_mut()
            .filter_map(|candidate| {
                if !candidate.longpress_pending
                    || candidate.cancelled
                    || candidate.longpress_fired
                    || timestamp_ms - candidate.started_at_ms < LONGPRESS_TIMEOUT_MS
                {
                    return None;
                }
                candidate.longpress_fired = true;
                Some(InputEvent {
                    presentation_revision: candidate.presentation_revision,
                    surface,
                    timestamp_ms,
                    kind: InputEventKind::Named("longpress".into()),
                    pointer: Some(candidate.pointer),
                    target: Some(candidate.target),
                    detail: WhiskerValue::Null,
                })
            })
            .collect()
    }

    fn clear(&mut self) {
        self.pointers.clear();
    }
}

const TAP_SLOP: f32 = 10.0;
const TAP_TIMEOUT_MS: f64 = 500.0;
const LONGPRESS_TIMEOUT_MS: f64 = 500.0;

impl Drop for RuntimeInstance {
    fn drop(&mut self) {
        if self.owns_context || self.context.is_shut_down() {
            return;
        }
        let context = self.context.clone();
        let window = self.window.clone();
        let close = move || {
            if !context.is_shut_down() {
                context.enter(|| window::close(&window));
            }
        };
        if self.context.is_entered() {
            self.context.after_leaving(close);
        } else {
            close();
        }
        self.leave_screen();
    }
}

impl RuntimeInstance {
    /// Creates an unmounted window with a runtime of its own, connected to one Host wake-up
    /// endpoint.
    pub fn new(surface: SurfaceRuntime, wake: RuntimeWakeHandle) -> Self {
        Self::create(None, surface, wake)
    }

    /// Creates an unmounted window that shares `context` with other windows.
    #[doc(hidden)]
    pub fn with_shared_context(
        context: &Rc<RuntimeContext>,
        surface: SurfaceRuntime,
        wake: RuntimeWakeHandle,
    ) -> Self {
        Self::create(Some(context.clone()), surface, wake)
    }

    fn create(
        shared: Option<Rc<RuntimeContext>>,
        surface: SurfaceRuntime,
        wake: RuntimeWakeHandle,
    ) -> Self {
        let wake_enabled = Arc::new(AtomicBool::new(false));
        let gate = Arc::clone(&wake_enabled);
        let forwarded = wake.clone();
        let wake = RuntimeWakeHandle::new(move || {
            if gate.load(Ordering::Acquire) {
                forwarded.wake();
            }
        });
        let owns_context = shared.is_none();
        let context = shared.unwrap_or_else(|| Rc::new(RuntimeContext::new(wake.clone())));
        let (window, content) = context.enter_or_stay(|| {
            let (id, content) = app_host::begin_window();
            let window = Window::open(id, surface.clone(), wake.clone());
            window::add(&window);
            (window, content)
        });
        Self {
            context,
            owns_context,
            window,
            surface,
            wake,
            owner: Cell::new(None),
            lifecycle: Cell::new(RuntimeLifecycle::Created),
            frame_waiting: Rc::default(),
            pending_host_events: RefCell::new(VecDeque::new()),
            activations: RefCell::new(ActivationRecognizer::default()),
            wake_enabled,
            frame_timing: Cell::new(false),
            content,
        }
    }

    /// What to mount: the content from `window::open`, or that of `application`. `None` when
    /// neither has any.
    #[doc(hidden)]
    pub fn content(&self, application: Application) -> Option<WindowContent> {
        match (&self.content, application) {
            (Some(content), _) => Some(content.clone()),
            (None, Application::Window(content)) => Some(Rc::new(content)),
            (None, Application::Startup(_)) => None,
        }
    }

    /// Runs `f` as work of this window.
    #[doc(hidden)]
    pub fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        self.context.enter(|| self.window.run_turn(f))
    }

    fn close(&self) {
        self.context.enter(|| window::close(&self.window));
        if self.owns_context {
            self.context.shutdown();
        }
        self.leave_screen();
    }

    /// Lets this window drive the runtime.
    fn come_on_screen(&self) {
        self.wake_enabled.store(true, Ordering::Release);
        if let Some(drivers) = self.context.drivers() {
            drivers.add(Rc::as_ptr(&self.window) as usize, self.wake.clone());
        }
    }

    /// Leaves the runtime to the other windows, or to the event loop.
    fn leave_screen(&self) {
        self.wake_enabled.store(false, Ordering::Release);
        if let Some(drivers) = self.context.drivers() {
            drivers.remove(Rc::as_ptr(&self.window) as usize);
            drivers.wake();
        }
    }

    /// Records a [`FrameTiming`] in every following [`RuntimeDrive`].
    ///
    /// Ignored on `wasm32`, where `std` has no clock.
    pub fn set_frame_timing(&self, enabled: bool) {
        self.frame_timing
            .set(enabled && !cfg!(target_arch = "wasm32"));
    }

    /// Returns the current lifecycle state.
    pub fn lifecycle(&self) -> RuntimeLifecycle {
        self.lifecycle.get()
    }

    /// Whether this instance's Rust code is on the stack, below the caller.
    ///
    /// A Host sees `true` when a platform API that Rust called runs an event loop before it
    /// returns. Events that arrive then wait inside this instance, frames wait with
    /// [`Self::hold_frame`], and anything else with [`Self::after_current_work`].
    #[doc(hidden)]
    pub fn is_running(&self) -> bool {
        self.context.is_entered()
    }

    /// Sets what [`crate::window_host`] returns in this window.
    #[doc(hidden)]
    pub fn set_host(&self, host: *mut std::ffi::c_void) {
        self.window.host.set(host);
    }

    /// Runs `work` as soon as the Rust code that is running now has returned.
    #[doc(hidden)]
    pub fn after_current_work(&self, work: impl FnOnce() + 'static) {
        self.context.after_leaving(work);
    }

    /// Returns `true` when a frame cannot run now because Rust is running. The Host is asked for
    /// one frame afterwards, however many were held. In debug builds, `report` receives a message
    /// for the developer when a module method is the reason.
    #[doc(hidden)]
    pub fn hold_frame(&self, report: impl FnOnce(&str)) -> bool {
        if !self.is_running() {
            return false;
        }
        if let Some(message) = crate::running_method::held_frame_message() {
            report(&message);
        }
        if !self.frame_waiting.replace(true) {
            let waiting = Rc::clone(&self.frame_waiting);
            let wake = self.wake.clone();
            self.after_current_work(move || {
                waiting.set(false);
                wake.wake();
            });
        }
        true
    }

    /// Returns the retained surface driven by this instance.
    pub const fn surface(&self) -> &SurfaceRuntime {
        &self.surface
    }

    /// Runs application construction once and requests the initial frame.
    pub fn mount(
        &self,
        application: impl FnOnce() -> Element,
    ) -> Result<Element, RuntimeLifecycleError> {
        self.require(RuntimeLifecycle::Created, "mount")?;
        let surface = &self.surface;
        let (owner, root) = self.run(|| {
            surface.begin_mutation_batch();
            crate::viewport::publish(surface.environment());
            crate::drain_runtime_dispatches();
            let owner = Owner::new(None);
            let root = owner.with(application);
            view::set_root(root);
            reactive::component::discard_pending_mounts();
            reactive::flush();
            reactive::flush_mounts();
            if let Err(error) = surface.finish_mutation_batch() {
                surface.defer_binding_error(error);
            }
            (owner, root)
        });
        self.owner.set(Some(owner));
        self.lifecycle.set(RuntimeLifecycle::Running);
        self.come_on_screen();
        self.wake.wake();
        Ok(root)
    }

    /// Suspends reactive effects and frame delivery while retaining state.
    pub fn pause(&self) -> Result<(), RuntimeLifecycleError> {
        self.require(RuntimeLifecycle::Running, "pause")?;
        self.wake_enabled.store(false, Ordering::Release);
        self.activations.borrow_mut().clear();
        self.surface.clear_active_pointers();
        self.pending_host_events.borrow_mut().clear();
        let owner = self
            .owner
            .get()
            .expect("a running runtime has a root owner");
        self.run(|| owner.pause());
        self.lifecycle.set(RuntimeLifecycle::Paused);
        self.leave_screen();
        Ok(())
    }

    /// Resumes a paused instance and requests a frame for deferred changes.
    pub fn resume(&self) -> Result<(), RuntimeLifecycleError> {
        self.require(RuntimeLifecycle::Paused, "resume")?;
        self.come_on_screen();
        let owner = self.owner.get().expect("a paused runtime has a root owner");
        self.run(|| {
            crate::drain_runtime_dispatches();
            owner.resume();
        });
        self.lifecycle.set(RuntimeLifecycle::Running);
        self.wake.wake();
        Ok(())
    }

    /// Permanently disposes application ownership and retained nodes.
    pub fn unmount(&self) -> Result<(), RuntimeLifecycleError> {
        if !matches!(
            self.lifecycle.get(),
            RuntimeLifecycle::Running | RuntimeLifecycle::Paused
        ) {
            return Err(RuntimeLifecycleError {
                state: self.lifecycle.get(),
                operation: "unmount",
            });
        }
        let owner = self.owner.take().expect("a mounted runtime has an owner");
        self.wake_enabled.store(false, Ordering::Release);
        self.run(|| owner.dispose());
        self.pending_host_events.borrow_mut().clear();
        self.activations.borrow_mut().clear();
        self.surface.clear_active_pointers();
        self.close();
        self.lifecycle.set(RuntimeLifecycle::Unmounted);
        Ok(())
    }

    /// Rebuilds the application root inside this instance without replacing
    /// the Host-owned surface or wake endpoint.
    ///
    /// Development adapters use this as the conservative fallback when a
    /// code update cannot be reflected through an individual component. The
    /// runtime deliberately knows nothing about patch transports or dynamic
    /// libraries; it only provides the instance-scoped remount transaction.
    pub fn remount_root(
        &self,
        application: impl FnOnce() -> Element,
    ) -> Result<Element, RuntimeEventError> {
        self.require(RuntimeLifecycle::Running, "remount the application root")
            .map_err(RuntimeEventError::Lifecycle)?;
        self.activations.borrow_mut().clear();
        self.surface.clear_active_pointers();
        let previous = self
            .owner
            .take()
            .expect("a running runtime has a root owner");
        let surface = &self.surface;
        let result = self.run(|| {
            surface.begin_mutation_batch();
            previous.dispose();
            let owner = Owner::new(None);
            let root = owner.with(application);
            view::set_root(root);
            reactive::component::discard_pending_mounts();
            reactive::flush();
            reactive::flush_mounts();
            surface
                .finish_mutation_batch()
                .map_err(RuntimeInputError::Binding)
                .map_err(RuntimeEventError::Input)?;
            Ok((owner, root))
        });
        match result {
            Ok((owner, root)) => {
                self.owner.set(Some(owner));
                self.wake.wake();
                Ok(root)
            }
            Err(error) => {
                // The previous owner has already been disposed. Keeping the
                // lifecycle running would let later Host callbacks enter a
                // half-mounted instance, so make the failure terminal.
                self.wake_enabled.store(false, Ordering::Release);
                self.lifecycle.set(RuntimeLifecycle::Unmounted);
                self.close();
                Err(error)
            }
        }
    }

    /// Rebuilds mounted component sites whose component source changed
    /// since they were built; see [`reactive::remount_changed_components`].
    pub fn remount_changed_components(&self) -> Result<reactive::RemountStats, RuntimeEventError> {
        self.remount_with(
            "remount changed components",
            reactive::remount_changed_components,
        )
    }

    /// Rebuilds mounted component sites whose body function appears in
    /// `patched_functions`.
    ///
    /// Function pointers are an opaque matching key supplied by a
    /// development adapter. This API performs no code loading and remains
    /// useful to any future patch engine that can identify changed bodies.
    pub fn remount_components(
        &self,
        patched_functions: &[*const ()],
    ) -> Result<reactive::RemountStats, RuntimeEventError> {
        self.remount_with("remount updated components", || {
            reactive::remount_components_for(patched_functions)
        })
    }

    fn remount_with(
        &self,
        operation: &'static str,
        remount: impl FnOnce() -> reactive::RemountStats,
    ) -> Result<reactive::RemountStats, RuntimeEventError> {
        self.require(RuntimeLifecycle::Running, operation)
            .map_err(RuntimeEventError::Lifecycle)?;
        let surface = &self.surface;
        self.run(|| {
            surface.begin_mutation_batch();
            reactive::error::reset_for_hot_patch();
            let stats = remount();
            reactive::flush();
            reactive::flush_mounts();
            surface
                .finish_mutation_batch()
                .map_err(RuntimeInputError::Binding)
                .map_err(RuntimeEventError::Input)?;
            Ok(stats)
        })
    }

    /// Delivers one Host-normalized event and flushes its reactive transaction.
    pub fn dispatch_input(&self, event: &InputEvent) -> Result<InputDispatch, RuntimeEventError> {
        self.dispatch_input_with_presentation(event, &[])
    }

    /// Delivers coalesced Host presentation changes immediately before one event.
    ///
    /// This is the input-side synchronization point for state such as native
    /// scroll offsets. Hosts should overwrite repeated changes locally and call
    /// this only when an input sample actually needs Rust hit testing.
    pub fn dispatch_input_with_presentation(
        &self,
        event: &InputEvent,
        presentation: &[HostPresentationUpdate],
    ) -> Result<InputDispatch, RuntimeEventError> {
        self.require(RuntimeLifecycle::Running, "dispatch input")
            .map_err(RuntimeEventError::Lifecycle)?;
        let stamped = self.stamp_revision(event);
        let event = stamped.as_ref().unwrap_or(event);
        if self.context.is_entered() {
            if event.surface != self.surface.surface() {
                return Err(RuntimeEventError::Input(
                    RuntimeInputError::SurfaceMismatch {
                        expected: self.surface.surface(),
                        received: event.surface,
                    },
                ));
            }
            event
                .validate()
                .map_err(RuntimeInputError::InvalidInput)
                .map_err(RuntimeEventError::Input)?;
            // The Host needs the answer now, and a wheel that it goes on to scroll by must not
            // also reach a listener later.
            if event.kind == InputEventKind::Wheel {
                if !presentation.is_empty() {
                    self.enqueue_host_event(PendingHostEvent::Presentation(presentation.to_vec()))?;
                }
                return Ok(InputDispatch::default());
            }
            self.enqueue_host_event(PendingHostEvent::Input {
                event: event.clone(),
                presentation: presentation.to_vec(),
            })?;
            return Ok(InputDispatch {
                queued: true,
                ..InputDispatch::default()
            });
        }
        self.run(|| {
            crate::drain_runtime_dispatches();
            let dispatch = self
                .dispatch_input_active(event, presentation)
                .map_err(RuntimeEventError::Input)?;
            self.drain_pending_host_events()?;
            Ok(dispatch)
        })
    }

    /// Delivers one native-module event inside this instance's renderer and
    /// reactive transaction.
    ///
    /// Module objects may be process-wide on the Host, but subscriptions and
    /// application callbacks belong to exactly one runtime instance. Paused
    /// instances may retain state changes; their owner resumes effects later.
    pub fn dispatch_module_event(
        &self,
        modules: &Rc<ModuleHost>,
        module: &str,
        event: &str,
        payload: WhiskerValue,
    ) -> Result<bool, RuntimeEventError> {
        if !matches!(
            self.lifecycle.get(),
            RuntimeLifecycle::Running | RuntimeLifecycle::Paused
        ) {
            return Err(RuntimeEventError::Lifecycle(RuntimeLifecycleError {
                state: self.lifecycle.get(),
                operation: "dispatch a module event",
            }));
        }
        if self.context.is_entered() {
            self.enqueue_host_event(PendingHostEvent::Module {
                modules: Rc::clone(modules),
                module: module.to_owned(),
                event: event.to_owned(),
                payload,
            })?;
            return Ok(true);
        }
        self.run(|| {
            if self.lifecycle.get() == RuntimeLifecycle::Running {
                crate::drain_runtime_dispatches();
            }
            let dispatched = self.dispatch_module_event_active(modules, module, event, payload)?;
            self.drain_pending_host_events()?;
            Ok(dispatched)
        })
    }

    /// Applies one deferred intrinsic measurement result.
    ///
    /// A running instance requests another frame when the result invalidates
    /// layout. A paused instance retains the result until [`Self::resume`].
    pub fn measurement_ready(
        &self,
        ready: &MeasurementReady,
    ) -> Result<DeferredMeasurementApply, RuntimeEventError> {
        if !matches!(
            self.lifecycle.get(),
            RuntimeLifecycle::Running | RuntimeLifecycle::Paused
        ) {
            return Err(RuntimeEventError::Lifecycle(RuntimeLifecycleError {
                state: self.lifecycle.get(),
                operation: "apply deferred measurement",
            }));
        }
        if self.context.is_entered() {
            self.enqueue_host_event(PendingHostEvent::Measurement(ready.clone()))?;
            return Ok(DeferredMeasurementApply::Queued);
        }
        let apply = self.run(|| {
            if self.lifecycle.get() == RuntimeLifecycle::Running {
                crate::drain_runtime_dispatches();
            }
            let apply = self.measurement_ready_active(ready)?;
            self.drain_pending_host_events()?;
            Ok(apply)
        })?;
        if self.lifecycle.get() == RuntimeLifecycle::Running
            && matches!(apply, DeferredMeasurementApply::Applied { .. })
        {
            self.wake.wake();
        }
        Ok(apply)
    }

    /// Applies one typed Host resource completion.
    ///
    /// Replaced and released generations are accepted as stale no-ops. A
    /// current completion requests a frame while the runtime is running; a
    /// paused runtime retains it until [`Self::resume`].
    pub fn dispatch_resource_event(
        &self,
        event: &ResourceEvent,
    ) -> Result<ResourceEventApply, RuntimeEventError> {
        if !matches!(
            self.lifecycle.get(),
            RuntimeLifecycle::Running | RuntimeLifecycle::Paused
        ) {
            return Err(RuntimeEventError::Lifecycle(RuntimeLifecycleError {
                state: self.lifecycle.get(),
                operation: "apply resource completion",
            }));
        }
        event
            .validate()
            .map_err(RuntimeResourceError::InvalidMessage)
            .map_err(RuntimeEventError::Resource)?;
        if self.context.is_entered() {
            self.enqueue_host_event(PendingHostEvent::Resource(event.clone()))?;
            return Ok(ResourceEventApply::Queued);
        }
        let apply = self.run(|| {
            let apply = self.resource_event_active(event)?;
            self.drain_pending_host_events()?;
            Ok(apply)
        })?;
        if self.lifecycle.get() == RuntimeLifecycle::Running && apply == ResourceEventApply::Applied
        {
            self.wake.wake();
        }
        Ok(apply)
    }

    /// Drives pending tasks and effects without advancing animations or presenting a frame.
    pub fn drive_background(&self) -> Result<(), RuntimeEventError> {
        self.require(RuntimeLifecycle::Running, "drive background work")
            .map_err(RuntimeEventError::Lifecycle)?;
        let surface = &self.surface;
        self.run(|| {
            self.activations.borrow_mut().clear();
            surface.clear_active_pointers();
            let waiting = crate::dispatch::start_dispatches();
            self.drain_pending_host_events()?;
            surface.begin_mutation_batch();
            run_tasks(waiting);
            reactive::flush_mounts();
            surface
                .finish_mutation_batch()
                .map_err(RuntimeInputError::Binding)
                .map_err(RuntimeEventError::Input)?;
            self.drain_pending_host_events()?;
            Ok(())
        })
    }

    /// Applies current Host viewport metrics, processes ready tasks and reactive
    /// changes, then produces one frame.
    ///
    /// The logical layout viewport is derived from `environment`, preventing
    /// viewport-relative style resolution and Taffy root constraints from using
    /// different dimensions.
    #[allow(clippy::too_many_arguments)]
    pub fn drive_frame<Provider: MeasurementProvider, Sink: FrameSink>(
        &self,
        timestamp_ms: f64,
        environment: StyleEnvironment,
        environment_epoch: u64,
        viewport_epoch: u32,
        measurement_provider: &mut Provider,
        frame_sink: &mut Sink,
        options: LayoutOptions,
    ) -> Result<RuntimeDrive, RuntimeDriveError<Provider::Error, Sink::Error>> {
        self.require(RuntimeLifecycle::Running, "drive a frame")
            .map_err(RuntimeDriveError::Lifecycle)?;
        let surface = &self.surface;
        let start = now_if(self.frame_timing.get());
        self.run(|| {
            surface
                .update_environment(environment)
                .map_err(RuntimeDriveError::Environment)?;
            crate::viewport::publish(environment);
            let waiting = crate::dispatch::start_dispatches();
            self.drain_pending_host_events()
                .map_err(RuntimeDriveError::HostEvent)?;
            // Use the Host frame clock so idle, stationary pointers also
            // reach the threshold without platform-specific recognizers.
            let longpresses = self
                .activations
                .borrow_mut()
                .take_longpresses(timestamp_ms, surface.surface());
            for event in longpresses {
                self.dispatch_input_active(&event, &[]).map_err(|error| {
                    RuntimeDriveError::HostEvent(RuntimeEventError::Input(error))
                })?;
            }
            surface.begin_mutation_batch();
            crate::anim_hook::step(timestamp_ms);
            run_tasks(waiting);
            reactive::flush_mounts();
            surface
                .finish_mutation_batch()
                .and_then(|()| surface.send_view_operations())
                .map_err(RuntimeDriveError::Binding)?;
            let reactive_end = now_if(start.is_some());
            surface
                .step_motion(timestamp_ms)
                .map_err(RuntimeDriveError::Motion)?;

            let pending_text_queries = surface.step_text_queries(timestamp_ms);
            let mut timing = FrameTiming::default();
            let mut present = std::time::Duration::ZERO;
            let render_start = now_if(start.is_some());
            let frame = surface
                .render_frame_timed(
                    LayoutSize::new(environment.viewport_width(), environment.viewport_height()),
                    environment_epoch,
                    viewport_epoch,
                    &mut TimedProvider {
                        inner: measurement_provider,
                        timing: start.is_some().then_some(&mut timing),
                    },
                    frame_sink,
                    options,
                    start.is_some().then_some(&mut present),
                )
                .map_err(RuntimeDriveError::Frame)?;
            let render_time = render_start.map(|render_start| render_start.elapsed());
            let recovery = matches!(frame.presentation, Some(ApplyResult::NeedSnapshot { .. }));
            let pending_frame_application =
                frame.layout.has_layout() && surface.has_pending_frame_application();
            let drained_events = self
                .drain_pending_host_events()
                .map_err(RuntimeDriveError::HostEvent)?;
            let timing = start.zip(reactive_end).zip(render_time).map(
                |((start, reactive_end), render_time)| FrameTiming {
                    total: start.elapsed(),
                    reactive: reactive_end - start,
                    layout: render_time.saturating_sub(present),
                    present,
                    ..timing
                },
            );
            Ok(RuntimeDrive {
                timing,
                frame,
                needs_frame: recovery
                    || pending_frame_application
                    || pending_text_queries
                    || self.activations.borrow().has_pending_longpress()
                    || drained_events > 0
                    || reactive::has_pending_work()
                    || surface.has_active_motion()
                    || surface.has_deferred_presentation()
                    || !self.pending_host_events.borrow().is_empty(),
            })
        })
    }

    fn dispatch_input_active(
        &self,
        event: &InputEvent,
        presentation: &[HostPresentationUpdate],
    ) -> Result<InputDispatch, RuntimeInputError> {
        // Treat listener execution and the reactive cascade it schedules as
        // one retained-scene transaction. Renderer calls still update the
        // element mirror immediately, while expensive style/subtree lowering
        // is committed once after the queue settles.
        self.surface.begin_mutation_batch();
        let dispatch = (|| {
            let routed_event = if event.target.is_none() {
                self.activations
                    .borrow()
                    .implicit_capture_target(event, |node| self.surface.is_attached(node))
                    .map(|target| InputEvent {
                        target: Some(target),
                        ..event.clone()
                    })
            } else {
                None
            };
            let routed_event = routed_event.as_ref().unwrap_or(event);
            let mut dispatch = self
                .surface
                .dispatch_input_with_presentation(routed_event, presentation)?;
            let accepts_longpress = matches!(event.kind, InputEventKind::PointerDown)
                && dispatch.target.is_some_and(|target| {
                    !self.surface.is_selectable_paragraph(target)
                        && self.surface.has_input_listener(target, "longpress")
                });
            let activation =
                self.activations
                    .borrow_mut()
                    .observe(event, dispatch.target, accepts_longpress);
            if let (InputEventKind::PointerDown, Some(pointer), Some(target)) =
                (&event.kind, event.pointer, dispatch.target)
            {
                self.activations
                    .borrow_mut()
                    .set_capture_ancestors(pointer.id, self.surface.node_ancestors(target));
            }
            // The elements a capture was taken from see their touch cancelled, as when a native
            // gesture takes it; otherwise a pressed state set on touchstart never clears.
            let handed_off = self
                .activations
                .borrow_mut()
                .take_handed_off(|pointer| self.surface.pointer_capture_target(pointer));
            for (pointer, target) in handed_off {
                self.surface.dispatch_below_capture(
                    &InputEvent {
                        kind: InputEventKind::PointerCancel,
                        pointer: Some(pointer),
                        target: None,
                        detail: WhiskerValue::Null,
                        ..event.clone()
                    },
                    target,
                )?;
            }
            if self.activations.borrow().has_pending_longpress() {
                self.wake.wake();
            }
            if let Some(activation) = activation {
                let synthesized = self.surface.dispatch_input(&activation.tap)?;
                merge_input_dispatch(&mut dispatch, synthesized);
                if activation.emits_click {
                    let click = InputEvent {
                        kind: InputEventKind::Click,
                        ..activation.tap
                    };
                    let synthesized = self.surface.dispatch_input(&click)?;
                    merge_input_dispatch(&mut dispatch, synthesized);
                }
            }
            reactive::flush();
            reactive::flush_mounts();
            Ok(dispatch)
        })();
        let finish = self
            .surface
            .finish_mutation_batch()
            .map_err(RuntimeInputError::Binding);
        match dispatch {
            Ok(dispatch) => {
                finish?;
                Ok(dispatch)
            }
            Err(error) => {
                let _ = finish;
                Err(error)
            }
        }
    }

    fn dispatch_module_event_active(
        &self,
        modules: &Rc<ModuleHost>,
        module: &str,
        event: &str,
        payload: WhiskerValue,
    ) -> Result<bool, RuntimeEventError> {
        with_module_host(modules, || {
            self.surface.begin_mutation_batch();
            let dispatched = modules.dispatch_event(module, event, payload);
            reactive::flush();
            reactive::flush_mounts();
            self.surface
                .finish_mutation_batch()
                .map_err(RuntimeInputError::Binding)
                .map_err(RuntimeEventError::Input)?;
            Ok(dispatched)
        })
    }

    fn measurement_ready_active(
        &self,
        ready: &MeasurementReady,
    ) -> Result<DeferredMeasurementApply, RuntimeEventError> {
        self.surface
            .apply_measurement_ready(ready)
            .map_err(RuntimeInputError::Binding)
            .map_err(RuntimeEventError::Input)
    }

    fn resource_event_active(
        &self,
        event: &ResourceEvent,
    ) -> Result<ResourceEventApply, RuntimeEventError> {
        self.surface
            .apply_resource_event(event)
            .map_err(RuntimeEventError::Resource)
    }

    /// A copy of a pointer event that names the revision its position refers to, if it has none.
    fn stamp_revision(&self, event: &InputEvent) -> Option<InputEvent> {
        if event.pointer.is_none() || event.presentation_revision.is_some() {
            return None;
        }
        Some(InputEvent {
            presentation_revision: Some(self.surface.settled_revision()?),
            ..event.clone()
        })
    }

    fn enqueue_host_event(&self, event: PendingHostEvent) -> Result<(), RuntimeEventError> {
        let mut pending = self.pending_host_events.borrow_mut();
        if pending.len() >= HOST_EVENT_QUEUE_CAP {
            return Err(RuntimeEventError::HostEventQueueFull {
                limit: HOST_EVENT_QUEUE_CAP,
            });
        }
        pending.push_back(event);
        drop(pending);
        self.wake.wake();
        Ok(())
    }

    fn drain_pending_host_events(&self) -> Result<usize, RuntimeEventError> {
        if self.pending_host_events.borrow().is_empty() {
            return Ok(0);
        }
        // One re-entrant burst is one retained-scene transaction. Individual
        // handlers nest into this batch, avoiding one commit per queued callback.
        self.surface.begin_mutation_batch();
        let mut drained = 0;
        let result = (|| {
            while drained < HOST_EVENT_QUEUE_CAP {
                let Some(event) = self.pending_host_events.borrow_mut().pop_front() else {
                    return Ok(());
                };
                match event {
                    PendingHostEvent::Presentation(presentation) => self
                        .surface
                        .apply_presentation(&presentation)
                        .map_err(RuntimeEventError::Input)?,
                    PendingHostEvent::Input {
                        event,
                        presentation,
                    } => {
                        let event = self.stamp_revision(&event).unwrap_or(event);
                        self.dispatch_input_active(&event, &presentation)
                            .map_err(RuntimeEventError::Input)?;
                    }
                    PendingHostEvent::Module {
                        modules,
                        module,
                        event,
                        payload,
                    } => self
                        .dispatch_module_event_active(&modules, &module, &event, payload)
                        .map(|_| ())?,
                    PendingHostEvent::Measurement(ready) => {
                        self.measurement_ready_active(&ready).map(|_| ())?
                    }
                    PendingHostEvent::Resource(event) => {
                        self.resource_event_active(&event).map(|_| ())?
                    }
                }
                drained += 1;
            }
            self.wake.wake();
            Ok(())
        })();
        let finish = self
            .surface
            .finish_mutation_batch()
            .map_err(RuntimeInputError::Binding)
            .map_err(RuntimeEventError::Input);
        match result {
            Ok(()) => finish?,
            Err(error) => {
                let _ = finish;
                return Err(error);
            }
        }
        Ok(drained)
    }

    fn require(
        &self,
        expected: RuntimeLifecycle,
        operation: &'static str,
    ) -> Result<(), RuntimeLifecycleError> {
        if self.lifecycle.get() == expected {
            Ok(())
        } else {
            Err(RuntimeLifecycleError {
                state: self.lifecycle.get(),
                operation,
            })
        }
    }
}

#[cfg(test)]
#[path = "runtime_instance/activation_tests.rs"]
mod activation_tests;
