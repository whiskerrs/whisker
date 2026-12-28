//! The values that a View written in C++ exchanges with Rust, and the handlers it calls by name.

use std::collections::BTreeMap;

use whisker::__module::{Arguments, Collection, Field};
use whisker::WhiskerValue;

#[whisker::data]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fit {
    AspectFill,
    Center,
}

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
struct Loaded {
    pixel_width: f64,
    count: i32,
    fit: Fit,
    note: Option<String>,
}

fn loaded() -> Loaded {
    Loaded {
        pixel_width: 1.5,
        count: -2,
        fit: Fit::Center,
        note: None,
    }
}

fn text(value: &str) -> WhiskerValue {
    WhiskerValue::String(value.into())
}

#[test]
fn fields_and_cases_go_by_the_names_of_the_other_languages() {
    let value = WhiskerValue::map([
        ("pixelWidth", WhiskerValue::Float(1.5)),
        ("count", WhiskerValue::Int(-2)),
        ("fit", text("center")),
        ("note", WhiskerValue::Null),
    ]);
    assert_eq!(loaded().to_value(), value);
    assert_eq!(Loaded::from_value(&value), Some(loaded()));
    assert_eq!(Fit::AspectFill.to_value(), text("aspectFill"));
}

#[test]
fn a_missing_field_is_none_and_a_whole_number_fits_a_float() {
    let value = |fit: &str| {
        WhiskerValue::map([
            ("pixelWidth", WhiskerValue::Int(3)),
            ("count", WhiskerValue::Int(-2)),
            (fit, text("center")),
        ])
    };
    let expected = Loaded {
        pixel_width: 3.0,
        ..loaded()
    };
    assert_eq!(Loaded::from_value(&value("fit")), Some(expected));
    assert_eq!(Loaded::from_value(&value("unknown")), None);
    assert_eq!(Fit::from_value(&text("unknown")), None);
}

#[test]
fn collections_keep_their_shape() {
    let headers = BTreeMap::from([("Referer".to_owned(), Some(Fit::Center))]);
    assert_eq!(
        Collection::to_value(&headers),
        WhiskerValue::map([("Referer", text("center"))])
    );
    assert_eq!(
        Collection::to_value(&vec![1_i64, 2]),
        WhiskerValue::Array(vec![WhiskerValue::Int(1), WhiskerValue::Int(2)])
    );
}

#[test]
fn a_handler_takes_one_value_or_an_array_of_them() {
    let arguments = WhiskerValue::Array(vec![WhiskerValue::Int(1), text("a")]);
    let arguments = Arguments::of(&arguments);
    assert_eq!(arguments.named::<i64>(0), Some(1));
    assert_eq!(arguments.named::<String>(1), Some("a".into()));
    assert_eq!(arguments.named::<Option<bool>>(2), Some(None));
    assert_eq!(arguments.named::<bool>(2), None);

    let one = loaded().to_value();
    assert_eq!(Arguments::of(&one).named(0), Some(loaded()));
    assert_eq!(Arguments::of(&WhiskerValue::Null).named::<i64>(0), None);
}
