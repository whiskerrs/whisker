//! A text field drawn by the platform.
//!
//! ```ignore
//! use whisker::prelude::*;
//! use whisker_input::Input;
//!
//! let text = signal(String::new());
//! render! {
//!     View(style: css!(flex_direction: FlexDirection::Column)) {
//!         Input(
//!             text: text,
//!             placeholder: "Type something…",
//!             style: css!(height: px(44), font_size: px(16)),
//!         )
//!         Text(value: computed(move || format!("You typed: {}", text.get())))
//!     }
//! }
//! ```
//!
//! `text` follows what the user types, and a new value shows up in the field. To change the text
//! on the way, pass `value` instead and write it back in `on_input`:
//!
//! ```ignore
//! let code = signal(String::new());
//! render! {
//!     Input(value: code, on_input: move |typed: String| code.set(typed.to_uppercase()))
//! }
//! ```
//!
//! A reference gives access to [`focus`](Input::focus), [`blur`](Input::blur), and
//! [`clear`](Input::clear):
//!
//! ```ignore
//! let field = ElementRef::<Input>::new();
//! render! {
//!     View {
//!         Input(text: text, element_ref: field)
//!         View(on_tap: move |_| field.clear()) { Text(value: "Clear") }
//!     }
//! }
//! ```
//!
//! # Size and style
//!
//! Without a height in `style`, a field is one line high, or `lines` when it is `multiline`. With
//! `auto_size` it grows with its text up to `max_height`.
//!
//! The field uses `color`, the font, `line_height`, `letter_spacing`, and `text_align` of `style`
//! and of its parents. The colors of the caret, the placeholder, and the selection are props,
//! because CSS has no single property for them.
//!
//! | Platform | One line | `multiline` |
//! |---|---|---|
//! | iOS | `UITextField` | `UITextView`, without `placeholder` and `secure` |
//! | macOS | `NSTextField` | `NSTextView`, without `placeholder` and `secure` |
//! | Android | `EditText` | `EditText` |
//! | Web | `<input>` | `<textarea>`, unless `secure` |
//! | Linux | `GtkText` | `GtkTextView`, without `secure` |
//! | Windows | `TextBox` or `PasswordBox` | `TextBox`, without `secure` |

use std::cell::Cell;

use whisker::focus::{Focusable, note_blurred, note_focused};
use whisker::prelude::*;
use whisker::runtime::view::observe_layout;
use whisker::{Callback, Style};

#[cfg(all(target_os = "linux", feature = "gtk"))]
mod linux;
mod view;

use view::{InputContent, InputView};

/// The size of an [`Input`] in logical pixels, with its padding and border.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InputSize {
    pub width: f32,
    pub height: f32,
}

/// The on-screen keyboard of an [`Input`].
#[whisker::data]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum KeyboardType {
    #[default]
    Default,
    /// Digits.
    Number,
    /// Digits and the decimal separator.
    Decimal,
    Email,
    Phone,
    Url,
}

/// The label of the return key on the on-screen keyboard of an [`Input`].
#[whisker::data]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ReturnKey {
    #[default]
    Default,
    Done,
    Go,
    Next,
    Search,
    Send,
}

/// When the on-screen keyboard of an [`Input`] switches to capital letters by itself.
#[whisker::data]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum AutoCapitalize {
    /// At the start of a sentence.
    #[default]
    Sentences,
    /// Never, as needed for user names, e-mail addresses, and URLs.
    None,
    /// At the start of a word.
    Words,
    /// Always.
    Characters,
}

/// A text field. The [crate documentation](crate) shows how to use it.
#[derive(Clone, Copy, Default)]
pub struct Input {
    view: ElementRef<InputView>,
}

impl Input {
    /// Focuses the field, which shows the on-screen keyboard.
    pub fn focus(&self) {
        self.view.focus();
    }

    /// Takes the focus away from the field, which hides the on-screen keyboard.
    pub fn blur(&self) {
        self.view.blur();
    }

    /// Empties the field. `text` and `on_input` receive the empty text.
    pub fn clear(&self) {
        self.view.clear();
    }
}

impl Focusable for Input {
    fn focus(&self) {
        self.view.focus();
    }

    fn blur(&self) {
        self.view.blur();
    }
}

