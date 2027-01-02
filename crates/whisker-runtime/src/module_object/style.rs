//! The styles a View applies itself, which it receives as `#[prop(style)]`.

use whisker_engine::whisker_style::{
    ComputedLineHeight, ComputedStyle, DirectionValue, FontFamilyValue, FontStyleValue,
    TextAlignValue,
};
use whisker_value::WhiskerValue;

use super::Field;

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewStyle {
    Color,
    FontFamily,
    FontSize,
    FontWeight,
    FontStyle,
    LineHeight,
    LetterSpacing,
    TextAlign,
    Direction,
}

/// The styles of a View with the numbers of their members.
#[doc(hidden)]
pub type ViewStyles = &'static [(ViewStyle, u32)];

impl ViewStyle {
    /// The name for a View written in C++.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::FontFamily => "font-family",
            Self::FontSize => "font-size",
            Self::FontWeight => "font-weight",
            Self::FontStyle => "font-style",
            Self::LineHeight => "line-height",
            Self::LetterSpacing => "letter-spacing",
            Self::TextAlign => "text-align",
            Self::Direction => "direction",
        }
    }

    /// Writes what [`value`](Self::value) gave as a field of packed data.
    pub(crate) fn pack(self, value: &WhiskerValue, bytes: &mut Vec<u8>) {
        match (self, value) {
            (Self::Color, WhiskerValue::Int(argb)) => argb.write(bytes),
            (_, WhiskerValue::Int(value)) => (*value as i32).write(bytes),
            (_, WhiskerValue::Float(value)) => value.write(bytes),
            (_, WhiskerValue::Bytes(packed)) => bytes.extend(packed),
            _ => unreachable!("no style has another value"),
        }
    }

    /// The computed value as a frame carries it. `color` packs one without its transition.
    pub(crate) fn value(
        self,
        style: &ComputedStyle,
        is_cpp: bool,
        color: impl FnOnce(&whisker_engine::whisker_style::ColorValue) -> i64,
    ) -> WhiskerValue {
        let text = style.inherited_text();
        let case = |position: i64, name: &str| match is_cpp {
            true => WhiskerValue::String(name.to_owned()),
            false => WhiskerValue::Int(position),
        };
        match self {
            Self::Color => WhiskerValue::Int(color(text.color())),
            Self::FontFamily => optional(
                match text.font_family() {
                    FontFamilyValue::System => None,
                    FontFamilyValue::Named(name) => Some(name.clone()),
                },
                is_cpp,
            ),
            Self::FontSize => WhiskerValue::Float(text.font_size().into()),
            Self::FontWeight => WhiskerValue::Int(text.font_weight().get().into()),
            Self::FontStyle => match text.font_style() {
                FontStyleValue::Normal => case(0, "normal"),
                FontStyleValue::Italic => case(1, "italic"),
                FontStyleValue::Oblique => case(2, "oblique"),
            },
            Self::LineHeight => optional(
                match text.line_height() {
                    ComputedLineHeight::Normal => None,
                    ComputedLineHeight::LogicalPixels(value) => Some(f64::from(value.get())),
                },
                is_cpp,
            ),
            Self::LetterSpacing => WhiskerValue::Float(text.letter_spacing().into()),
            Self::TextAlign => match text.text_align() {
                TextAlignValue::Left => case(0, "left"),
                TextAlignValue::Right => case(1, "right"),
                TextAlignValue::Center => case(2, "center"),
                TextAlignValue::Start => case(3, "start"),
                TextAlignValue::End => case(4, "end"),
            },
            Self::Direction => match style.layout().direction {
                DirectionValue::Ltr => case(0, "ltr"),
                DirectionValue::Rtl => case(1, "rtl"),
            },
        }
    }
}

fn optional<T: Field>(value: Option<T>, is_cpp: bool) -> WhiskerValue {
    if is_cpp {
        return value.to_value();
    }
    let mut bytes = Vec::new();
    value.write(&mut bytes);
    WhiskerValue::Bytes(bytes)
}

#[cfg(test)]
mod tests {
    use whisker_engine::whisker_style::{SpecifiedStyle, StyleEnvironment, resolve_style};

    use super::*;

    #[test]
    fn a_view_in_cpp_gets_names_instead_of_positions() {
        let environment = StyleEnvironment::new(100.0, 100.0, 1.0, 14.0);
        let style = resolve_style(&SpecifiedStyle::new(), None, environment).unwrap();
        let value = |style_: ViewStyle, is_cpp| style_.value(style.computed(), is_cpp, |_| 7);
        assert_eq!(
            [
                ViewStyle::Color,
                ViewStyle::TextAlign,
                ViewStyle::LineHeight
            ]
            .map(|it| value(it, true)),
            [
                WhiskerValue::Int(7),
                WhiskerValue::String("start".into()),
                WhiskerValue::Null
            ]
        );
        assert_eq!(value(ViewStyle::TextAlign, false), WhiskerValue::Int(3));
        assert_eq!(
            value(ViewStyle::LineHeight, false),
            WhiskerValue::Bytes(vec![0])
        );
    }
}
