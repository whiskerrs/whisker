//! Headless tests for how a List's scroll offset reacts to source changes,
//! `ListHandle::scroll_to` and measurements. The Host never reports a scroll
//! here, so the offset is the one the virtualizer believes it has.

use std::convert::Infallible;
use whisker::SurfaceRuntime;
use whisker::prelude::*;
use whisker::runtime::reactive::{__reset_for_tests, Owner};
use whisker::runtime::view::{set_root, with_installed_renderer};
use whisker_engine::whisker_layout::LayoutSize;
use whisker_engine::whisker_protocol::{
    InputEvent, InputEventKind, MeasurementRequest, MeasurementResponse, NodeId, Operation,
    SurfaceId, WhiskerValue,
};
use whisker_engine::whisker_style::StyleEnvironment;
use whisker_engine::{LayoutOptions, MeasurementProvider, RecordingRenderer};

struct NoText;
impl MeasurementProvider for NoText {
    type Error = Infallible;
    fn measure_batch(
        &mut self,
        _: SurfaceId,
        requests: &[MeasurementRequest],
        _: &mut Vec<MeasurementResponse>,
    ) -> Result<(), Self::Error> {
        assert!(requests.is_empty());
        Ok(())
    }
}

fn frame(surface: &SurfaceRuntime, renderer: &mut RecordingRenderer, epoch: u32) {
    surface
        .render_frame(
            LayoutSize::new(390.0, 600.0),
            1,
            epoch,
            &mut NoText,
            renderer,
            LayoutOptions::default(),
        )
        .unwrap();
}

fn scroll_node(surface: &SurfaceRuntime, renderer: &RecordingRenderer) -> NodeId {
    let scroll_type = surface
        .element_registrations()
        .iter()
        .find(|registration| registration.name == whisker::SCROLL_VIEW_ELEMENT_NAME)
        .unwrap()
        .element_type;
    renderer.frames()[0]
        .packet
        .operations
        .iter()
        .find_map(|operation| match operation {
            Operation::CreateNode {
                node, element_type, ..
            } if *element_type == scroll_type => Some(*node),
            _ => None,
        })
        .unwrap()
}