#[component]
pub fn input(
    /// Follows what the user types, and is shown when the app changes it.
    text: Option<RwSignal<String>>,
    /// The text to show, for an app that writes it back in `on_input`. `text` wins over it.
    value: Option<Signal<String>>,
    /// Receives the whole text after each edit. `text` already has it.
    on_input: Option<Callback<String>>,
    /// Receives the text when editing ends.
    on_change: Option<Callback<String>>,
    on_focus: Option<Callback<()>>,
    on_blur: Option<Callback<()>>,
    /// Receives the text when the return key is pressed. With `multiline`, the Web and desktops
    /// use Command or Ctrl with the return key.
    on_submit: Option<Callback<String>>,
    /// Shown while the field is empty.
    placeholder: Option<Signal<String>>,
    #[prop(default = false)] multiline: bool,
    /// Lets the height follow the text, within `min_height` and `max_height` of `style`.
    #[prop(default = false)]
    auto_size: bool,
    /// Receives the size after each layout that changed it.
    on_size_change: Option<Callback<InputSize>>,
    /// The height in lines with `multiline`, unless `auto_size` is set.
    lines: Option<u32>,
    /// Hides what is typed, for a password.
    #[prop(default = false)]
    secure: bool,
    #[prop(default = true)] editable: bool,
    /// Focuses the field when it appears.
    #[prop(default = false)]
    auto_focus: bool,
    /// The largest number of characters. `0` is no limit.
    max_length: Option<u32>,
    #[prop(default = KeyboardType::Default)] keyboard_type: KeyboardType,
    #[prop(default = ReturnKey::Default)] return_key: ReturnKey,
    #[prop(default = AutoCapitalize::Sentences)] auto_capitalize: AutoCapitalize,
    /// Replaces mistyped words. Turn it off for user names and other identifiers.
    #[prop(default = true)]
    autocorrect: bool,
    /// Marks mistyped words and suggests others. Turn it off for user names and other identifiers.
    #[prop(default = true)]
    spell_check: bool,
    /// In CSS notation, like the other two colors.
    caret_color: Option<Signal<String>>,
    /// `#999999` by default.
    placeholder_color: Option<Signal<String>>,
    selection_color: Option<Signal<String>>,
    style: Option<Style>,
    #[prop(default = ElementRef::new())] element_ref: ElementRef<Input>,
) -> Element {
    let shown: Signal<String> = match (text, value) {
        (Some(text), _) => text.into(),
        (None, Some(value)) => value,
        (None, None) => Signal::default(),
    };
    let content: Signal<InputContent> = if auto_size {
        computed(move || InputContent::text(shown.get(), multiline, secure)).into()
    } else {
        InputContent::lines(multiline, lines).into()
    };
    let max_length = i32::try_from(max_length.unwrap_or(0)).unwrap_or(i32::MAX);

    let element = render! {
        InputView(
            element_ref: element_ref.view,
            text: shown,
            content: content,
            placeholder: placeholder.unwrap_or_default(),
            placeholder_color: placeholder_color.unwrap_or_else(|| "#999999".into()),
            caret_color: caret_color.unwrap_or_default(),
            selection_color: selection_color.unwrap_or_default(),
            multiline: multiline,
            secure: secure,
            editable: editable,
            auto_focus: auto_focus,
            max_length: max_length,
            keyboard_type: keyboard_type,
            return_key: return_key,
            auto_capitalize: auto_capitalize,
            autocorrect: autocorrect,
            spell_check: spell_check,
            style: style.clone().unwrap_or_default(),
            on_edit: move |typed: String| {
                if let Some(text) = text {
                    text.set(typed.clone());
                }
                if let Some(on_input) = on_input {
                    on_input.run(typed);
                }
            },
            on_commit: move |text| {
                if let Some(on_change) = on_change {
                    on_change.run(text);
                }
            },
            on_focus: move |()| {
                note_focused(element_ref);
                if let Some(on_focus) = on_focus {
                    on_focus.call();
                }
            },
            on_blur: move |()| {
                note_blurred(element_ref);
                if let Some(on_blur) = on_blur {
                    on_blur.call();
                }
            },
            on_submit: move |text| {
                if let Some(on_submit) = on_submit {
                    on_submit.run(text);
                }
            },
        )
    };
    if let Some(on_size_change) = on_size_change {
        let previous = Cell::new(None);
        observe_layout(
            element,
            Box::new(move |layout| {
                let rect = layout.geometry.border_box;
                let size = InputSize {
                    width: rect.width,
                    height: rect.height,
                };
                if previous.replace(Some(size)) != Some(size) {
                    on_size_change.run(size);
                }
            }),
        );
    }
    element
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::rc::Rc;

    use whisker::css::{Color, Direction, FontStyle, TextAlign};
    use whisker::event::Size;
    use whisker::test::{mount, set_host, settled};
    use whisker::{Handlers, MeasureSpace, ViewContext, focus};

    use super::*;
    use crate::view::InputViewSpec;

    whisker::runtime_local! {
        static MEASURED: RefCell<Vec<InputContent>> = RefCell::default();
    }

    struct Fake {
        calls: RefCell<Vec<String>>,
        handlers: Handlers<InputView>,
    }

    impl Fake {
        fn called(&self, call: impl Into<String>) {
            self.calls.borrow_mut().push(call.into());
        }
    }

    impl InputViewSpec for Fake {
        fn new(context: ViewContext<InputView>) -> Self {
            Self {
                calls: RefCell::default(),
                handlers: context.handlers,
            }
        }

        fn set_text(&self, text: &str) {
            self.called(format!("text {text}"));
        }

        fn set_placeholder(&self, _: &str) {}

        fn set_placeholder_color(&self, color: &str) {
            self.called(format!("placeholder color {color}"));
        }

        fn set_caret_color(&self, _: &str) {}
        fn set_selection_color(&self, _: &str) {}
        fn set_multiline(&self, _: bool) {}
        fn set_secure(&self, _: bool) {}
        fn set_editable(&self, _: bool) {}
        fn set_auto_focus(&self, _: bool) {}

        fn set_max_length(&self, max_length: i32) {
            self.called(format!("max length {max_length}"));
        }

        fn set_keyboard_type(&self, _: KeyboardType) {}
        fn set_return_key(&self, _: ReturnKey) {}
        fn set_auto_capitalize(&self, _: AutoCapitalize) {}
        fn set_autocorrect(&self, _: bool) {}
        fn set_spell_check(&self, _: bool) {}
        fn set_color(&self, _: Color) {}
        fn set_font_family(&self, _: Option<&str>) {}
        fn set_font_size(&self, _: f64) {}
        fn set_font_weight(&self, _: i32) {}
        fn set_font_style(&self, _: FontStyle) {}
        fn set_line_height(&self, _: Option<f64>) {}
        fn set_letter_spacing(&self, _: f64) {}
        fn set_text_align(&self, _: TextAlign) {}
        fn set_direction(&self, _: Direction) {}

        fn focus(&self) {
            self.called("focus");
        }

        fn blur(&self) {
            self.called("blur");
        }

        fn clear(&self) {
            self.called("clear");
            self.handlers.edited(String::new());
        }

        fn measure(
            content: InputContent,
            _: Option<&str>,
            size: f64,
            _: i32,
            _: FontStyle,
            _: Option<f64>,
            _: f64,
            _: MeasureSpace,
        ) -> Size {
            let lines = content.text.split('\n').count();
            MEASURED.with(|measured| measured.borrow_mut().push(content));
            Size::new(10.0, lines as f64 * size)
        }
    }

    /// The texts that were measured since the last call, without repetitions.
    fn measured() -> BTreeSet<String> {
        let measured = MEASURED.with(RefCell::take).into_iter();
        measured.map(|content| content.text).collect()
    }

    fn texts<const N: usize>(texts: [&str; N]) -> BTreeSet<String> {
        texts.map(String::from).into()
    }

    #[whisker::test]
    async fn text_follows_the_field_before_on_input_runs() {
        let fields = set_host::<InputView, Fake>();
        let text = signal("a".to_owned());
        let heard = Rc::new(RefCell::new(Vec::new()));
        let typed = heard.clone();
        mount(render! {
            Input(
                text: text,
                max_length: 8u32,
                on_input: move |new: String| typed.borrow_mut().push((new, text.get())),
            )
        });
        settled().await;
        let field = &fields.alive()[0];
        assert_eq!(
            field.calls.take(),
            ["text a", "placeholder color #999999", "max length 8"]
        );
        field.handlers.edited("ab".into());
        settled().await;
        assert_eq!(*heard.borrow(), [("ab".to_owned(), "ab".to_owned())]);
        assert_eq!(field.calls.take(), ["text ab"]);
    }

    #[whisker::test]
    async fn the_app_can_change_what_was_typed() {
        let fields = set_host::<InputView, Fake>();
        let value = signal(String::new());
        mount(render! {
            Input(value: value, on_input: move |typed: String| value.set(typed.to_uppercase()))
        });
        settled().await;
        let field = &fields.alive()[0];
        field.calls.take();
        field.handlers.edited("ab".into());
        settled().await;
        assert_eq!(field.calls.take(), ["text AB"]);
    }

    #[whisker::test]
    async fn events_reach_the_app() {
        let fields = set_host::<InputView, Fake>();
        let heard = Rc::new(RefCell::new(Vec::new()));
        let [changed, focused, blurred, submitted] = [(); 4].map(|()| heard.clone());
        mount(render! {
            View {
                Input(
                    on_change: move |text| changed.borrow_mut().push(format!("change {text}")),
                    on_focus: move |()| focused.borrow_mut().push("focus".to_owned()),
                    on_blur: move |()| blurred.borrow_mut().push("blur".to_owned()),
                    on_submit: move |text| submitted.borrow_mut().push(format!("submit {text}")),
                )
                Input()
            }
        });
        settled().await;
        for field in fields.alive() {
            field.handlers.focused();
            field.handlers.submitted("a".into());
            field.handlers.committed("a".into());
            field.handlers.blurred();
        }
        settled().await;
        assert_eq!(*heard.borrow(), ["focus", "submit a", "change a", "blur"]);
    }

    #[whisker::test]
    async fn the_field_with_the_focus_is_known() {
        let fields = set_host::<InputView, Fake>();
        let shown = signal(true);
        mount(render! {
            View {
                Show(when: move || shown.get()) { Input() }
                Input()
            }
        });
        settled().await;
        let [first, second] = &fields.alive()[..] else {
            panic!("two fields")
        };
        first.calls.take();
        second.calls.take();
        first.handlers.focused();
        settled().await;
        focus::focused().unwrap().blur();
        settled().await;
        assert_eq!(first.calls.take(), ["blur"]);
        assert!(second.calls.take().is_empty());

        first.handlers.blurred();
        settled().await;
        assert!(focus::focused().is_none());

        first.handlers.focused();
        settled().await;
        shown.set(false);
        settled().await;
        assert!(focus::focused().is_none());
    }

    #[whisker::test]
    async fn clear_empties_the_text_of_the_app() {
        let fields = set_host::<InputView, Fake>();
        let text = signal("abc".to_owned());
        let input = ElementRef::<Input>::new();
        mount(render! { Input(text: text, element_ref: input) });
        settled().await;
        fields.alive()[0].calls.take();
        input.focus();
        input.clear();
        input.blur();
        settled().await;
        assert_eq!(text.get(), "");
        assert_eq!(
            fields.alive()[0].calls.take(),
            ["focus", "clear", "blur", "text "]
        );
    }

    #[whisker::test]
    async fn typing_measures_only_with_auto_size() {
        let fields = set_host::<InputView, Fake>();
        let text = signal(String::new());
        mount(render! {
            View {
                Input(text: text, multiline: true, lines: 3u32)
                Input(text: text, lines: 3u32)
            }
        });
        settled().await;
        assert_eq!(measured(), texts(["\n\n", ""]));
        fields.alive()[0].handlers.edited("a\nb".into());
        settled().await;
        assert!(measured().is_empty());

        mount(render! {
            View {
                Input(text: text, multiline: true, auto_size: true, lines: 3u32)
                Input(text: text, secure: true, auto_size: true)
            }
        });
        settled().await;
        assert_eq!(measured(), texts(["a\nb", "•••"]));
        text.set("abcd".into());
        settled().await;
        assert_eq!(measured(), texts(["abcd", "••••"]));
    }

    #[whisker::test]
    async fn the_size_is_reported_when_it_changes() {
        let _fields = set_host::<InputView, Fake>();
        let text = signal(String::new());
        let sizes = Rc::new(RefCell::new(Vec::new()));
        let seen = sizes.clone();
        mount(render! {
            Input(
                text: text,
                multiline: true,
                auto_size: true,
                on_size_change: move |size: InputSize| seen.borrow_mut().push(size.height),
                style: css!(font_size: px(20), padding: px(5)),
            )
        });
        settled().await;
        text.set("a".into());
        settled().await;
        text.set("a\nb".into());
        settled().await;
        assert_eq!(*sizes.borrow(), [30.0, 50.0]);
    }
}
