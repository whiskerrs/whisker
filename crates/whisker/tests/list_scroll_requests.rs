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
