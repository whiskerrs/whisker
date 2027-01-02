use whisker::css::{Color, Direction, FontStyle, TextAlign};
use whisker::event::Size;
use whisker::{EventCallback, MeasureSpace};

use crate::{AutoCapitalize, KeyboardType, ReturnKey};

/// The text field of the platform.
#[whisker::view]
pub struct InputView {
    on_edit: EventCallback<String>,
    on_commit: EventCallback<String>,
    on_focus: EventCallback<()>,
    on_blur: EventCallback<()>,
    on_submit: EventCallback<String>,
}

#[whisker::methods(InputView)]
pub trait InputViewSpec {
    /// Leaves the caret in place when the field already shows `text`.
    #[prop]
    fn set_text(&self, text: &str);
    #[prop]
    fn set_placeholder(&self, placeholder: &str);
    /// The colors are in CSS notation. An empty one is the platform's.
    #[prop]
    fn set_placeholder_color(&self, color: &str);
    #[prop]
    fn set_caret_color(&self, color: &str);
    #[prop]
    fn set_selection_color(&self, color: &str);
    #[prop]
    fn set_multiline(&self, multiline: bool);
    #[prop]
    fn set_secure(&self, secure: bool);
    #[prop]
    fn set_editable(&self, editable: bool);
    #[prop]
    fn set_auto_focus(&self, auto_focus: bool);
    /// `0` is no limit.
    #[prop]
    fn set_max_length(&self, max_length: i32);
    #[prop]
    fn set_keyboard_type(&self, keyboard_type: KeyboardType);
    #[prop]
    fn set_return_key(&self, return_key: ReturnKey);
    #[prop]
    fn set_auto_capitalize(&self, auto_capitalize: AutoCapitalize);
    #[prop]
    fn set_autocorrect(&self, autocorrect: bool);
    #[prop]
    fn set_spell_check(&self, spell_check: bool);

    #[prop(style)]
    fn set_color(&self, color: Color);
    #[prop(style)]
    fn set_font_family(&self, family: Option<&str>);
    #[prop(style)]
    fn set_font_size(&self, size: f64);
    #[prop(style)]
    fn set_font_weight(&self, weight: i32);
    #[prop(style)]
    fn set_font_style(&self, style: FontStyle);
    #[prop(style)]
    fn set_line_height(&self, height: Option<f64>);
    #[prop(style)]
    fn set_letter_spacing(&self, spacing: f64);
    #[prop(style)]
    fn set_text_align(&self, align: TextAlign);
    #[prop(style)]
    fn set_direction(&self, direction: Direction);

    fn focus(&self);
    fn blur(&self);
    /// Empties the field and reports it like an edit of the user.
    fn clear(&self);

    #[allow(clippy::too_many_arguments)]
    #[measure]
    fn measure(
        content: InputContent,
        #[prop(style)] font_family: Option<&str>,
        #[prop(style)] font_size: f64,
        #[prop(style)] font_weight: i32,
        #[prop(style)] font_style: FontStyle,
        #[prop(style)] line_height: Option<f64>,
        #[prop(style)] letter_spacing: f64,
        space: MeasureSpace,
    ) -> Size;
}

/// What the size of a field without a size of its own follows.
#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
pub struct InputContent {
    pub text: String,
    pub multiline: bool,
}

impl InputContent {
    /// As many empty lines as the field shows, so that typing does not measure again.
    pub fn lines(multiline: bool, lines: Option<u32>) -> Self {
        let lines = lines.filter(|_| multiline).unwrap_or(1).max(1);
        Self {
            text: "\n".repeat(lines as usize - 1),
            multiline,
        }
    }

    pub fn text(mut text: String, multiline: bool, secure: bool) -> Self {
        if secure {
            text = "•".repeat(text.chars().count());
        }
        Self { text, multiline }
    }
}

#[whisker::handlers]
impl InputView {
    fn edited(&self, text: String) {
        self.on_edit.run(text);
    }

    fn committed(&self, text: String) {
        self.on_commit.run(text);
    }

    fn focused(&self) {
        self.on_focus.run(());
    }

    fn blurred(&self) {
        self.on_blur.run(());
    }

    fn submitted(&self, text: String) {
        self.on_submit.run(text);
    }
}
