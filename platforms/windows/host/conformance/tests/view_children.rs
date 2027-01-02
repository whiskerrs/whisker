//! `#[whisker::view(children)]` with a Host class in C++.

#![cfg(whisker_host_lib)]

use std::ffi::c_void;
use std::fmt::Debug;
use std::process::Command;
use std::ptr::null;

use whisker_driver::ffi_runtime::host_conformance::frame_sink;
use whisker_driver_sys::{
    MOBILE_ABI_MAJOR, MOBILE_ABI_MINOR, MobileBootstrap, MobileElementRegistration,
    WhiskerStringRef,
};
use whisker_engine::FrameSink;
use whisker_protocol::*;
use whisker_windows_host_conformance::*;

const SIZE: u32 = 100;
const WHITE: [u8; 3] = [255, 255, 255];
const ORANGE: [u8; 3] = [255, 165, 0];
const GREEN: [u8; 3] = [0, 128, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const RED: [u8; 3] = [255, 0, 0];
const FORGETFUL: &str = "WHISKER_TEST_FORGETFUL";

extern "C" fn present(host: *mut c_void, bytes: *const u8, size: usize) {
    // SAFETY: the driver passes the live Host this sink was built with and a frame valid for the call.
    unsafe { whisker_host_conformance_present(host, bytes, size) }
}

struct Scene<S> {
    host: *mut WhiskerHostConformance,
    sink: S,
    epoch: u32,
    revision: u64,
}

/// Element type 2 is the View `class`.
fn scene(class: &str) -> Scene<impl FrameSink<Error: Debug>> {
    // SAFETY: each process runs one test, so every call is on one thread.
    let host = unsafe { whisker_host_conformance_create() };
    assert!(
        !host.is_null(),
        "WinUI Host failed to start; run from an interactive logon"
    );
    let registrations = [(1, "whisker.ui/View"), (2, class)].map(|(element_type, name)| {
        MobileElementRegistration {
            element_type,
            child_policy: 1,
            measurement: 0,
            text_style: 0,
            _pad: 0,
            name: WhiskerStringRef {
                ptr: name.as_ptr().cast(),
                len: name.len(),
            },
            properties: null(),
            property_count: 0,
            events: null(),
            event_count: 0,
            commands: null(),
            command_count: 0,
        }
    });
    let bootstrap = MobileBootstrap {
        abi_major: MOBILE_ABI_MAJOR,
        abi_minor: MOBILE_ABI_MINOR,
        protocol_major: ProtocolVersion::CURRENT.major,
        protocol_minor: ProtocolVersion::CURRENT.minor,
        registrations: registrations.as_ptr(),
        registration_count: registrations.len(),
    };
    // SAFETY: `host` is live and the registrations outlive the call.
    assert!(unsafe { whisker_host_conformance_bootstrap(host, &bootstrap) });
    // SAFETY: the capability profile is a plain value.
    let capabilities = unsafe { whisker_host_conformance_capabilities() };
    Scene {
        host,
        sink: frame_sink(present, host.cast(), &capabilities),
        epoch: 1,
        revision: 0,
    }
}

impl<S: FrameSink<Error: Debug>> Scene<S> {
    /// Makes the next frame a snapshot, which replaces everything.
    fn restart(&mut self) {
        self.epoch += 1;
        self.revision = 0;
    }

    fn show(&mut self, operations: Vec<Operation>) -> impl Fn(u32, u32) -> [u8; 3] + use<S> {
        let header = FrameHeader {
            version: ProtocolVersion::CURRENT,
            surface: SurfaceId::new(1).unwrap(),
            scene_epoch: self.epoch,
            frame_id: self.revision + 1,
            base_revision: self.revision,
            target_revision: self.revision + 1,
            viewport_epoch: 1,
            mode: if self.revision == 0 {
                FrameMode::Snapshot
            } else {
                FrameMode::Delta
            },
        };
        self.revision += 1;
        self.sink
            .present(&FramePacket { header, operations })
            .unwrap();
        let mut pixels = vec![0; (SIZE * SIZE * 4) as usize];
        // SAFETY: `pixels` holds `SIZE * SIZE` RGBA pixels and the Host is live.
        assert!(unsafe {
            whisker_host_conformance_capture(self.host, SIZE, SIZE, pixels.as_mut_ptr())
        });
        move |x, y| {
            let start = ((y * SIZE + x) * 4) as usize;
            pixels[start..start + 3].try_into().unwrap()
        }
    }
}

impl<S> Drop for Scene<S> {
    fn drop(&mut self) {
        // SAFETY: nothing uses the Host after this.
        unsafe { whisker_host_conformance_destroy(self.host) };
    }
}

fn node(id: u64) -> NodeId {
    NodeId::new(id).unwrap()
}

fn paint(node: NodeId, background: [u8; 3], border: [f32; 4], radius: f32) -> Operation {
    let color = |[red, green, blue]: [u8; 3]| PaintColor::Srgba {
        red,
        green,
        blue,
        alpha: 1.0,
    };
    let length = |length| PaintLengthPercentage {
        length,
        fraction: 0.0,
    };
    let edges = |[top, right, bottom, left]: [f32; 4]| PaintEdges {
        top: length(top),
        right: length(right),
        bottom: length(bottom),
        left: length(left),
    };
    let radius = PaintCornerRadius::circular(length(radius));
    let (blue, solid) = (color(BLUE), BorderLineStyle::Solid);
    Operation::SetBoxPaint {
        node,
        paint: BoxPaint {
            background_color: color(background),
            border_widths: edges(border),
            border_colors: PaintEdges {
                top: blue.clone(),
                right: blue.clone(),
                bottom: blue.clone(),
                left: blue,
            },
            border_styles: PaintEdges {
                top: solid,
                right: solid,
                bottom: solid,
                left: solid,
            },
            border_radii: PaintCorners {
                top_left: radius,
                top_right: radius,
                bottom_right: radius,
                bottom_left: radius,
            },
        },
    }
}

fn layout(node: NodeId, [x, y, width, height]: [f32; 4], inset: f32) -> Operation {
    Operation::SetLayout {
        node,
        geometry: LayoutGeometry {
            border_box: LayoutRect {
                x,
                y,
                width,
                height,
            },
            content_box: LayoutRect {
                x: inset,
                y: inset,
                width: width - inset * 2.0,
                height: height - inset * 2.0,
            },
        },
    }
}

/// A View (2) whose border is 6 above and 4 on the other sides. The red child reaches out of it.
fn snapshot() -> Vec<Operation> {
    let [root, card, green, red] = [1, 2, 3, 4].map(node);
    let mut operations: Vec<_> = [(root, 1), (card, 2), (green, 1), (red, 1)]
        .map(|(node, element)| Operation::CreateNode {
            node,
            element_type: ElementTypeId::new(element).unwrap(),
        })
        .into();
    operations.extend([(root, card, 0), (card, green, 0), (card, red, 1)].map(
        |(parent, child, index)| Operation::InsertChild {
            parent,
            child,
            index,
        },
    ));
    operations.extend([
        layout(root, [0.0, 0.0, 100.0, 100.0], 0.0),
        layout(card, [10.0, 10.0, 60.0, 50.0], 10.0),
        layout(green, [10.0, 10.0, 20.0, 20.0], 0.0),
        layout(red, [50.0, 20.0, 30.0, 10.0], 0.0),
        paint(root, WHITE, [0.0; 4], 0.0),
        paint(card, WHITE, [6.0, 4.0, 4.0, 4.0], 0.0),
        paint(green, GREEN, [0.0; 4], 0.0),
        paint(red, RED, [0.0; 4], 0.0),
    ]);
    operations
}

fn clip(clip: OverflowClip) -> Operation {
    Operation::SetClip {
        node: node(2),
        clip: BoxClip {
            horizontal: clip,
            vertical: clip,
        },
    }
}

fn children_go_inside_the_visual_of_the_class() {
    let mut scene = scene("test:Card");
    let pixel = scene.show(snapshot());
    assert_eq!(pixel(12, 25), BLUE);
    assert_eq!(pixel(15, 17), ORANGE, "the class covers the padding");
    assert_eq!(pixel(19, 25), ORANGE);
    assert_eq!(pixel(21, 21), GREEN);
    assert_eq!(pixel(39, 39), GREEN);
    assert_eq!(pixel(41, 41), ORANGE);
    assert_eq!(pixel(80, 35), RED);

    let pixel = scene.show(vec![clip(OverflowClip::Hidden)]);
    assert_eq!(pixel(64, 35), RED);
    assert_eq!(pixel(68, 35), BLUE, "the border is not covered");
    assert_eq!(pixel(80, 35), WHITE);

    let rounded = paint(node(2), WHITE, [6.0, 4.0, 4.0, 4.0], 20.0);
    let pixel = scene.show(vec![rounded]);
    assert_eq!(pixel(16, 18), BLUE, "the corner clips the class");
    let pixel = scene.show(vec![clip(OverflowClip::Visible)]);
    assert_eq!(pixel(16, 18), ORANGE);

    let fade = |opacity| {
        vec![Operation::SetOpacity {
            node: node(2),
            opacity,
        }]
    };
    let [red, green, blue] = scene.show(fade(0.5))(25, 25);
    assert!(red.abs_diff(128) < 3 && green.abs_diff(192) < 3 && blue.abs_diff(128) < 3);
    assert_eq!(scene.show(fade(1.0))(25, 25), GREEN);

    let hide = |visibility| {
        vec![Operation::SetVisibility {
            node: node(2),
            visibility,
        }]
    };
    let pixel = scene.show(hide(Visibility::Hidden));
    assert_eq!([pixel(25, 25), pixel(45, 45)], [WHITE; 2]);
    assert_eq!(scene.show(hide(Visibility::Visible))(25, 25), GREEN);

    let pixel = scene.show(vec![
        Operation::RemoveChild {
            parent: node(2),
            child: node(3),
        },
        Operation::DeleteNode { node: node(3) },
    ]);
    assert_eq!(pixel(25, 25), ORANGE);
    assert_eq!(pixel(80, 35), RED);

    let pixel = scene.show(vec![
        clip(OverflowClip::Hidden),
        layout(node(2), [10.0, 10.0, 80.0, 50.0], 10.0),
    ]);
    assert_eq!(pixel(80, 35), RED, "the clip follows the size");

    scene.restart();
    let pixel = scene.show(snapshot());
    assert_eq!(pixel(21, 21), GREEN);
    assert_eq!(pixel(41, 41), ORANGE);

    let pixel = scene.show(vec![
        Operation::RemoveChild {
            parent: node(1),
            child: node(2),
        },
        Operation::DeleteNode { node: node(2) },
    ]);
    assert_eq!([pixel(21, 21), pixel(41, 41), pixel(80, 35)], [WHITE; 3]);
}

fn a_class_without_its_container_stops_the_app() {
    let child = Command::new(std::env::current_exe().unwrap())
        .env(FORGETFUL, "1")
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&child.stderr);
    assert!(!child.status.success());
    assert!(error.contains("`test:Forgetful`"), "{error}");
}

#[test]
fn views_with_children() {
    if std::env::var_os(FORGETFUL).is_some() {
        drop(scene("test:Forgetful").show(snapshot()));
        return;
    }
    children_go_inside_the_visual_of_the_class();
    a_class_without_its_container_stops_the_app();
}
