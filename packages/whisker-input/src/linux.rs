//! `gtk::Text`, or `gtk::TextView` with `multiline`.

use std::cell::{Cell, RefCell};
use std::fmt::Write;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use whisker::css::{Color, Direction, FontStyle, TextAlign, ToCss};
use whisker::event::Size;
use whisker::{Handlers, MeasureSpace, ViewContext};
use whisker_linux::LinuxView;
use whisker_linux::gtk4::{self as gtk, gdk, glib, pango, prelude::*};

use crate::view::{InputContent, InputViewSpec};
use crate::{AutoCapitalize, KeyboardType, ReturnKey};

#[derive(Clone)]
enum Editor {
    Line(gtk::Text),
    Area(gtk::TextView),
}

impl Editor {
    fn new(multiline: bool) -> Self {
        if !multiline {
            return Self::Line(gtk::Text::new());
        }
        let area = gtk::TextView::new();
        area.set_wrap_mode(gtk::WrapMode::WordChar);
        area.set_accepts_tab(false);
        Self::Area(area)
    }

    fn widget(&self) -> gtk::Widget {
        match self {
            Self::Line(line) => line.clone().upcast(),
            Self::Area(area) => area.clone().upcast(),
        }
    }

    fn text(&self) -> String {
        match self {
            Self::Line(line) => line.text().into(),
            Self::Area(area) => {
                let buffer = area.buffer();
                let (start, end) = buffer.bounds();
                buffer.text(&start, &end, false).into()
            }
        }
    }

    fn set_text(&self, text: &str) {
        match self {
            Self::Line(line) => line.set_text(text),
            Self::Area(area) => area.buffer().set_text(text),
        }
    }
}

struct Settings {
    text: String,
    placeholder: String,
    placeholder_color: String,
    caret_color: String,
    selection_color: String,
    multiline: bool,
    secure: bool,
    editable: bool,
    auto_focus: bool,
    max_length: i32,
    keyboard_type: KeyboardType,
    auto_capitalize: AutoCapitalize,
    autocorrect: bool,
    spell_check: bool,
    color: String,
    font_family: Option<String>,
    font_size: f64,
    font_weight: i32,
    font_style: FontStyle,
    line_height: Option<f64>,
    letter_spacing: f64,
    text_align: TextAlign,
    direction: Direction,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            text: String::new(),
            placeholder: String::new(),
            placeholder_color: String::new(),
            caret_color: String::new(),
            selection_color: String::new(),
            multiline: false,
            secure: false,
            editable: true,
            auto_focus: false,
            max_length: 0,
            keyboard_type: KeyboardType::Default,
            auto_capitalize: AutoCapitalize::Sentences,
            autocorrect: true,
            spell_check: true,
            color: String::new(),
            font_family: None,
            font_size: 14.0,
            font_weight: 400,
            font_style: FontStyle::Normal,
            line_height: None,
            letter_spacing: 0.0,
            text_align: TextAlign::Start,
            direction: Direction::Ltr,
        }
    }
}

struct Field {
    root: gtk::Overlay,
    /// The placeholder of a `gtk::TextView`, which has none.
    hint: gtk::Label,
    class: String,
    css: gtk::CssProvider,
    /// `None` until the first props have arrived.
    editor: RefCell<Option<Editor>>,
    settings: RefCell<Settings>,
    /// Set while the text changes from here, which GTK reports like typing.
    writing: Cell<bool>,
    handlers: Handlers<super::InputView>,
}

pub struct InputView {
    field: Rc<Field>,
    changed: Cell<bool>,
}

impl LinuxView for InputView {
    fn widget(&self) -> gtk::Widget {
        self.field.root.clone().upcast()
    }
}

impl Drop for InputView {
    fn drop(&mut self) {
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_remove_provider_for_display(&display, &self.field.css);
        }
    }
}

impl InputView {
    fn set(&self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.field.settings.borrow_mut());
        self.changed.set(true);
    }
}

