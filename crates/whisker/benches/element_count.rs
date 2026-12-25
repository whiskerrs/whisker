//! Engine time for one frame against the number of mounted elements, with a
//! Host that does nothing.
//!
//! `cargo bench -p whisker --bench element_count`

use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::time::Instant;

use whisker::css::Color;
use whisker::prelude::*;
use whisker::{RuntimeInstance, SurfaceRuntime};
use whisker_engine::whisker_protocol::{
    ApplyResult, FramePacket, MeasuredSize, MeasurementMetrics, MeasurementPayload,
    MeasurementRequest, MeasurementResponse, RenderCapabilities, SurfaceId,
};
use whisker_engine::whisker_style::StyleEnvironment;
use whisker_engine::{FrameSink, LayoutOptions, MeasurementProvider};
use whisker_runtime::{RuntimeDispatcher, RuntimeWakeHandle};

const ENVIRONMENT: StyleEnvironment = StyleEnvironment::new(400.0, 800.0, 3.0, 14.0);

struct TextMeasurer;
impl MeasurementProvider for TextMeasurer {
    type Error = Infallible;
    fn measures_synchronously(&self) -> bool {
        true
    }
    fn measure_batch(
        &mut self,
        _: SurfaceId,
        requests: &[MeasurementRequest],
        responses: &mut Vec<MeasurementResponse>,
    ) -> Result<(), Infallible> {
        responses.extend(requests.iter().map(|request| {
            let MeasurementPayload::Text(text) = &request.payload else {
                panic!("only text is measured");
            };
            let size = text.style.font_size;
            MeasurementResponse::Ready {
                key: request.key,
                environment_epoch: request.environment_epoch,
                metrics: MeasurementMetrics::from_size(MeasuredSize::new(
                    text.text.len() as f32 * size * 0.5,
                    size * 1.2,
                )),
            }
        }));
        Ok(())
    }
}

struct Accept;
impl FrameSink for Accept {
    type Error = Infallible;
    fn capabilities(&self) -> RenderCapabilities {
        RenderCapabilities::all_frame_native()
    }
    fn present(&mut self, frame: &FramePacket) -> Result<ApplyResult, Infallible> {
        Ok(ApplyResult::Accepted {
            revision: frame.header.target_revision,
        })
    }
}

#[derive(Clone, Copy)]
struct Inputs {
    text: RwSignal<usize>,
    color: RwSignal<usize>,
    width: RwSignal<usize>,
}

thread_local! {
    static INPUTS: Cell<Option<Inputs>> = const { Cell::new(None) };
    static DISPATCHER: RefCell<Option<RuntimeDispatcher>> = const { RefCell::new(None) };
}

struct App {
    runtime: RuntimeInstance,
    timestamp_ms: f64,
}

impl App {
    fn mount(elements: usize) -> Self {
        let surface = SurfaceRuntime::new(SurfaceId::new(1).unwrap(), ENVIRONMENT);
        let mut runtime = RuntimeInstance::new(surface, RuntimeWakeHandle::new(|| {}));
        runtime.mount(move || screen(elements)).unwrap();
        let mut app = Self {
            runtime,
            timestamp_ms: 0.0,
        };
        app.frame();
        app
    }

    fn unmount(mut self) {
        self.runtime.unmount().unwrap();
    }

    fn frame(&mut self) {
        self.timestamp_ms += 16.0;
        self.runtime
            .drive_frame(
                self.timestamp_ms,
                ENVIRONMENT,
                1,
                1,
                &mut TextMeasurer,
                &mut Accept,
                LayoutOptions::default(),
            )
            .unwrap();
    }

    fn median(&mut self, samples: usize, change: fn(Inputs, usize)) -> f64 {
        median((1..=samples).map(|step| {
            DISPATCHER.with_borrow(|dispatcher| {
                let dispatcher = dispatcher.as_ref().expect("the screen is mounted");
                assert!(dispatcher.post(move || change(INPUTS.get().unwrap(), step)));
            });
            let start = Instant::now();
            self.frame();
            start.elapsed().as_secs_f64() * 1e3
        }))
    }
}

fn screen(elements: usize) -> Element {
    let inputs = Inputs {
        text: RwSignal::new(0),
        color: RwSignal::new(0),
        width: RwSignal::new(0),
    };
    INPUTS.set(Some(inputs));
    DISPATCHER.set(whisker_runtime::runtime_dispatcher());
    let rows: Vec<usize> = (0..elements / 4).collect();
    render! {
        View(style: Css::new().display(Display::Flex).flex_direction(FlexDirection::Column)) {
            View(style: Css::new().display(Display::Flex)) {
                Text(value: computed(move || format!("count {}", inputs.text.get())))
            }
            View(style: computed(move || {
                Css::new()
                    .width(px(50))
                    .height(px(20))
                    .background_color(Color::rgb(inputs.color.get() as u8, 0, 0))
            }))
            View(style: computed(move || {
                Css::new().width(px(20 + inputs.width.get() as i32)).height(px(20))
            }))
            ForEach(
                each: move || rows.clone(),
                key: |row: &usize| *row,
                children: |row: ReadSignal<usize>| {
                    let row = row.get_untracked();
                    render! {
                        View(style: Css::new()
                            .display(Display::Flex)
                            .flex_direction(FlexDirection::Row)
                            .padding(px(4)))
                        {
                            View(style: Css::new().width(px(16)).height(px(16)))
                            Text(value: format!("row {row}"))
                            Text(value: format!("detail {row}"))
                        }
                    }
                },
            )
        }
    }
}

fn median(samples: impl Iterator<Item = f64>) -> f64 {
    let mut samples = samples.collect::<Vec<_>>();
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn main() {
    // `cargo test --all-targets` also runs this binary, without `--bench`.
    let measuring = std::env::args().any(|argument| argument == "--bench");
    let (sizes, samples): (&[usize], usize) = if measuring {
        (&[100, 400, 1600, 6400], 60)
    } else {
        (&[100], 1)
    };
    println!("elements  mount ms   text ms  color ms  width ms   idle ms");
    for &elements in sizes {
        let mount = median((0..samples.min(5)).map(|_| {
            let start = Instant::now();
            let app = App::mount(elements);
            let elapsed = start.elapsed().as_secs_f64() * 1e3;
            app.unmount();
            elapsed
        }));
        let mut app = App::mount(elements);
        let text = app.median(samples, |inputs, step| inputs.text.set(step));
        let color = app.median(samples, |inputs, step| inputs.color.set(step));
        let width = app.median(samples, |inputs, step| inputs.width.set(step));
        let idle = app.median(samples, |_, _| {});
        println!("{elements:>8} {mount:>9.3} {text:>9.3} {color:>9.3} {width:>9.3} {idle:>9.3}");
        app.unmount();
    }
}
