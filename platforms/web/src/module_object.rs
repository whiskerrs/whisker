//! Calls from Rust to the TypeScript classes of modules.

use std::cell::Cell;

use wasm_bindgen::prelude::*;
use whisker::__module::{
    Answer, Argument, ModuleError, NativeClass, Thrown, ask_packed, finish, notify_packed,
    set_host_spawner, set_native_resolver,
};
use whisker::NativeSurface;
use whisker::runtime::value::WhiskerValue;
use whisker_protocol::{AvailableSpace, MeasuredSize, ModuleMeasureRequest};

use crate::request_view_frame;

#[wasm_bindgen]
extern "C" {
    /// Made by the generated `whisker_modules/runtime.js`.
    type Modules;

    #[wasm_bindgen(thread_local_v2, js_name = "__whisker_modules")]
    static MODULES: Option<Modules>;

    #[wasm_bindgen(method)]
    fn connect(
        this: &Modules,
        memory: &JsValue,
        finish: &JsValue,
        notify: &JsValue,
        ask: &JsValue,
        ask_with_surface: &JsValue,
        request_frame: &JsValue,
    );

    /// Calls what Views asked for with `requestFrame`. The time is in seconds.
    #[wasm_bindgen(method, catch, js_name = "runFrames")]
    fn run_frames(this: &Modules, time: f64) -> Result<(), JsValue>;

    /// The class's number, or -1.
    #[wasm_bindgen(method)]
    fn find(this: &Modules, name: &str) -> i32;

    #[wasm_bindgen(method)]
    fn check(this: &Modules, class: i32) -> u64;

    #[wasm_bindgen(method, catch)]
    fn call(
        this: &Modules,
        class: i32,
        method: u32,
        arguments: *const Words,
    ) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(method, js_name = "isView")]
    fn is_view(this: &Modules, class: i32) -> bool;

    #[wasm_bindgen(method, catch, js_name = "createView")]
    fn create_view(
        this: &Modules,
        class: i32,
        low: u32,
        high: u32,
        parent: &web_sys::Element,
    ) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(method, catch, js_name = "runView")]
    fn run_view(
        this: &Modules,
        class: i32,
        view: &JsValue,
        member: u32,
        arguments: *const Words,
    ) -> Result<(), JsValue>;

    #[wasm_bindgen(method, catch, js_name = "propsApplied")]
    fn props_applied(this: &Modules, view: &JsValue) -> Result<(), JsValue>;

    #[wasm_bindgen(method, catch, js_name = "closeView")]
    fn close_view(this: &Modules, view: &JsValue) -> Result<(), JsValue>;

    /// `bytes` and what follows them is what the runtime packed. `NaN` is no limit.
    #[wasm_bindgen(method, catch, js_name = "measureView")]
    fn measure_view(
        this: &Modules,
        bytes: *const u8,
        max_width: f64,
    ) -> Result<MeasuredView, JsValue>;

    type MeasuredView;

    #[wasm_bindgen(method, getter)]
    fn width(this: &MeasuredView) -> f64;

    #[wasm_bindgen(method, getter)]
    fn height(this: &MeasuredView) -> f64;

    #[wasm_bindgen(method)]
    fn describe(this: &Modules, error: &JsValue) -> String;

    /// What [`decode_thrown`] reads.
    #[wasm_bindgen(method)]
    fn thrown(this: &Modules, error: &JsValue) -> JsValue;
}

/// One argument in the layout `runtime.js` reads.
type Words = [u32; 2];

const MAX_ARGUMENTS: usize = 16;

/// Lets modules reach the classes the page loaded before the application.
pub(crate) fn install() {
    connect();
    set_host_spawner(wasm_bindgen_futures::spawn_local);
    set_native_resolver(|name| {
        let class = with_modules(|modules| modules.find(name)).filter(|class| *class >= 0)?;
        // The runtime resolves each class once and keeps it for the process.
        Some(Box::leak(Box::new(JsClass(class))))
    });
}