impl InputViewSpec for InputView {
    fn new(context: ViewContext<super::InputView>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let class = format!("whisker-input-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let css = gtk::CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
        let root = gtk::Overlay::new();
        let hint = gtk::Label::new(None);
        hint.set_yalign(0.0);
        hint.set_can_target(false);
        hint.add_css_class(&format!("{class}-hint"));
        root.add_overlay(&hint);
        let field = Rc::new(Field {
            root,
            hint,
            class,
            css,
            editor: RefCell::default(),
            settings: RefCell::default(),
            writing: Cell::new(false),
            handlers: context.handlers,
        });
        let weak = Rc::downgrade(&field);
        field.root.connect_map(move |_| {
            if let Some(field) = weak.upgrade()
                && field.settings.borrow().auto_focus
            {
                field.focus();
            }
        });
        Self {
            field,
            changed: Cell::new(false),
        }
    }

    fn set_text(&self, text: &str) {
        self.field.set_text(text);
    }

    fn set_placeholder(&self, placeholder: &str) {
        self.set(|it| it.placeholder = placeholder.to_owned());
    }

    fn set_placeholder_color(&self, color: &str) {
        self.set(|it| it.placeholder_color = color.to_owned());
    }

    fn set_caret_color(&self, color: &str) {
        self.set(|it| it.caret_color = color.to_owned());
    }

    fn set_selection_color(&self, color: &str) {
        self.set(|it| it.selection_color = color.to_owned());
    }

    fn set_multiline(&self, multiline: bool) {
        self.set(|it| it.multiline = multiline);
    }

    fn set_secure(&self, secure: bool) {
        self.set(|it| it.secure = secure);
    }

    fn set_editable(&self, editable: bool) {
        self.set(|it| it.editable = editable);
    }

    fn set_auto_focus(&self, auto_focus: bool) {
        self.set(|it| it.auto_focus = auto_focus);
    }

    fn set_max_length(&self, max_length: i32) {
        self.set(|it| it.max_length = max_length);
    }

    fn set_keyboard_type(&self, keyboard_type: KeyboardType) {
        self.set(|it| it.keyboard_type = keyboard_type);
    }

    fn set_return_key(&self, _: ReturnKey) {}

    fn set_auto_capitalize(&self, auto_capitalize: AutoCapitalize) {
        self.set(|it| it.auto_capitalize = auto_capitalize);
    }

    fn set_autocorrect(&self, autocorrect: bool) {
        self.set(|it| it.autocorrect = autocorrect);
    }

    fn set_spell_check(&self, spell_check: bool) {
        self.set(|it| it.spell_check = spell_check);
    }

    fn set_color(&self, color: Color) {
        self.set(|it| it.color = color.to_css_string());
    }

    fn set_font_family(&self, family: Option<&str>) {
        self.set(|it| it.font_family = family.map(str::to_owned));
    }

    fn set_font_size(&self, size: f64) {
        self.set(|it| it.font_size = size);
    }

    fn set_font_weight(&self, weight: i32) {
        self.set(|it| it.font_weight = weight);
    }

    fn set_font_style(&self, style: FontStyle) {
        self.set(|it| it.font_style = style);
    }

    fn set_line_height(&self, height: Option<f64>) {
        self.set(|it| it.line_height = height);
    }

    fn set_letter_spacing(&self, spacing: f64) {
        self.set(|it| it.letter_spacing = spacing);
    }

    fn set_text_align(&self, align: TextAlign) {
        self.set(|it| it.text_align = align);
    }

    fn set_direction(&self, direction: Direction) {
        self.set(|it| it.direction = direction);
    }

    fn props_applied(&self) {
        if self.changed.take() {
            self.field.update_editor();
            self.field.apply_settings();
        }
    }

    fn focus(&self) {
        self.field.focus();
    }

    fn blur(&self) {
        let Some(editor) = self.field.editor() else {
            return;
        };
        let widget = editor.widget();
        if widget.has_focus()
            && let Some(window) = widget.root().and_downcast::<gtk::Window>()
        {
            GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
        }
    }

    fn clear(&self) {
        self.field.set_text("");
        self.field.handlers.edited(String::new());
    }

    fn measure(
        content: InputContent,
        font_family: Option<&str>,
        font_size: f64,
        font_weight: i32,
        font_style: FontStyle,
        line_height: Option<f64>,
        letter_spacing: f64,
        space: MeasureSpace,
    ) -> Size {
        thread_local! {
            static MEASURER: gtk::Label = gtk::Label::new(None);
        }
        let InputContent { text, multiline } = content;
        let text = if multiline {
            text
        } else {
            text.replace('\n', " ")
        };
        let layout = MEASURER.with(|label| label.create_pango_layout(Some(&text)));
        let mut font = layout.context().font_description().unwrap_or_default();
        if let Some(family) = font_family {
            font.set_family(family);
        }
        font.set_absolute_size(font_size * f64::from(pango::SCALE));
        font.set_weight(pango_weight(font_weight));
        font.set_style(match font_style {
            FontStyle::Normal => pango::Style::Normal,
            FontStyle::Italic | FontStyle::Oblique => pango::Style::Italic,
        });
        layout.set_font_description(Some(&font));
        let attributes = pango::AttrList::new();
        attributes.insert(pango::AttrInt::new_letter_spacing(
            (letter_spacing * f64::from(pango::SCALE)) as i32,
        ));
        layout.set_attributes(Some(&attributes));
        if multiline && let Some(max_width) = space.max_width {
            layout.set_wrap(pango::WrapMode::WordChar);
            layout.set_width((max_width.max(1.0) * f64::from(pango::SCALE)) as i32);
        }
        let (width, height) = layout.pixel_size();
        let height = match line_height {
            Some(line_height) => line_height * f64::from(layout.line_count().max(1)),
            None => height.into(),
        };
        Size::new(width.into(), height)
    }
}

impl Field {
    fn editor(&self) -> Option<Editor> {
        self.editor.borrow().clone()
    }

