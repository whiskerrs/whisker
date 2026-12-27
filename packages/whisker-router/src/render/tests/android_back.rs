use super::*;
use crate::render::handle::StackBridge;
use crate::render::platform_navigation::begin_with_mode;
use crate::render::system_back::{self, BackEdge, SystemBack, SystemBackSpec};
use crate::render::transition::PB_PREVIEW_SPLIT;
use crate::render::transition::{Direction, PoseMode, pose_for};
use std::cell::Cell;
use whisker::css::{LengthPercentage, TransformFn};
use whisker::test::set_host;
use whisker::{Handlers, ModuleContext, ModuleError, provide_context};

fn android_stack() -> RouterHandle {
    let tree = CompiledTree::new(RouteTree::Stack(vec![
        RouteTree::route("", "home"),
        RouteTree::route("detail/:id", "detail"),
    ]));
    let mut registry = RouteRegistry::new();
    for id in ["home", "detail"] {
        registry = registry.route_with(id, RouteTransition::slide_fade(), |_: &RouteInstance| {
            whisker::runtime::view::create_phantom_element()
        });
    }
    let nav = RouterHandle::new((tree, registry));
    mount_node(&nav, NodePath::root());
    flush();
    nav.navigate("/detail/1").unwrap();
    flush();
    settle_animations();
    nav
}

fn assert_button_slide_fade(bridge: &StackBridge) {
    for (binding, translation, opacity) in [
        (bridge.top_pose.as_ref().unwrap(), 4.0, 0.5),
        (bridge.under_pose.as_ref().unwrap(), -2.0, 1.0),
    ] {
        let mode = binding.mode.get_untracked();
        assert!(matches!(mode, PoseMode::Transition(_, Direction::Pop)));
        let pose = pose_for(&mode, binding.role.get_untracked(), 0.5);
        let [TransformFn::TranslateX(LengthPercentage::Percentage(x))] =
            pose.transform.0.as_slice()
        else {
            panic!("button back must only translate horizontally: {pose:?}");
        };
        assert!((x.0 - translation).abs() < 0.0001);
        assert_eq!(pose.opacity, opacity);
        assert_eq!(pose.radius_px, 0.0);
    }
    assert!(bridge.dim_drive.unwrap().get_untracked().is_none());
}

#[test]
fn android_button_back_uses_a_small_slide_and_fade_without_scale() {
    with_runtime(|| {
        let nav = android_stack();
        let bridge = nav.active_stack_bridge().unwrap();
        nav.back().unwrap();
        flush();
        assert_button_slide_fade(&bridge);
        settle_animations();
        assert_eq!(nav.current().get().path, NodePath(vec![0]));
    });
}

struct FakeBack {
    handlers: Handlers<SystemBack>,
    enabled: Cell<bool>,
    exits: Cell<u32>,
}

impl SystemBackSpec for FakeBack {
    fn new(context: ModuleContext<SystemBack>) -> Result<Self, ModuleError> {
        Ok(Self {
            handlers: context.handlers,
            enabled: Cell::new(false),
            exits: Cell::new(0),
        })
    }

    fn set_enabled(&self, enabled: bool) {
        self.enabled.set(enabled);
    }

    fn corner_radius(&self) -> Result<Option<f64>, ModuleError> {
        Ok(None)
    }

    fn exit_app(&self) {
        self.exits.set(self.exits.get() + 1);
    }
}

/// Runs `body` with the detail screen shown and the back of its router observed.
fn with_observed_stack(body: impl FnOnce(RouterHandle, Rc<FakeBack>)) {
    with_runtime(|| {
        let backs = set_host::<SystemBack, FakeBack>();
        let nav = android_stack();
        provide_context(nav.clone());
        system_back::install(nav.clone());
        deliver();
        body(nav, backs.alive().pop().expect("one object"));
    });
}

/// Runs the handlers a fake called and what they changed.
fn deliver() {
    whisker::runtime::drain_runtime_dispatches();
    flush();
}