fn report_scroll(surface: &SurfaceRuntime, node: NodeId, offset: f64) {
    with_installed_renderer(surface.renderer(), || {
        surface
            .dispatch_input(&InputEvent {
                presentation_revision: None,
                surface: surface.surface(),
                timestamp_ms: offset,
                kind: InputEventKind::Named("scroll".into()),
                pointer: None,
                target: Some(node),
                detail: WhiskerValue::map([
                    ("scrollTop", WhiskerValue::Float(offset)),
                    ("viewportHeight", WhiskerValue::Float(600.0)),
                ]),
            })
            .unwrap();
        whisker::flush();
    });
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Reset {
    None,
    EffectBeforeList,
    EffectAfterList,
    EarlierFlush,
}

/// Rows 0..300 narrowed to 100..300 while row 120 is at the top: the item
/// anchor alone moves the offset from 6000 to row 120's new start, 1000.
fn offset_after_narrowing(reset: Reset) -> f64 {
    __reset_for_tests();
    let owner = Owner::new(None);
    let surface = SurfaceRuntime::new(
        SurfaceId::new(93).unwrap(),
        StyleEnvironment::new(390.0, 600.0, 1.0, 14.0),
    );
    let narrowed = owner.with(|| signal(false));
    let handle = owner.with(ListHandle::<u32>::new);
    let scroll_to_start_on_change = |handle: ListHandle<u32>| {
        effect(move || {
            if narrowed.get() {
                handle
                    .scroll_to(ListScrollTarget::Start, ScrollBehavior::Instant)
                    .unwrap();
            }
        });
    };
    with_installed_renderer(surface.renderer(), || {
        let root = owner.with(|| {
            if reset == Reset::EffectBeforeList {
                scroll_to_start_on_change(handle.clone());
            }
            let list = render! {
                List(
                    list_ref: handle.r(),
                    style: css!(width: percent(100), height: px(600)),
                    each: move || {
                        (if narrowed.get() { 100_u32 } else { 0 }..300).collect::<Vec<_>>()
                    },
                    key: |row: &u32| *row,
                    children: |_row: ReadSignal<u32>| render! {
                        View(style: css!(height: px(50), flex_shrink: 0.0))
                    },
                )
            };
            if reset == Reset::EffectAfterList {
                scroll_to_start_on_change(handle.clone());
            }
            list
        });
        set_root(root);
    });
    let mut renderer = RecordingRenderer::new(surface.surface());
    for epoch in 1..=3 {
        frame(&surface, &mut renderer, epoch);
    }
    let node = scroll_node(&surface, &renderer);
    report_scroll(&surface, node, 6000.0);
    for epoch in 4..=6 {
        frame(&surface, &mut renderer, epoch);
    }
    assert_eq!(handle.snapshot().unwrap().first_visible_key, Some(120));
    if reset == Reset::EarlierFlush {
        with_installed_renderer(surface.renderer(), || {
            handle
                .scroll_to(ListScrollTarget::Start, ScrollBehavior::Instant)
                .unwrap();
            whisker::flush();
        });
        frame(&surface, &mut renderer, 7);
    }
    with_installed_renderer(surface.renderer(), || {
        narrowed.set(true);
        whisker::flush();
    });
    for epoch in 8..=12 {
        frame(&surface, &mut renderer, epoch);
    }
    let offset = handle.snapshot().unwrap().offset;
    with_installed_renderer(surface.renderer(), || owner.dispose());
    offset
}

#[test]
fn a_source_change_keeps_the_first_visible_row_in_place() {
    assert_eq!(offset_after_narrowing(Reset::None), 1000.0);
}

#[test]
fn a_scroll_to_in_the_flush_of_a_source_change_overrides_the_item_anchor() {
    assert_eq!(offset_after_narrowing(Reset::EffectBeforeList), 0.0);
    assert_eq!(offset_after_narrowing(Reset::EffectAfterList), 0.0);
}

#[test]
fn a_scroll_to_from_an_earlier_flush_does_not_override_the_item_anchor() {
    assert_eq!(offset_after_narrowing(Reset::EarlierFlush), 1000.0);
}

#[test]
fn a_changed_estimate_does_not_move_the_unmeasured_rows_above_the_anchor() {
    __reset_for_tests();
    let owner = Owner::new(None);
    let surface = SurfaceRuntime::new(
        SurfaceId::new(92).unwrap(),
        StyleEnvironment::new(390.0, 600.0, 1.0, 14.0),
    );
    let handle = owner.with(ListHandle::<u32>::new);
    with_installed_renderer(surface.renderer(), || {
        let root = owner.with(|| {
            render! {
                List(
                    list_ref: handle.r(),
                    style: css!(width: percent(100), height: px(600)),
                    each: || (0_u32..2000).collect::<Vec<_>>(),
                    key: |row: &u32| *row,
                    children: |row: ReadSignal<u32>| render! {
                        View(
                            style: css!(
                                height: px(if row.get_untracked() < 500 { 40 } else { 120 }),
                                flex_shrink: 0.0,
                            ),
                        )
                    },
                )
            }
        });
        set_root(root);
    });
    let mut renderer = RecordingRenderer::new(surface.surface());
    for epoch in 1..=3 {
        frame(&surface, &mut renderer, epoch);
    }
    let node = scroll_node(&surface, &renderer);
    report_scroll(&surface, node, 20_000.0);
    for epoch in 4..=8 {
        frame(&surface, &mut renderer, epoch);
        assert_eq!(
            handle.snapshot().unwrap().offset,
            20_000.0,
            "the 120px rows from the anchor on raise the estimate of the 40px rows above it"
        );
    }
    with_installed_renderer(surface.renderer(), || owner.dispose());
}

/// Two Lists behind one `Show`, sharing `handle`: rows 0..300 of 50px, or rows
/// 1000..1100 of 80px once `second` is set. `after_second` runs in the swap's
/// flush, once the second List is built.
fn swapped_lists(
    second: RwSignal<bool>,
    shown: RwSignal<bool>,
    handle: ListHandle<u32>,
    after_second: fn(&ListHandle<u32>),
) -> Element {
    let list = move |handle: ListHandle<u32>, rows: std::ops::Range<u32>, height: i32| {
        render! {
            List(
                list_ref: handle.r(),
                style: css!(width: percent(100), height: px(600)),
                each: move || rows.clone().collect::<Vec<_>>(),
                key: |row: &u32| *row,
                children: move |_row: ReadSignal<u32>| render! {
                    View(style: css!(height: px(height), flex_shrink: 0.0))
                },
            )
        }
    };
    let lists = move || {
        let (first, other) = (handle.clone(), handle.clone());
        render! {
            Show(
                when: move || !second.get(),
                fallback: move || {
                    let element = list(other.clone(), 1000..1100, 80);
                    after_second(&other);
                    element
                },
            ) {
                {list(first.clone(), 0..300, 50)}
            }
        }
    };
    render! {
        View(style: css!(width: percent(100), height: px(600))) {
            Show(when: move || shown.get()) { {lists()} }
        }
    }
}

struct SwapHarness {
    owner: Owner,
    surface: SurfaceRuntime,
    renderer: RecordingRenderer,
    epoch: u32,
    handle: ListHandle<u32>,
    second: RwSignal<bool>,
    shown: RwSignal<bool>,
}

impl SwapHarness {
    fn new(after_second: fn(&ListHandle<u32>)) -> Self {
        __reset_for_tests();
        let owner = Owner::new(None);
        let surface = SurfaceRuntime::new(
            SurfaceId::new(94).unwrap(),
            StyleEnvironment::new(390.0, 600.0, 1.0, 14.0),
        );
        let (handle, second, shown) = owner.with(|| {
            (
                ListHandle::<u32>::new(),
                RwSignal::new(false),
                RwSignal::new(true),
            )
        });
        with_installed_renderer(surface.renderer(), || {
            let root = owner.with(|| swapped_lists(second, shown, handle.clone(), after_second));
            set_root(root);
        });
        let renderer = RecordingRenderer::new(surface.surface());
        let mut harness = Self {
            owner,
            surface,
            renderer,
            epoch: 0,
            handle,
            second,
            shown,
        };
        harness.frames();
        harness
    }

    fn frames(&mut self) {
        for _ in 0..4 {
            self.epoch += 1;
            frame(&self.surface, &mut self.renderer, self.epoch);
        }
    }

    fn set(&mut self, signal: RwSignal<bool>, value: bool) {
        with_installed_renderer(self.surface.renderer(), || {
            signal.set(value);
            whisker::flush();
        });
    }

    fn scroll_to(&self, target: ListScrollTarget<u32>) -> Result<(), ListHandleError> {
        with_installed_renderer(self.surface.renderer(), || {
            self.handle.scroll_to(target, ScrollBehavior::Instant)
        })
    }

    fn finish(self) {
        with_installed_renderer(self.surface.renderer(), || self.owner.dispose());
    }
}

#[test]
fn swapping_lists_leaves_the_shared_handle_on_the_new_list() {
    let mut harness = SwapHarness::new(|_| {});
    let first = scroll_node(&harness.surface, &harness.renderer);
    report_scroll(&harness.surface, first, 6000.0);
    harness.frames();
    let bound = harness.owner.with(|| harness.handle.bound());

    harness.set(harness.second, true);
    let snapshot = harness.handle.snapshot().expect("the new list is mounted");
    assert!(bound.get());
    assert_eq!(snapshot.offset, 0.0);
    assert_eq!(snapshot.first_visible_key, Some(1000));

    harness.frames();
    let snapshot = harness.handle.snapshot().unwrap();
    assert_eq!(snapshot.content_extent, 8000.0);
    assert_eq!(snapshot.first_visible_key, Some(1000));
    assert_eq!(harness.scroll_to(ListScrollTarget::End), Ok(()));
    assert_eq!(
        harness.scroll_to(ListScrollTarget::key(5, ScrollAlignment::Start)),
        Err(ListHandleError::TargetNotFound)
    );
    harness.finish();
}

#[test]
fn unmounting_a_list_unbinds_its_handle() {
    let mut harness = SwapHarness::new(|_| {});
    let bound = harness.owner.with(|| harness.handle.bound());
    assert!(bound.get());

    harness.set(harness.shown, false);
    assert!(!bound.get());
    assert_eq!(harness.handle.snapshot(), None);
    assert_eq!(
        harness.scroll_to(ListScrollTarget::Start),
        Err(ListHandleError::NotBound)
    );
    harness.finish();
}

#[test]
fn a_swapped_in_list_does_not_expose_the_old_lists_rows() {
    let mut harness = SwapHarness::new(|handle| {
        let snapshot = handle.snapshot().expect("the new list is bound");
        assert_eq!(snapshot.visible_keys, Vec::<u32>::new());
        assert_eq!(snapshot.content_extent, 0.0);
        assert_eq!(
            handle.scroll_to(
                ListScrollTarget::key(5, ScrollAlignment::Start),
                ScrollBehavior::Instant,
            ),
            Err(ListHandleError::TargetNotFound)
        );
    });
    harness.set(harness.second, true);
    harness.frames();
    let snapshot = harness.handle.snapshot().unwrap();
    assert_eq!(snapshot.first_visible_key, Some(1000));
    harness.finish();
}

#[test]
fn a_scroll_to_in_the_flush_of_a_swap_applies_to_the_new_list() {
    let mut harness = SwapHarness::new(|handle| {
        handle
            .scroll_to(ListScrollTarget::offset(3000.0), ScrollBehavior::Instant)
            .unwrap();
    });
    harness.set(harness.second, true);
    harness.frames();
    assert_eq!(harness.handle.snapshot().unwrap().offset, 3000.0);
    harness.finish();

    let mut harness = SwapHarness::new(|_| {});
    let (handle, surface) = (harness.handle.clone(), &harness.surface);
    with_installed_renderer(surface.renderer(), || {
        handle
            .scroll_to(ListScrollTarget::offset(3000.0), ScrollBehavior::Instant)
            .unwrap();
        harness.second.set(true);
        whisker::flush();
    });
    harness.frames();
    assert_eq!(harness.handle.snapshot().unwrap().offset, 3000.0);
    harness.finish();
}
