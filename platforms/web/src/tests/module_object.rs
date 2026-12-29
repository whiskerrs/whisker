use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::wasm_bindgen_test;

use super::*;
use crate::scene::frame_sink::DomFrameSink;
use crate::{WebResourceStore, built_in_element_factories};
use whisker::__module as module_object;
use whisker::ElementRegistry;
use whisker_engine::FrameSink;
use whisker_protocol::{
    FrameHeader, FrameMode, FramePacket, LayoutGeometry, LayoutRect, NodeId, Operation,
    ProtocolVersion, SurfaceId,
};

const RUNTIME: &str =
    include_str!("../../../../crates/whisker-cng/src/templates/web/whisker_modules/runtime.js");

/// Loads the generated runtime with a class written the way generated glue is.
async fn load() {
    let script = format!(
        "{RUNTIME}
        const events = [];
        let given;
        class Player extends ModuleObject {{
          onStep(step) {{
            notify(this, 0, (writer) => {{
              writer.i64(step);
              writer.i32(-2);
              writer.f32(0.5);
              writer.f64(1e300);
            }});
          }}
          onAsk(step) {{
            return ask(this, 1, (writer) => writer.i64(step), (reader) => reader.text());
          }}
          onSurface(canvas) {{ askWithSurface(this, 2, (writer) => writer.i32(7), canvas); }}
          close() {{ events.push(`closed ${{this.onAsk(1n)}}`); }}
        }}
        class Full extends ModuleFailure {{
          $write(writer) {{
            writer.i64(-2n);
            writer.list([true], (value) => writer.bool(value));
            writer.map(new Map([['é', 7]]), (value) => writer.i32(value));
          }}
        }}
        class Clip extends ModuleView {{
          view = document.createElement('video');
          async capture(signal) {{
            events.push('capture');
            await new Promise((resolve) => signal.addEventListener('abort', resolve));
            events.push('aborted');
          }}
          propsApplied() {{ events.push(`applied ${{this.view.offsetWidth}}`); }}
          close() {{ events.push(`close ${{this.view.isConnected}}`); }}
        }}
        const create = (context) => {{
          given = context;
          return new Clip();
        }};
        registerView('web:Clip', 1n, create, (target, member, call) => {{
          if (member === 1) events.push(`src ${{call.text(1)}}`);
          else if (member === 3) events.push(`seek ${{call.f64(1)}} ${{call.bool(2)}}`);
          else if (member === 4) events.push(JSON.stringify(call.packed(1, (reader) => [...reader.map(() => [
            reader.i32(), reader.optional(() => reader.f32()) ?? null, reader.i64() + '', reader.f64(), reader.bool(),
          ])])));
          else if (member === 6) {{
            const [first, second] = [call.bytes(1), call.bytes(2)];
            // Rust's memory has to grow to receive this.
            notify(target, 0, (writer) => writer.text('x'.repeat(2 ** 26)));
            events.push(`bytes ${{first}} ${{second.length}}`);
            try {{ ask(target, 1, () => {{}}, () => {{}}); }} catch (error) {{ events.push(error.message); }}
          }}
          else call.start(1, 'capture', [], (value) => value);
        }}, (reader, space) => {{
          events.push([
            reader.text(), reader.color(), reader.i32(), reader.optional(() => reader.f64()),
            space.maxWidth, space.scaleFactor,
          ].join(' '));
          return {{ width: 12.5, height: 3 }};
        }});
        register('web:Echo', 0xfedcba9876543210n, (method, call) => {{
          switch (method) {{
            case 9: {{
              const player = new Player();
              player.onStep(1n);
              call.attach(player);
              return;
            }}
            case 10: call.object().onStep(call.i64(1)); return;
            case 13: {{
              const player = new Player();
              player.onStep(5n);
              player.end();
              player.onStep(6n);
              call.attach(player);
              return;
            }}
            case 14: call.object().onStep(7n); call.object().end(); call.object().onStep(8n); return;
            case 15: {{
              const player = call.object();
              const long = player.onAsk(2n ** 26n);
              return `${{player.onAsk(3n)}} ${{long.length}}`;
            }}
            case 17: {{
              const canvas = document.createElement('canvas');
              canvas.id = 'surface';
              call.object().onSurface(canvas);
              return;
            }}
            case 18:
              given.requestFrame((time) => {{
                events.push(`frame ${{time > 0 && time < 1000}}`);
                given.requestFrame(() => events.push('again'));
              }});
              given.requestFrame(() => events.push('second'));
              return;
            case 16: new Player().onAsk(1n); return;
            case 11: return call.i32(1) + call.f64(2);
            case 12: return call.i64(1) * 2n;
            case 0: call.attach({{
              name: call.text(1),
              upper: call.bool(2),
              close: () => events.push('close'),
              load: async (text, signal) => {{
                events.push(text);
                if (text === 'fail') throw new Error('値');
                if (text === 'full') throw new Full({{ type: 'disk' }});
                if (text === 'wait') {{
                  await new Promise((resolve) => signal.addEventListener('abort', resolve));
                  events.push('aborted');
                }}
                return text;
              }},
            }}); return;
            case 1: call.end(); return;
            case 2: return call.object().name + call.text(1) + call.position(2);
            case 6: call.start(2, 'load', [call.text(1)], (value) => value); return;
            case 7: call.cancel(); return;
            case 8: return events.splice(0).join();
            case 4: {{
              const writer = new Writer();
              writer.bool(true);
              writer.position(258);
              writer.optional(undefined, () => {{}});
              writer.optional('é', (value) => writer.text(value));
              return writer.finish();
            }}
            case 5: throw new RangeError('値');
            case 19: throw new Full('disk');
          }}
        }});"
    );
    let parts = js_sys::Array::of1(&script.into());
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("text/javascript");
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).unwrap();
    let url = web_sys::Url::create_object_url_with_blob(&blob).unwrap();
    let import = js_sys::Function::new_with_args("url", "return import(url)");
    let loaded = import.call1(&JsValue::NULL, &url.into()).unwrap();
    JsFuture::from(js_sys::Promise::from(loaded)).await.unwrap();
    connect();
}