fn connect() {
    let finish = Closure::<dyn Fn(f64, bool, JsValue)>::new(|call, failed, value: JsValue| {
        let result = if failed {
            Err(decode_thrown(&value))
        } else {
            Ok(decode(&value))
        };
        finish(call as i64, result);
    });
    let id = |low, high| i64::from(high) << 32 | i64::from(low);
    let notify =
        Closure::<dyn Fn(u32, u32, u32, Vec<u8>)>::new(move |low, high, handler, arguments| {
            notify_packed(id(low, high), handler, arguments);
        });
    // The answer stays at the returned address until the next call.
    let ask = Closure::<dyn Fn(u32, u32, u32, Vec<u8>) -> Option<u32>>::new(
        move |low, high, handler, arguments: Vec<u8>| {
            ask_packed(id(low, high), handler, &arguments, None, |answer| {
                answer.as_ptr() as u32
            })
        },
    );
    let ask_with_surface = Closure::<dyn Fn(u32, u32, u32, Vec<u8>, JsValue)>::new(
        move |low, high, handler, arguments: Vec<u8>, canvas| {
            let surface = canvas_surface(canvas);
            ask_packed(id(low, high), handler, &arguments, Some(&surface), |_| ());
        },
    );
    let request_frame = Closure::<dyn Fn()>::new(|| {
        request_view_frame(|time| or_stop(|modules| modules.run_frames(time / 1000.0)));
    });
    // The page calls them for as long as it lives.
    let [finish, notify, ask, ask_with_surface, request_frame] = [
        finish.into_js_value(),
        notify.into_js_value(),
        ask.into_js_value(),
        ask_with_surface.into_js_value(),
        request_frame.into_js_value(),
    ];
    let memory = wasm_bindgen::memory();
    with_modules(|modules| {
        modules.connect(
            &memory,
            &finish,
            &notify,
            &ask,
            &ask_with_surface,
            &request_frame,
        );
    });
}

fn with_modules<R>(run: impl FnOnce(&Modules) -> R) -> Option<R> {
    MODULES.with(|modules| modules.as_ref().map(run))
}

struct JsClass(i32);

/// The size of a View that may not exist yet.
pub(crate) fn measure(request: &ModuleMeasureRequest) -> Option<MeasuredSize> {
    let WhiskerValue::Bytes(bytes) = &request.payload else {
        return None;
    };
    let available = match request.available_space[0] {
        AvailableSpace::Definite(width) => Some(width.max(0.0)),
        AvailableSpace::MinContent => Some(0.0),
        AvailableSpace::MaxContent => None,
    };
    let max_width = request.known_dimensions[0].or(available);
    let max_width = max_width.map_or(f64::NAN, f64::from);
    let size = or_stop(|modules| modules.measure_view(bytes.as_ptr(), max_width));
    Some(MeasuredSize::new(size.width() as f32, size.height() as f32))
}

/// The object of one View on screen. Dropping it closes the object.
pub(crate) struct JsView {
    class: i32,
    object: JsValue,
    pub(crate) has_new_props: Cell<bool>,
}

impl JsView {
    /// Creates the object from the value of the member `OBJECT` and puts its element into `parent`.
    pub(crate) fn create(value: &WhiskerValue, parent: &web_sys::Element) -> Self {
        let WhiskerValue::Array(values) = value else {
            unreachable!("a View's object is its id and its class");
        };
        let [WhiskerValue::Int(id), WhiskerValue::Int(number)] = values[..] else {
            unreachable!("a View's object is its id and its class");
        };
        let class = number as i32 - 1;
        let [low, high] = words(id);
        Self {
            class,
            object: or_stop(|modules| modules.create_view(class, low, high, parent)),
            has_new_props: Cell::new(false),
        }
    }

    pub(crate) fn run(&self, member: u32, value: &WhiskerValue) {
        // `Call` reads the arguments from index 1.
        let mut words = [[0; 2]; MAX_ARGUMENTS];
        let arguments = match value {
            WhiskerValue::Null => &[],
            WhiskerValue::Array(values) => values.as_slice(),
            value => std::slice::from_ref(value),
        };
        for (words, argument) in words[1..=arguments.len()].iter_mut().zip(arguments) {
            *words = encode_value(argument);
        }
        or_stop(|modules| modules.run_view(self.class, &self.object, member, words.as_ptr()));
    }

    pub(crate) fn props_applied(&self) {
        or_stop(|modules| modules.props_applied(&self.object));
    }
}

impl Drop for JsView {
    fn drop(&mut self) {
        or_stop(|modules| modules.close_view(&self.object));
    }
}