    fn focus(&self) {
        if let Some(editor) = self.editor() {
            editor.widget().grab_focus();
        }
    }

    /// Leaves the caret in place when the text is the same.
    fn set_text(&self, text: &str) {
        self.settings.borrow_mut().text = text.to_owned();
        if let Some(editor) = self.editor().filter(|editor| editor.text() != text) {
            self.write(&editor, text);
        }
        self.refresh_hint();
    }

    fn write(&self, editor: &Editor, text: &str) {
        self.writing.set(true);
        editor.set_text(text);
        self.writing.set(false);
    }

    fn update_editor(self: &Rc<Self>) {
        let multiline = self.settings.borrow().multiline;
        if matches!(
            (&*self.editor.borrow(), multiline),
            (Some(Editor::Line(_)), false) | (Some(Editor::Area(_)), true)
        ) {
            return;
        }
        let editor = Editor::new(multiline);
        let widget = editor.widget();
        widget.add_css_class(&self.class);
        widget.set_hexpand(true);
        widget.set_vexpand(true);
        self.root.set_child(Some(&widget));
        self.editor.replace(Some(editor.clone()));
        self.listen(&editor);
        let text = self.settings.borrow().text.clone();
        self.write(&editor, &text);
    }

    fn listen(self: &Rc<Self>, editor: &Editor) {
        let weak = Rc::downgrade(self);
        let changed = move || {
            if let Some(field) = weak.upgrade() {
                field.text_changed();
            }
        };
        let weak = Rc::downgrade(self);
        let submit = move || {
            if let Some(field) = weak.upgrade() {
                let text = field.settings.borrow().text.clone();
                field.handlers.submitted(text.clone());
                field.handlers.committed(text);
            }
        };
        match editor {
            Editor::Line(line) => {
                line.connect_changed(move |_| changed());
                line.connect_activate(move |_| submit());
            }
            Editor::Area(area) => {
                area.buffer().connect_changed(move |_| changed());
                let keys = gtk::EventControllerKey::new();
                keys.connect_key_pressed(move |_, key, _, state| {
                    let submits = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter)
                        && state.contains(gdk::ModifierType::CONTROL_MASK);
                    if !submits {
                        return glib::Propagation::Proceed;
                    }
                    submit();
                    glib::Propagation::Stop
                });
                area.add_controller(keys);
            }
        }
        let focus = gtk::EventControllerFocus::new();
        let handlers = self.handlers.clone();
        focus.connect_enter(move |_| handlers.focused());
        let weak = Rc::downgrade(self);
        focus.connect_leave(move |_| {
            if let Some(field) = weak.upgrade() {
                let text = field.settings.borrow().text.clone();
                field.handlers.blurred();
                field.handlers.committed(text);
            }
        });
        editor.widget().add_controller(focus);
    }

    fn text_changed(&self) {
        self.refresh_hint();
        let Some(editor) = self.editor().filter(|_| !self.writing.get()) else {
            return;
        };
        let mut text = editor.text();
        let limit = self.settings.borrow().max_length as usize;
        if limit > 0
            && let Some((end, _)) = text.char_indices().nth(limit)
        {
            text.truncate(end);
            self.write(&editor, &text);
        }
        self.settings.borrow_mut().text = text.clone();
        self.handlers.edited(text);
    }

    fn refresh_hint(&self) {
        let shown = matches!(&*self.editor.borrow(), Some(editor @ Editor::Area(_)) if editor.text().is_empty());
        self.hint.set_visible(shown);
    }