async fn later() {
    let later = js_sys::Promise::new(&mut |resolve, _| {
        web_sys::window()
            .unwrap()
            .set_timeout_with_callback(&resolve)
            .unwrap();
    });
    JsFuture::from(later).await.unwrap();
}

/// Waits for a few frames of the browser.
async fn frames() {
    for _ in 0..4 {
        let next = js_sys::Promise::new(&mut |resolve, _| {
            web_sys::window()
                .unwrap()
                .request_animation_frame(&resolve)
                .unwrap();
        });
        JsFuture::from(next).await.unwrap();
    }
}

#[wasm_bindgen_test]
async fn values_and_errors_cross_the_boundary() {
    load().await;
    assert_eq!(with_modules(|modules| modules.find("web:Other")), Some(-1));
    let class = JsClass(with_modules(|modules| modules.find("web:Echo")).unwrap());
    assert_eq!(class.check(), 0xfedc_ba98_7654_3210);

    // An object's slot and a case have the same layout.
    let object = Argument::Case(3);
    let created = [object, Argument::Text("\u{feff}名\0"), Argument::Bool(true)];
    class.call(0, &created).unwrap();
    // Growing the memory replaces the buffer JavaScript reads.
    let grown = vec![1_u8; 32 << 20];
    let text = "🎵".repeat(1000);
    let answer = class
        .call(2, &[object, Argument::Text(&text), Argument::Case(7)])
        .unwrap();
    assert_eq!(answer.text.unwrap(), format!("{}名\0{text}7", '\u{feff}'));
    drop(grown);

    assert_eq!(
        class.call(4, &[object]).unwrap().bytes,
        [1, 2, 1, 0, 0, 0, 1, 2, 0, 0, 0, 0xc3, 0xa9]
    );
    assert_eq!(
        class.call(5, &[object]).unwrap_err(),
        ModuleError::Host {
            message: "RangeError: 値".into()
        }
        .into()
    );
    assert_eq!(
        class.call(19, &[object]).unwrap_err(),
        Thrown::Typed {
            check: -2_i64 as u64,
            message: "Full: disk".into(),
            value: [
                &[1, 0, 0, 0, 1, 1, 0, 0, 0, 2, 0, 0, 0][..],
                "é".as_bytes(),
                &[7, 0, 0, 0]
            ]
            .concat(),
        }
    );
    class.call(1, &[object]).unwrap();
}