/// These calls cannot report an error, so one stops the app like it does on other platforms.
fn or_stop<R>(run: impl FnOnce(&Modules) -> Result<R, JsValue>) -> R {
    with_modules(|modules| {
        run(modules).unwrap_or_else(|error| panic!("{}", modules.describe(&error)))
    })
    .expect("a View has a class, which the modules hold")
}

fn encode_value(value: &WhiskerValue) -> Words {
    match value {
        WhiskerValue::Bool(value) => [u32::from(*value), 0],
        WhiskerValue::Int(value) => words(*value),
        WhiskerValue::Float(value) => words(value.to_bits() as i64),
        WhiskerValue::String(text) => [text.as_ptr() as u32, text.len() as u32],
        WhiskerValue::Bytes(bytes) => [bytes.as_ptr() as u32, bytes.len() as u32],
        _ => [0, 0],
    }
}

impl NativeClass for JsClass {
    fn view(&self) -> u32 {
        match with_modules(|modules| modules.is_view(self.0)) {
            Some(true) => self.0 as u32 + 1,
            _ => 0,
        }
    }

    fn check(&self) -> u64 {
        with_modules(|modules| modules.check(self.0)).unwrap_or_default()
    }

    fn call(&self, method: u32, arguments: &[Argument<'_>]) -> Result<Answer, Thrown> {
        let mut words = [[0; 2]; MAX_ARGUMENTS];
        for (words, argument) in words[..arguments.len()].iter_mut().zip(arguments) {
            *words = encode(argument);
        }
        with_modules(|modules| {
            modules
                .call(self.0, method, words.as_ptr())
                .map(|answer| decode(&answer))
                .map_err(|error| decode_thrown(&modules.thrown(&error)))
        })
        .unwrap_or(Err(ModuleError::Unavailable.into()))
    }
}

fn encode(argument: &Argument<'_>) -> Words {
    match argument {
        Argument::Object(id) => words(id.number()),
        Argument::Bool(value) => [u32::from(*value), 0],
        Argument::Integer(number) | Argument::Call(number) => words(*number),
        Argument::Number(value) => words(value.to_bits() as i64),
        Argument::Case(position) => [*position, 0],
        // The page has only one.
        Argument::Window => [0, 0],
        Argument::Text(text) => [text.as_ptr() as u32, text.len() as u32],
        Argument::Bytes(bytes) | Argument::Borrowed(bytes) => {
            [bytes.as_ptr() as u32, bytes.len() as u32]
        }
    }
}

fn words(value: i64) -> Words {
    [value as u32, (value >> 32) as u32]
}

fn decode(answer: &JsValue) -> Answer {
    let mut decoded = Answer::default();
    if let Some(value) = answer.as_bool() {
        decoded.integer = i64::from(value);
    } else if let Some(number) = answer.as_f64() {
        decoded.number = number;
        decoded.integer = number as i64;
    } else if answer.is_bigint() {
        // Like a cast in Rust, the value keeps its lower 64 bits.
        let value = js_sys::BigInt::as_int_n(64.0, answer.unchecked_ref());
        decoded.integer = i64::try_from(value).unwrap_or_default();
    } else if let Some(bytes) = answer.dyn_ref::<js_sys::Uint8Array>() {
        decoded.bytes = bytes.to_vec();
    } else {
        decoded.text = answer.as_string();
    }
    decoded
}

fn decode_thrown(error: &JsValue) -> Thrown {
    if let Some(packed) = error.dyn_ref::<js_sys::Uint8Array>() {
        return Thrown::unpack(&packed.to_vec());
    }
    // Without a message the View is gone.
    Thrown::Module(match error.as_string() {
        Some(message) => ModuleError::Host { message },
        None => ModuleError::Detached,
    })
}

#[cfg(target_arch = "wasm32")]
fn canvas_surface(canvas: JsValue) -> NativeSurface {
    NativeSurface::__new(whisker::SurfaceHandle::WebCanvas(canvas), None)
}

/// The workspace also builds this crate for the development machine.
#[cfg(not(target_arch = "wasm32"))]
fn canvas_surface(_: JsValue) -> NativeSurface {
    unreachable!("only a browser has a canvas")
}

#[cfg(all(test, target_arch = "wasm32"))]
#[path = "tests/module_object.rs"]
mod tests;
