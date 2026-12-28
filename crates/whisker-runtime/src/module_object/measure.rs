//! `#[measure]`: the size of a View's content, which layout asks for before the View exists.

use std::any::TypeId;

use whisker_engine::whisker_protocol::{
    AvailableSpace, MeasureConstraints, MeasuredSize, WhiskerValue,
};

use super::{Arguments, Field, Object, RustClass, Target, ViewClass, ViewStyle};
use crate::event::Size;

/// The space that layout has for the content of a View.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct MeasureSpace {
    /// `None` without a limit. `0.0` asks for the narrowest width the content can have.
    pub max_width: Option<f64>,
    /// The physical pixels of one logical pixel.
    pub scale_factor: f64,
}

/// The arguments are the scale factor, the content if the function takes one, and the styles.
#[doc(hidden)]
pub type RustMeasure = fn(&Arguments<'_>, MeasureSpace) -> Size;

/// What the `#[measure]` of a View takes.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct Measured {
    pub content: Option<&'static str>,
    pub styles: &'static [ViewStyle],
}

/// How to measure one View.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct ViewMeasure {
    name: &'static str,
    /// Views of two types with equal content have different sizes.
    pub(crate) view: TypeId,
    pub(crate) measured: Measured,
    pub(crate) by: Measurer,
}

#[derive(Clone, Copy)]
pub(crate) enum Measurer {
    Rust(RustMeasure),
    /// The number of the class.
    Native(u32),
    Cpp,
}

impl ViewMeasure {
    /// Without a class the View is written in C++.
    pub fn of<T: Object>(class: Option<&ViewClass>, measured: Measured) -> Self {
        Self {
            name: T::NAME,
            view: TypeId::of::<T>(),
            measured,
            by: match class.map(|class| &class.0) {
                None => Measurer::Cpp,
                Some(Target::Native(class)) => Measurer::Native(class.view()),
                Some(Target::Rust(class)) => Measurer::Rust(
                    class
                        .downcast_ref::<RustClass>()
                        .and_then(|class| class.measure)
                        .expect("a class of this contract measures"),
                ),
            },
        }
    }

    /// What the Host receives. A View in C++ reads its values by name, and generated glue reads
    /// one buffer that starts with the number of the class.
    pub(crate) fn data(
        &self,
        scale_factor: f32,
        content: Option<&WhiskerValue>,
        styles: &[WhiskerValue],
    ) -> WhiskerValue {
        let scale = WhiskerValue::Float(scale_factor.into());
        let values = content.into_iter().chain(styles).cloned();
        match self.by {
            Measurer::Cpp => {
                let styles = self.measured.styles.iter().map(|style| style.name());
                let names = self.measured.content.into_iter().chain(styles);
                let scale = [("scale-factor", scale)];
                WhiskerValue::map(scale.into_iter().chain(names.zip(values)))
            }
            Measurer::Rust(_) => {
                WhiskerValue::Array(std::iter::once(scale).chain(values).collect())
            }
            Measurer::Native(class) => {
                let mut bytes = Vec::new();
                (class as i32).write(&mut bytes);
                f64::from(scale_factor).write(&mut bytes);
                if let Some(WhiskerValue::Bytes(content)) = content {
                    bytes.extend(content);
                }
                for (style, value) in self.measured.styles.iter().zip(styles) {
                    style.pack(value, &mut bytes);
                }
                WhiskerValue::Bytes(bytes)
            }
        }
    }

    /// The size from an implementation in Rust.
    pub(crate) fn run(
        &self,
        measure: RustMeasure,
        data: &WhiskerValue,
        constraints: &MeasureConstraints,
    ) -> MeasuredSize {
        let arguments = Arguments::of(data);
        let space = MeasureSpace {
            max_width: max_width(constraints).map(f64::from),
            scale_factor: arguments.number(0),
        };
        let size = measure(&arguments, space);
        MeasuredSize::new(size.width as f32, size.height as f32)
    }

    /// The size that layout uses: what it has already decided, or the content's.
    pub(crate) fn fit(&self, size: MeasuredSize, constraints: &MeasureConstraints) -> MeasuredSize {
        assert!(
            size.is_valid(),
            "the `#[measure]` of {} returned {} × {}",
            self.name,
            size.width,
            size.height
        );
        let width = match constraints.available_space[0] {
            AvailableSpace::Definite(available) => size.width.min(available.max(0.0)),
            _ => size.width,
        };
        let [known_width, known_height] = constraints.known_dimensions;
        MeasuredSize::new(
            known_width.unwrap_or(width),
            known_height.unwrap_or(size.height),
        )
    }
}

fn max_width(constraints: &MeasureConstraints) -> Option<f32> {
    let available = match constraints.available_space[0] {
        AvailableSpace::Definite(width) => Some(width.max(0.0)),
        AvailableSpace::MinContent => Some(0.0),
        AvailableSpace::MaxContent => None,
    };
    constraints.known_dimensions[0].or(available)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEASURED: Measured = Measured {
        content: Some("content"),
        styles: &[
            ViewStyle::Color,
            ViewStyle::FontWeight,
            ViewStyle::LineHeight,
        ],
    };

    fn data(by: Measurer, content: WhiskerValue, line_height: WhiskerValue) -> WhiskerValue {
        let measure = ViewMeasure {
            name: "test:Label",
            view: TypeId::of::<()>(),
            measured: MEASURED,
            by,
        };
        let styles = [
            WhiskerValue::Int(0x80ff_0102),
            WhiskerValue::Int(700),
            line_height,
        ];
        measure.data(2.0, Some(&content), &styles)
    }

    #[test]
    fn generated_glue_gets_one_buffer() {
        let packed = |value: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = Vec::new();
            value(&mut bytes);
            WhiskerValue::Bytes(bytes)
        };
        let sent = data(
            Measurer::Native(3),
            packed(&|bytes| "é".to_owned().write(bytes)),
            packed(&|bytes| Some(1.5).write(bytes)),
        );
        let mut expected = vec![3, 0, 0, 0];
        expected.extend(2_f64.to_le_bytes());
        expected.extend([2, 0, 0, 0, 0xc3, 0xa9]);
        expected.extend(0x80ff_0102_i64.to_le_bytes());
        expected.extend(700_i32.to_le_bytes());
        expected.push(1);
        expected.extend(1.5_f64.to_le_bytes());
        assert_eq!(sent, WhiskerValue::Bytes(expected));
    }

    #[test]
    fn a_view_in_cpp_gets_names() {
        let content = WhiskerValue::String("é".into());
        assert_eq!(
            data(Measurer::Cpp, content.clone(), WhiskerValue::Null),
            WhiskerValue::map([
                ("scale-factor", WhiskerValue::Float(2.0)),
                ("content", content),
                ("color", WhiskerValue::Int(0x80ff_0102)),
                ("font-weight", WhiskerValue::Int(700)),
                ("line-height", WhiskerValue::Null),
            ])
        );
    }
}