#[test]
fn a_button_does_not_start_a_swipe() {
    for with_progress in [false, true] {
        with_observed_stack(|nav, back| {
            let bridge = nav.active_stack_bridge().unwrap();
            back.handlers.on_start(BackEdge::Button);
            if with_progress {
                back.handlers.on_progress(0.5, 0.5);
            }
            deliver();
            let binding = bridge.top_pose.as_ref().unwrap();
            assert!(matches!(
                binding.mode.get_untracked(),
                PoseMode::Transition(_, Direction::Push)
            ));
            assert_eq!(
                binding.ctrl.get_untracked().value().get_untracked(),
                1.0,
                "a button preview must not scrub the swipe controller"
            );

            back.handlers.on_commit();
            deliver();
            assert_button_slide_fade(&bridge);
            settle_animations();
            assert_eq!(nav.current().get().path, NodePath(vec![0]));
        });
    }
}

#[test]
fn a_swipe_moves_the_screens_until_it_is_released() {
    with_observed_stack(|nav, back| {
        let detail = nav.current().get().path;
        let top = nav.active_stack_bridge().unwrap().top_ctrl.unwrap();

        back.handlers.on_start(BackEdge::Right);
        back.handlers.on_progress(0.5, 0.25);
        deliver();
        assert_eq!(
            top.value().get_untracked(),
            1.0 - 0.5 * (1.0 - PB_PREVIEW_SPLIT)
        );
        back.handlers.on_cancel();
        deliver();
        settle_animations();
        assert_eq!(top.value().get_untracked(), 1.0);
        assert_eq!(nav.current().get().path, detail);

        // One frame can bring the whole gesture.
        back.handlers.on_start(BackEdge::Left);
        back.handlers.on_progress(1.0, 0.25);
        back.handlers.on_commit();
        deliver();
        settle_animations();
        assert_eq!(nav.current().get().path, NodePath(vec![0]));
    });
}

#[test]
fn android_handles_back_itself_when_nothing_can_go_back() {
    with_observed_stack(|nav, back| {
        assert!(back.enabled.get());
        nav.back().unwrap();
        flush();
        assert!(!back.enabled.get());

        whisker::back::exit_app();
        assert_eq!(back.exits.get(), 1);
    });
}

#[test]
fn android_swipe_back_uses_predictive_preview_on_both_edges() {
    for edge in [SwipeEdge::Left, SwipeEdge::Right] {
        with_runtime(|| {
            let nav = android_stack();
            let bridge = begin_with_mode(&nav, PoseMode::Predictive(edge)).unwrap();
            scrub(&bridge, 0.5);
            flush();
            for binding in [bridge.top_pose.as_ref(), bridge.under_pose.as_ref()] {
                let binding = binding.unwrap();
                let mode = binding.mode.get_untracked();
                assert!(matches!(mode, PoseMode::Predictive(actual) if actual == edge));
                let progress = binding.ctrl.get_untracked().value().get_untracked();
                let pose = pose_for(&mode, binding.role.get_untracked(), progress);
                assert!(pose.transform.to_css_string().contains("scale(0.9, 0.9)"));
                assert!(pose.radius_px > 0.0);
            }
            assert!(bridge.dim_drive.unwrap().get_untracked().is_some());
            assert_eq!(nav.current().get().path, NodePath(vec![1]));
            settle(&nav, &bridge, true, None);
            settle_animations();
            assert_eq!(nav.current().get().path, NodePath(vec![0]));
        });
    }
}

#[test]
fn android_button_back_after_cancelled_swipe_does_not_reuse_predictive_pose() {
    with_runtime(|| {
        let nav = android_stack();
        let bridge = begin_with_mode(&nav, PoseMode::Predictive(SwipeEdge::Left)).unwrap();
        scrub(&bridge, 0.35);
        settle(&nav, &bridge, false, None);
        settle_animations();
        assert_eq!(nav.current().get().path, NodePath(vec![1]));
        nav.back().unwrap();
        flush();
        assert_button_slide_fade(&bridge);
        settle_animations();
        assert_eq!(nav.current().get().path, NodePath(vec![0]));
    });
}
