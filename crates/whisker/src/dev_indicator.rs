//! On-screen Hot Reload status badge for `whisker run`.

use whisker_dev_runtime::{DevLink, DevStatus};

use crate::css::ext::px;
use crate::css::{AlignItems, Color, Css, FlexDirection, PointerEvents, PositionKind};
use crate::runtime::view::{accepts_element_children, append_child};
use crate::{Element, RwSignal, Text, View, computed, on_cleanup, render, runtime_dispatcher};

const CONNECTED: u32 = 0x34c759;
const IDLE: u32 = 0x9a9a9a;
const FAILED: u32 = 0xff453a;

/// Adds the badge to `root` and returns `root`.
pub fn attach(root: Element) -> Element {
    // The badge is a child of the application root, not a wrapper around
    // it: the root keeps its viewport sizing. A root that takes no element
    // children (a `Text`, a fragment) shows no badge.
    if !accepts_element_children(root) {
        return root;
    }
    let Some(dispatcher) = runtime_dispatcher() else {
        return root;
    };
    let status = RwSignal::new(whisker_dev_runtime::dev_status());
    let watch = whisker_dev_runtime::watch_dev_status(move |next| {
        let next = next.clone();
        dispatcher.post(move || {
            status.try_set(next);
        });
    });
    on_cleanup(move || drop(watch));

    let badge = render! {
        View(
            style: Css::new()
                .position(PositionKind::Absolute)
                .left(px(30))
                .bottom(px(10))
                .z_index(2_000_000_000)
                .pointer_events(PointerEvents::None)
                .flex_direction(FlexDirection::Row)
                .align_items(AlignItems::Center)
                .padding_left(px(6))
                .padding_right(px(7))
                .height(px(15))
                .border_radius(px(8))
                .background_color(Color::rgba(20, 20, 20, 0.72)),
        ) {
            View(
                style: computed(move || {
                    Css::new()
                        .width(px(6))
                        .height(px(6))
                        .margin_right(px(4))
                        .border_radius(px(3))
                        .background_color(Color::hex(status.with(dot_color)))
                }),
            )
            Text(
                value: computed(move || status.with(label)),
                max_lines: 1u32,
                style: Css::new().font_size(px(9)).color(Color::hex(0xffffff)),
            )
        }
    };
    append_child(root, badge);
    root
}

fn dot_color(status: &DevStatus) -> u32 {
    if status.patch_error.is_some() {
        return FAILED;
    }
    match status.link {
        DevLink::Connected => CONNECTED,
        DevLink::Offline => IDLE,
        DevLink::NoSession | DevLink::Rejected(_) => FAILED,
    }
}

fn label(status: &DevStatus) -> String {
    let link = match &status.link {
        DevLink::Connected if status.patches == 0 => "hot reload ready".to_string(),
        DevLink::Connected => format!("hot reload #{}", status.patches),
        DevLink::Offline => "hot reload offline".to_string(),
        DevLink::NoSession => "hot reload off: not launched by whisker run".to_string(),
        DevLink::Rejected(_) => "hot reload rejected".to_string(),
    };
    if status.patch_error.is_some() {
        format!("{link} · patch failed")
    } else {
        link
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(link: DevLink, patches: u64, patch_error: Option<&str>) -> DevStatus {
        DevStatus {
            link,
            patches,
            patch_error: patch_error.map(str::to_owned),
        }
    }

    #[test]
    fn label_reports_the_link_and_the_applied_patch_count() {
        assert_eq!(
            label(&status(DevLink::Connected, 0, None)),
            "hot reload ready"
        );
        assert_eq!(label(&status(DevLink::Connected, 3, None)), "hot reload #3");
        assert_eq!(
            label(&status(DevLink::Offline, 3, None)),
            "hot reload offline"
        );
        assert_eq!(
            label(&status(DevLink::NoSession, 0, None)),
            "hot reload off: not launched by whisker run"
        );
        assert_eq!(
            label(&status(DevLink::Rejected("stale".into()), 0, None)),
            "hot reload rejected"
        );
        assert_eq!(
            label(&status(DevLink::Connected, 2, Some("dlopen failed"))),
            "hot reload #2 · patch failed"
        );
    }

    #[test]
    fn dot_is_green_only_while_connected_without_a_failed_patch() {
        assert_eq!(dot_color(&status(DevLink::Connected, 1, None)), CONNECTED);
        assert_eq!(dot_color(&status(DevLink::Connected, 1, Some("x"))), FAILED);
        assert_eq!(dot_color(&status(DevLink::Offline, 0, None)), IDLE);
        assert_eq!(dot_color(&status(DevLink::NoSession, 0, None)), FAILED);
    }
}