#[wasm_bindgen_test]
async fn async_methods_start_after_the_call_and_delay_close() {
    load().await;
    let class = JsClass(with_modules(|modules| modules.find("web:Echo")).unwrap());
    let events = || class.call(8, &[]).unwrap().text.unwrap();
    let object = Argument::Case(4);
    let created = [object, Argument::Text("a"), Argument::Bool(true)];
    class.call(0, &created).unwrap();
    events();
    // Above 32 bits, so both words of the number count.
    let start = |text, number: i64| {
        let arguments = [
            object,
            Argument::Text(text),
            Argument::Call((1 << 32) + number),
        ];
        class.call(6, &arguments).unwrap();
    };
    start("wait", 1);
    start("fail", 2);
    start("full", 3);
    class.call(1, &[object]).unwrap();
    assert_eq!(events(), "");
    JsFuture::from(js_sys::Promise::resolve(&JsValue::NULL))
        .await
        .unwrap();
    assert_eq!(events(), "wait,fail,full");
    class
        .call(7, &[object, Argument::Call((1 << 32) + 1)])
        .unwrap();
    later().await;
    assert_eq!(events(), "aborted,close");
}

#[derive(Clone, Copy)]
struct Player(module_object::Id);

impl module_object::Module for Player {
    fn from_id(id: module_object::Id) -> Self {
        Self(id)
    }

    fn id(self) -> module_object::Id {
        self.0
    }

    fn move_fields(self, _: whisker::Owner) -> Option<whisker::Owner> {
        None
    }
}

type Step = (i64, i32, f32, f64);

thread_local!(static STEPS: std::cell::RefCell<Vec<Step>> = const { std::cell::RefCell::new(Vec::new()) });

impl module_object::Handled for Player {
    const CHECK: u64 = 0;
    type Calls = ();

    fn calls(_: &module_object::Handlers<Self>) -> &() {
        &()
    }

    fn receive(
        self,
        handler: u32,
        reader: &mut module_object::Reader<'_>,
        answer: &mut Vec<u8>,
    ) -> bool {
        use module_object::Field;
        if handler == 2 {
            let whisker::SurfaceHandle::WebCanvas(canvas) = reader.surface().handle().clone()
            else {
                panic!("the platform is the Web");
            };
            let canvas: web_sys::HtmlCanvasElement = canvas.unchecked_into();
            assert_eq!((canvas.id().as_str(), i32::read(reader)), ("surface", 7));
            STEPS.with_borrow_mut(|steps| steps.push((2, 0, 0.0, 0.0)));
            return true;
        }
        if handler == 1 {
            "x".repeat(i64::read(reader) as usize).write(answer);
            return true;
        }
        assert_eq!(handler, 0);
        let step = (
            i64::read(reader),
            i32::read(reader),
            f32::read(reader),
            f64::read(reader),
        );
        STEPS.with_borrow_mut(|steps| steps.push(step));
        true
    }
}

impl module_object::Object for Player {
    const NAME: &'static str = "web:Echo";
    const CHECK: u64 = 0xfedc_ba98_7654_3210;
    const HANDLERS: Option<module_object::HandlerTable<Self>> =
        module_object::Probe::<Self>::HANDLERS;

    fn linked() -> Option<std::rc::Rc<dyn std::any::Any>> {
        None
    }
}

fn create(method: u32) -> Player {
    module_object::create::<_, ModuleError>(|creator| match creator {
        module_object::Creator::Native(id, class) => {
            class.call(method, &[Argument::Object(id)])?;
            Ok(None)
        }
        module_object::Creator::Rust(..) => unreachable!("the class is written in JavaScript"),
    })
    .expect("created")
}

