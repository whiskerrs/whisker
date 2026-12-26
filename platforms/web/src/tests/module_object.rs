use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::wasm_bindgen_test;

use super::*;

const RUNTIME: &str =
    include_str!("../../../../crates/whisker-cng/src/templates/web/whisker_modules/runtime.js");

/// Loads the generated runtime with a class written the way generated glue is.
async fn load() {
    let script = format!(
        "{RUNTIME}
        const events = [];
        register('web:Echo', 0xfedcba9876543210n, (method, call) => {{
          switch (method) {{
            case 0: call.attach({{
              name: call.text(1),
              upper: call.bool(2),
              close: () => events.push('close'),
              load: async (text, signal) => {{
                events.push(text);
                if (text === 'fail') throw new Error('値');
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
    class.call(1, &[object]).unwrap();
    assert_eq!(events(), "");
    JsFuture::from(js_sys::Promise::resolve(&JsValue::NULL))
        .await
        .unwrap();
    assert_eq!(events(), "wait,fail");
    class
        .call(7, &[object, Argument::Call((1 << 32) + 1)])
        .unwrap();
    let later = js_sys::Promise::new(&mut |resolve, _| {
        web_sys::window()
            .unwrap()
            .set_timeout_with_callback(&resolve)
            .unwrap();
    });
    JsFuture::from(later).await.unwrap();
    assert_eq!(events(), "aborted,close");
}