    fn apply_settings(&self) {
        let Some(editor) = self.editor() else {
            return;
        };
        let settings = self.settings.borrow();
        let purpose = match settings.keyboard_type {
            KeyboardType::Number | KeyboardType::Decimal => gtk::InputPurpose::Number,
            KeyboardType::Phone => gtk::InputPurpose::Phone,
            KeyboardType::Email => gtk::InputPurpose::Email,
            KeyboardType::Url => gtk::InputPurpose::Url,
            KeyboardType::Default if settings.secure => gtk::InputPurpose::Password,
            KeyboardType::Default => gtk::InputPurpose::FreeForm,
        };
        let mut hints = match settings.auto_capitalize {
            AutoCapitalize::Characters => gtk::InputHints::UPPERCASE_CHARS,
            AutoCapitalize::Words => gtk::InputHints::UPPERCASE_WORDS,
            AutoCapitalize::None => gtk::InputHints::LOWERCASE,
            AutoCapitalize::Sentences => gtk::InputHints::UPPERCASE_SENTENCES,
        };
        hints |= if settings.spell_check {
            gtk::InputHints::SPELLCHECK
        } else {
            gtk::InputHints::NO_SPELLCHECK
        };
        if settings.autocorrect {
            hints |= gtk::InputHints::WORD_COMPLETION;
        }
        let rtl = settings.direction == Direction::Rtl;
        let at_right = match settings.text_align {
            TextAlign::Left | TextAlign::Center => false,
            TextAlign::Right => true,
            TextAlign::Start => rtl,
            TextAlign::End => !rtl,
        };
        let (justification, position) = match settings.text_align {
            TextAlign::Center => (gtk::Justification::Center, 0.5),
            _ if at_right => (gtk::Justification::Right, 1.0),
            _ => (gtk::Justification::Left, 0.0),
        };
        match &editor {
            Editor::Line(line) => {
                line.set_placeholder_text(Some(&settings.placeholder));
                line.set_visibility(!settings.secure);
                line.set_editable(settings.editable);
                line.set_max_length(settings.max_length);
                line.set_input_purpose(purpose);
                line.set_input_hints(hints);
                line.set_alignment(position);
            }
            Editor::Area(area) => {
                area.set_editable(settings.editable);
                area.set_cursor_visible(settings.editable);
                area.set_input_purpose(purpose);
                area.set_input_hints(hints);
                area.set_justification(justification);
            }
        }
        editor.widget().set_direction(if rtl {
            gtk::TextDirection::Rtl
        } else {
            gtk::TextDirection::Ltr
        });
        self.hint.set_text(&settings.placeholder);
        self.hint.set_xalign(position);
        self.css
            .load_from_string(&style_sheet(&self.class, &settings));
        drop(settings);
        self.refresh_hint();
    }
}

fn style_sheet(class: &str, settings: &Settings) -> String {
    let family = settings
        .font_family
        .as_ref()
        .map_or("sans-serif".to_owned(), |family| {
            format!("\"{}\"", family.replace('\\', "\\\\").replace('"', "\\\""))
        });
    let mut rules = format!(
        "background: transparent; border: none; box-shadow: none; outline: none; \
         padding: 0; margin: 0; min-height: 0; font-family: {family}; font-size: {}px; \
         font-weight: {}; font-style: {}; letter-spacing: {}px; color: {};",
        settings.font_size,
        settings.font_weight,
        settings.font_style.to_css_string(),
        settings.letter_spacing,
        settings.color,
    );
    if let Some(height) = settings.line_height {
        let _ = write!(rules, " line-height: {height}px;");
    }
    if !settings.caret_color.is_empty() {
        let _ = write!(rules, " caret-color: {};", settings.caret_color);
    }
    let mut css = format!(
        ".{class}, .{class} > text {{ {rules} }}\n.{class}-hint {{ {rules} opacity: 0.5; }}\n"
    );
    if !settings.selection_color.is_empty() {
        let _ = writeln!(
            css,
            ".{class} selection, .{class} > text selection {{ background-color: {}; }}",
            settings.selection_color
        );
    }
    if !settings.placeholder_color.is_empty() {
        let _ = writeln!(
            css,
            ".{class} > placeholder, .{class}-hint {{ color: {}; opacity: 1; }}",
            settings.placeholder_color
        );
    }
    css
}

fn pango_weight(weight: i32) -> pango::Weight {
    match weight {
        ..=150 => pango::Weight::Thin,
        151..=250 => pango::Weight::Ultralight,
        251..=350 => pango::Weight::Light,
        351..=450 => pango::Weight::Normal,
        451..=550 => pango::Weight::Medium,
        551..=650 => pango::Weight::Semibold,
        651..=750 => pango::Weight::Bold,
        751..=850 => pango::Weight::Ultrabold,
        _ => pango::Weight::Heavy,
    }
}