#[wasm_bindgen_test]
async fn handlers_reach_the_object_that_called_them() {
    load().await;
    install();
    let runtime =
        whisker::runtime::RuntimeContext::new(whisker::runtime::RuntimeWakeHandle::new(|| {}));
    let steps = || STEPS.with_borrow(|steps| steps.iter().map(|step| step.0).collect::<Vec<_>>());
    runtime.enter(|| {
        let Player(id) = create(9);
        assert_eq!(steps(), [1]);
        let class = JsClass(with_modules(|modules| modules.find("web:Echo")).unwrap());
        let object = Argument::Object(id);
        for step in [i64::MIN, 1 << 40] {
            class.call(10, &[object, Argument::Integer(step)]).unwrap();
        }
        assert_eq!(steps(), [1], "not inside the call");
        whisker::runtime::drain_runtime_dispatches();
        assert_eq!(steps(), [1, i64::MIN, 1 << 40]);
        STEPS.with_borrow(|steps| assert_eq!(steps[1], (i64::MIN, -2, 0.5, 1e300)));

        let sum = [object, Argument::Integer(-3), Argument::Number(0.25)];
        assert_eq!(class.call(11, &sum).unwrap().number, -2.75);
        let doubled = class.call(12, &[object, Argument::Integer(-1 << 40)]);
        assert_eq!(doubled.unwrap().integer, -1 << 41);
        let asked = class.call(15, &[object]).unwrap().text;
        assert_eq!(asked.as_deref(), Some("xxx 67108864"));
        class.call(17, &[object]).unwrap();
        assert_eq!(STEPS.with_borrow_mut(Vec::pop).unwrap().0, 2);
        let error = ModuleError::from(class.call(16, &[]).unwrap_err()).to_string();
        assert!(error.contains("a constructor cannot call"), "{error}");
        let events = || class.call(8, &[]).unwrap().text.unwrap();
        events();
        class.call(14, &[object]).unwrap();
        whisker::runtime::drain_runtime_dispatches();
        assert_eq!(steps(), [1, i64::MIN, 1 << 40, 7]);
        assert_eq!(events(), "closed undefined");

        create(13);
        assert_eq!(steps().last(), Some(&5));
        assert_eq!(events(), "closed undefined");
    });
}

#[wasm_bindgen_test]
async fn a_view_is_measured_with_the_layout_the_runtime_packs() {
    load().await;
    let find = |name| JsClass(with_modules(|modules| modules.find(name)).unwrap());
    let (echo, clip) = (find("web:Echo"), find("web:Clip"));
    let events = || echo.call(8, &[]).unwrap().text.unwrap();
    events();
    let mut bytes = (clip.view() as i32).to_le_bytes().to_vec();
    bytes.extend(2_f64.to_le_bytes());
    bytes.extend([2, 0, 0, 0, 0xc3, 0xa9]);
    bytes.extend(0x80ff_0102_i64.to_le_bytes());
    bytes.extend(700_i32.to_le_bytes());
    bytes.push(1);
    bytes.extend(1.5_f64.to_le_bytes());
    let measured = |width, known| {
        let request = WhiskerMeasureRequest {
            known_dimensions: [known, None],
            available_space: [width, AvailableSpace::MaxContent],
            payload_version: 1,
            payload: WhiskerValue::Bytes(bytes.clone()),
        };
        assert_eq!(measure(&request), Some(WhiskerMeasuredSize::new(12.5, 3.0)));
        events()
    };
    let values = "é #ff010280 700 1.5";
    assert_eq!(
        measured(AvailableSpace::Definite(30.0), None),
        format!("{values} 30 2")
    );
    assert_eq!(
        measured(AvailableSpace::MinContent, None),
        format!("{values} 0 2")
    );
    assert_eq!(
        measured(AvailableSpace::MaxContent, None),
        format!("{values}  2")
    );
    assert_eq!(
        measured(AvailableSpace::MaxContent, Some(7.0)),
        format!("{values} 7 2")
    );
}

#[wasm_bindgen_test]
async fn views_receive_every_prop_before_the_operations() {
    load().await;
    let find = |name| JsClass(with_modules(|modules| modules.find(name)).unwrap());
    let (echo, clip) = (find("web:Echo"), find("web:Clip"));
    assert_eq!(echo.view(), 0);
    let events = || echo.call(8, &[]).unwrap().text.unwrap();
    events();

    let document = web_sys::window().unwrap().document().unwrap();
    let root = document.create_element("div").unwrap();
    document.body().unwrap().append_child(&root).unwrap();
    let registrations = ElementRegistry::standard().registrations().to_vec();
    let element_type = registrations
        .iter()
        .find(|element| element.name == whisker::runtime::MODULE_VIEW_ELEMENT_NAME)
        .unwrap()
        .element_type;
    let surface = SurfaceId::new(1).unwrap();
    let mut sink = DomFrameSink::new_with_resources(
        document,
        root.clone(),
        surface,
        &registrations,
        &built_in_element_factories(),
        WebResourceStore::new(),
        crate::capabilities::detect_host_capabilities(),
    )
    .unwrap();
    let mut revision = 0_u64;
    let mut present = |mode, operations| {
        revision += 1;
        let (scene_epoch, base_revision) = match mode {
            FrameMode::Snapshot => (revision as u32, 0),
            FrameMode::Delta => (1, revision - 1),
        };
        let header = FrameHeader {
            version: ProtocolVersion::CURRENT,
            surface,
            scene_epoch,
            frame_id: revision,
            base_revision,
            target_revision: revision,
            viewport_epoch: 1,
            mode,
        };
        sink.present(&FramePacket { header, operations }).unwrap();
    };
    let node = NodeId::new(1).unwrap();
    let set = |member, value| Operation::SetProperty {
        node,
        property: whisker_protocol::PropertyId::view_member(member),
        value,
    };
    let run = |member, arguments| Operation::InvokeCommand {
        node,
        command: whisker_protocol::CommandId::view_member(member),
        arguments,
    };
    let seek = |to| {
        let arguments = vec![WhiskerValue::Float(to), WhiskerValue::Bool(true)];
        run(3, WhiskerValue::Array(arguments))
    };
    let object = [1 << 32 | 60, i64::from(clip.view())].map(WhiskerValue::Int);
    let create = || {
        vec![
            Operation::CreateNode { node, element_type },
            seek(1.5),
            set(0, WhiskerValue::Array(object.to_vec())),
            set(1, WhiskerValue::String("é".into())),
            Operation::SetLayout {
                node,
                geometry: LayoutGeometry {
                    border_box: LayoutRect {
                        x: 0.0,
                        y: 0.0,
                        width: 40.0,
                        height: 10.0,
                    },
                    content_box: LayoutRect {
                        x: 4.0,
                        y: 2.0,
                        width: 32.0,
                        height: 6.0,
                    },
                },
            },
        ]
    };
    present(FrameMode::Snapshot, create());
    assert_eq!(events(), "src é,applied 32,seek 1.5 true");
    let shadow = root.shadow_root().unwrap();
    let videos = || shadow.query_selector_all("video").unwrap().length();
    let video = shadow.query_selector("video").unwrap().unwrap();
    let (inner, outer) = (
        video.get_bounding_client_rect(),
        video.parent_element().unwrap().get_bounding_client_rect(),
    );
    assert_eq!(
        (inner.top() - outer.top(), inner.height()),
        (2.0, 6.0),
        "it fills the content box"
    );

    present(FrameMode::Delta, vec![seek(2.0)]);
    assert_eq!(events(), "seek 2 true");
    let mut packed = vec![1, 0, 0, 0, 2, 0, 0, 0, 0xC3, 0xA9];
    packed.extend((-3_i32).to_le_bytes());
    packed.extend([0]);
    packed.extend((-1_i64).to_le_bytes());
    packed.extend(1.5_f64.to_le_bytes());
    packed.extend([1]);
    present(
        FrameMode::Delta,
        vec![
            run(4, WhiskerValue::Bytes(packed)),
            run(4, WhiskerValue::Bytes(vec![0; 4])),
            run(
                6,
                WhiskerValue::Array([vec![255, 7], Vec::new()].map(WhiskerValue::Bytes).to_vec()),
            ),
        ],
    );
    assert_eq!(
        events(),
        r#"[["é",[-3,null,"-1",1.5,true]]],[],bytes 255,7 0,a method that borrows bytes cannot call a handler with an answer"#
    );

    echo.call(18, &[]).unwrap();
    assert_eq!(events(), "");
    frames().await;
    assert_eq!(events(), "frame true,second,again");

    let [first, second, third] = [1, 2, 3].map(|call| WhiskerValue::Int((1 << 32) + call));
    present(
        FrameMode::Delta,
        vec![
            run(5, first.clone()),
            run(5, second.clone()),
            run(5, third),
            run(2, second),
        ],
    );
    assert_eq!(events(), "");
    later().await;
    assert_eq!(events(), "capture,capture");
    present(FrameMode::Delta, vec![run(2, first)]);
    later().await;
    assert_eq!(events(), "aborted");
    echo.call(18, &[]).unwrap();
    present(FrameMode::Delta, vec![Operation::DeleteNode { node }]);
    echo.call(18, &[]).unwrap();
    frames().await;
    assert_eq!(events(), "aborted,close false");
    present(FrameMode::Snapshot, create());
    events();
    present(FrameMode::Snapshot, create());
    assert_eq!(events(), "close false,src é,applied 32,seek 1.5 true");
    assert_eq!(videos(), 1);
    drop(sink);
    assert_eq!(events(), "close false");
    root.remove();
}
