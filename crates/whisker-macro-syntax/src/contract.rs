//! Model of the annotated items of a module contract (`docs/module-contract.md`).
//!
//! The macros and the glue generator parse the same source through this
//! module, so both derive the same names, method numbers and check value.

use std::collections::BTreeMap;

use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::spanned::Spanned;
use syn::{
    Error, Fields, FnArg, GenericArgument, Ident, ImplItem, Item, ItemEnum, ItemImpl, ItemStruct,
    ItemTrait, Pat, PathArguments, Result, ReturnType, Signature, TraitItem,
};

/// Changes whenever generated glue stops matching the Rust side it was written for.
pub const GLUE_VERSION: u32 = 9;

/// The boundary passes the object, the arguments and the number of an `async` call in one fixed
/// array of 16.
const MAX_ARGUMENTS: usize = 14;

const RESERVED: [&str; 4] = ["close", "shared", "end", "from_host"];

/// `new` and `props_applied` are what a Host class has besides the methods of a View, and
/// `bound` belongs to the reference that gives access to the others.
const RESERVED_IN_VIEWS: [&str; 5] = ["new", "props_applied", "bound", "builder", "view"];

/// What the builder of every element has. A prop or an event with such a name would hide it.
const BUILDER_FUNCTIONS: [&str; 47] = [
    "style",
    "id",
    "accessibility",
    "child",
    "element_ref",
    "build",
    "body",
    "on_tap",
    "on_tap_catch",
    "on_capture_tap",
    "on_capture_tap_catch",
    "on_longpress",
    "on_longpress_catch",
    "on_capture_longpress",
    "on_capture_longpress_catch",
    "on_click",
    "on_click_catch",
    "on_capture_click",
    "on_capture_click_catch",
    "on_wheel",
    "on_wheel_catch",
    "on_capture_wheel",
    "on_capture_wheel_catch",
    "on_touchstart",
    "on_touchstart_catch",
    "on_capture_touchstart",
    "on_capture_touchstart_catch",
    "on_touchmove",
    "on_touchmove_catch",
    "on_capture_touchmove",
    "on_capture_touchmove_catch",
    "on_touchend",
    "on_touchend_catch",
    "on_capture_touchend",
    "on_capture_touchend_catch",
    "on_touchcancel",
    "on_touchcancel_catch",
    "on_capture_touchcancel",
    "on_capture_touchcancel_catch",
    "on_animationstart",
    "on_animationend",
    "on_animationcancel",
    "on_animationiteration",
    "on_transitionstart",
    "on_transitionend",
    "on_transitioncancel",
    "children",
];

/// A type that crosses the boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Type {
    Unit,
    Bool,
    I32,
    I64,
    F32,
    F64,
    Str,
    String,
    /// `&[u8]`, only as an argument of a method.
    Bytes,
    /// `Vec<u8>`
    OwnedBytes,
    Option(Box<Type>),
    List(Box<Type>),
    /// `BTreeMap<String, T>`
    Map(Box<Type>),
    /// `whisker::css::Color`, only as a style.
    Color,
    /// `NativeSurface`, only as an argument of a handler that returns `Done`.
    Surface,
    Data(Ident),
}

/// The styles a View can receive, named as in `style:`, with the type each has.
pub const STYLES: [&str; 9] = [
    "color",
    "font_family",
    "font_size",
    "font_weight",
    "font_style",
    "line_height",
    "letter_spacing",
    "text_align",
    "direction",
];

/// The type of one of [`STYLES`], and how an author writes it.
fn style_type(name: &str) -> Option<(Type, &'static str)> {
    let data = |name: &str| Type::Data(Ident::new(name, proc_macro2::Span::call_site()));
    let optional = |ty| Type::Option(Box::new(ty));
    Some(match name {
        "color" => (Type::Color, "Color"),
        "font_family" => (optional(Type::Str), "Option<&str>"),
        "font_size" | "letter_spacing" => (Type::F64, "f64"),
        "font_weight" => (Type::I32, "i32"),
        "font_style" => (data("FontStyle"), "FontStyle"),
        "line_height" => (optional(Type::F64), "Option<f64>"),
        "text_align" => (data("TextAlign"), "TextAlign"),
        "direction" => (data("Direction"), "Direction"),
        _ => return None,
    })
}

/// The enums of `whisker::css` among the types of [`STYLES`], which no crate declares.
pub fn style_data() -> Vec<Data> {
    let data = |item| parse_enum(&item).expect("a plain enum");
    vec![
        data(syn::parse_quote!(
            enum FontStyle {
                Normal,
                Italic,
                Oblique,
            }
        )),
        data(syn::parse_quote!(
            enum TextAlign {
                Left,
                Right,
                Center,
                Start,
                End,
            }
        )),
        data(syn::parse_quote!(
            enum Direction {
                Ltr,
                Rtl,
            }
        )),
    ]
}

impl Type {
    /// Whether it is only valid during the call, or contains such a type.
    fn borrows(&self) -> bool {
        contains(self, &Self::Str) || contains(self, &Self::Bytes)
    }

    /// Whether a method returns it as bytes instead of as one plain value.
    pub fn is_packed(&self) -> bool {
        match self {
            Self::Data(_) | Self::List(_) | Self::Map(_) => true,
            Self::Option(inner) => **inner != Self::String,
            _ => false,
        }
    }
}

/// `#[whisker::data]`
#[derive(Clone, Debug)]
pub struct Data {
    pub name: Ident,
    pub kind: DataKind,
}

#[derive(Clone, Debug)]
pub enum DataKind {
    Struct(Vec<(Ident, Type)>),
    /// Cases without values. The boundary passes the position of the case.
    Enum(Vec<Ident>),
    /// An enum in which at least one case has values.
    Cases(Vec<Case>),
}

/// A case with its values. The value of `Text(String)` is named `value`.
#[derive(Clone, Debug)]
pub struct Case {
    pub name: Ident,
    pub fields: Vec<(Ident, Type)>,
    /// `Text(String)` instead of `Text { value: String }`.
    pub is_tuple: bool,
}

/// `#[whisker::methods(Type)]`
#[derive(Clone, Debug)]
pub struct Methods {
    pub object: Ident,
    pub trait_name: Ident,
    /// `None` for a View, which `build()` creates.
    pub constructor: Option<Method>,
    /// Those that take `&self`, in source order.
    pub methods: Vec<Method>,
    /// Only in the trait of a View.
    pub measure: Option<Measure>,
}

/// `#[measure]`: the function that gives the size of a View's content before the View exists.
#[derive(Clone, Debug)]
pub struct Measure {
    pub name: Ident,
    /// A prop of the builder that only this function receives.
    pub content: Option<(Ident, Type)>,
    /// The arguments with `#[prop(style)]`, whose names are those of the styles.
    pub styles: Vec<(Ident, Type)>,
}

#[derive(Clone, Debug)]
pub struct Method {
    pub name: Ident,
    pub arguments: Vec<(Ident, Type)>,
    /// The value inside `Result` when `fallible`.
    pub output: Type,
    pub fallible: bool,
    /// The module's own error type. `None` is `ModuleError`.
    pub error: Option<Ident>,
    pub is_async: bool,
    /// Only in the trait of a View.
    pub prop: Option<Prop>,
}

/// `#[prop]`
#[derive(Clone)]
pub struct Prop {
    /// The builder's function: `src` for `set_src`.
    pub name: Ident,
    /// A prop without one is required.
    pub default: Option<syn::Expr>,
    /// `#[prop(style)]`: Whisker passes the style of this name instead of the app.
    pub is_style: bool,
}

impl std::fmt::Debug for Prop {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.name.fmt(formatter)
    }
}

/// `#[whisker::view]`
#[derive(Clone)]
pub struct View {
    pub name: Ident,
    /// The `EventCallback` fields with their argument and answer.
    pub events: Vec<(Ident, syn::Type, syn::Type)>,
}

/// What is between the parentheses of `#[whisker::view(…)]`.
#[derive(Clone, Copy, Debug, Default)]
pub struct ViewArguments {
    /// `children`: the View contains elements, which Rust lays out.
    pub has_children: bool,
}

impl Parse for ViewArguments {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        if input.is_empty() {
            return Ok(Self::default());
        }
        let setting: Ident = input.parse()?;
        if setting != "children" {
            return Err(Error::new(
                setting.span(),
                format!("a View has no setting `{setting}`"),
            ));
        }
        if input.peek(syn::Token![=]) {
            return Err(input.error("a list of child types is not implemented yet"));
        }
        Ok(Self { has_children: true })
    }
}

/// `#[whisker::handlers]`
#[derive(Clone, Debug)]
pub struct Handlers {
    pub object: Ident,
    /// In source order, which is also their number.
    pub handlers: Vec<Handler>,
}

#[derive(Clone, Debug)]
pub struct Handler {
    pub name: Ident,
    /// Without `&self` the Host calls it with no object.
    pub has_self: bool,
    pub arguments: Vec<(Ident, Type)>,
    pub answer: Answer,
}

impl Handler {
    /// The name of its `NativeSurface`, which the Host passes on its own.
    pub fn surface(&self) -> Option<&Ident> {
        let mut arguments = self.arguments.iter();
        arguments.find_map(|(name, ty)| matches!(ty, Type::Surface).then_some(name))
    }

    /// The arguments that the Host packs.
    pub fn packed_arguments(&self) -> impl Iterator<Item = &(Ident, Type)> {
        let arguments = self.arguments.iter();
        arguments.filter(|(_, ty)| !matches!(ty, Type::Surface))
    }
}

/// Whether the Host waits for a handler, and what it gets.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// The Host does not wait.
    Notification,
    /// `-> Done`
    Done,
    Value(Type),
    /// `async fn`
    Future {
        value: Type,
        error: Option<Ident>,
    },
}

impl Answer {
    /// What the Host throws.
    pub fn error(&self) -> Option<&Ident> {
        match self {
            Self::Future { error, .. } => error.as_ref(),
            _ => None,
        }
    }
}

/// Host-side method numbers. Object methods start at [`FIRST_METHOD`].
pub const CREATE: u32 = 0;
pub const CLOSE: u32 = 1;
pub const CANCEL: u32 = 2;
pub const FIRST_METHOD: u32 = 3;

impl Methods {
    /// The methods with their numbers, which are also those of a View's props and operations.
    pub fn numbered(&self) -> impl Iterator<Item = (u32, &Method)> {
        (FIRST_METHOD..).zip(&self.methods)
    }

    /// The types of the styles it receives.
    pub fn style_types(&self) -> impl Iterator<Item = &Type> {
        let methods = self.methods.iter();
        methods
            .filter(|method| method.prop.as_ref().is_some_and(|prop| prop.is_style))
            .flat_map(|method| &method.arguments)
            .chain(self.measure.iter().flat_map(|measure| &measure.styles))
            .map(|(_, ty)| ty)
    }
}

pub fn parse_module(item: &ItemStruct) -> Result<Ident> {
    no_generics(&item.generics)?;
    match item.fields {
        Fields::Named(_) => Ok(item.ident.clone()),
        _ => Err(Error::new(
            item.ident.span(),
            "`#[whisker::module]` needs a struct with braces, such as `struct Player {}`",
        )),
    }
}

pub fn parse_view(item: &ItemStruct) -> Result<View> {
    no_generics(&item.generics)?;
    let Fields::Named(fields) = &item.fields else {
        return Err(Error::new(
            item.ident.span(),
            "`#[whisker::view]` needs a struct with braces, such as `struct Video {}`",
        ));
    };
    let mut events = Vec::new();
    for field in &fields.named {
        if last_segment(&field.ty).is_none_or(|segment| segment != "EventCallback") {
            continue;
        }
        let name = field.ident.clone().expect("named field");
        not_common(&name)?;
        let unit = || syn::parse_quote!(());
        let mut arguments = generic(&field.ty)
            .map(|(_, arguments)| arguments)
            .unwrap_or_default()
            .into_iter();
        let argument = arguments.next().unwrap_or_else(unit);
        let answer = arguments.next().unwrap_or_else(unit);
        events.push((name, argument, answer));
    }
    Ok(View {
        name: item.ident.clone(),
        events,
    })
}

fn not_common(name: &Ident) -> Result<()> {
    if BUILDER_FUNCTIONS.contains(&name.unraw().to_string().as_str()) {
        return Err(Error::new(
            name.span(),
            format!("every element has `{name}` already, so a prop or an event needs another name"),
        ));
    }
    Ok(())
}

pub fn parse_data(item: &Item) -> Result<Data> {
    match item {
        Item::Struct(item) => parse_struct(item),
        Item::Enum(item) => parse_enum(item),
        _ => Err(Error::new(
            item.span(),
            "`#[whisker::data]` needs a struct or an enum",
        )),
    }
}

fn parse_enum(item: &ItemEnum) -> Result<Data> {
    no_generics(&item.generics)?;
    if item.variants.is_empty() {
        return Err(Error::new(item.ident.span(), "an enum needs a case"));
    }
    let cases = item
        .variants
        .iter()
        .map(|case| parse_case(&item.ident, case))
        .collect::<Result<Vec<_>>>()?;
    let kind = if cases.iter().all(|case| case.fields.is_empty()) {
        DataKind::Enum(cases.into_iter().map(|case| case.name).collect())
    } else {
        DataKind::Cases(cases)
    };
    Ok(Data {
        name: item.ident.clone(),
        kind,
    })
}

fn parse_case(data: &Ident, case: &syn::Variant) -> Result<Case> {
    let is_tuple = matches!(case.fields, Fields::Unnamed(_));
    let fields = match &case.fields {
        Fields::Unit => Vec::new(),
        Fields::Named(_) if case.fields.is_empty() => {
            return Err(Error::new(
                case.span(),
                "a case without values has no braces",
            ));
        }
        Fields::Named(fields) => parse_fields(data, fields)?,
        Fields::Unnamed(fields) => {
            let mut types = fields.unnamed.iter();
            let (Some(field), None) = (types.next(), types.next()) else {
                return Err(Error::new(
                    case.span(),
                    "a case with several values needs names, such as `Moved { x: f64, y: f64 }`",
                ));
            };
            let ty = parse_field(data, &field.ty)?;
            vec![(Ident::new("value", field.ty.span()), ty)]
        }
    };
    if let Some((name, _)) = fields.iter().find(|(name, _)| camel_case(name) == "type") {
        return Err(Error::new(
            name.span(),
            "`type` is what tells the cases apart in TypeScript, so a value needs another name",
        ));
    }
    Ok(Case {
        name: case.ident.clone(),
        fields,
        is_tuple,
    })
}

fn parse_fields(data: &Ident, fields: &syn::FieldsNamed) -> Result<Vec<(Ident, Type)>> {
    let fields = fields.named.iter();
    fields
        .map(|field| {
            let name = field.ident.clone().expect("named field");
            Ok((name, parse_field(data, &field.ty)?))
        })
        .collect()
}

/// The type of a value inside of `data`.
fn parse_field(data: &Ident, field: &syn::Type) -> Result<Type> {
    let ty = parse_type(field)?;
    if ty.borrows() || contains(&ty, &Type::Unit) {
        return Err(Error::new(field.span(), "a field cannot have this type"));
    }
    if contains(&ty, &Type::Data(Ident::new("Self", data.span()))) {
        return Err(Error::new(
            field.span(),
            format!("write `{data}` instead of `Self`"),
        ));
    }
    let outside = match &ty {
        Type::Option(inner) => inner,
        ty => ty,
    };
    if *outside == Type::Data(data.clone()) {
        return Err(Error::new(
            field.span(),
            "data can contain itself only in a `Vec` or a `BTreeMap`",
        ));
    }
    Ok(ty)
}

fn parse_struct(item: &ItemStruct) -> Result<Data> {
    no_generics(&item.generics)?;
    let Fields::Named(fields) = &item.fields else {
        return Err(Error::new(
            item.ident.span(),
            "`#[whisker::data]` needs named fields",
        ));
    };
    Ok(Data {
        name: item.ident.clone(),
        kind: DataKind::Struct(parse_fields(&item.ident, fields)?),
    })
}

pub fn parse_methods(object: Ident, item: &ItemTrait) -> Result<Methods> {
    no_generics(&item.generics)?;
    if let Some(bound) = item.supertraits.first() {
        return Err(Error::new(bound.span(), "supertraits are not supported"));
    }
    let mut constructor = None;
    let mut methods = Vec::new();
    let mut measure = None;
    for item in &item.items {
        let TraitItem::Fn(function) = item else {
            return Err(Error::new(item.span(), "only methods are allowed here"));
        };
        if function.attrs.iter().any(is_measure) {
            if measure.is_some() {
                return Err(Error::new(
                    function.sig.ident.span(),
                    "a View has one function with `#[measure]`",
                ));
            }
            measure = Some(parse_measure(function)?);
            continue;
        }
        let method = parse_method(function)?;
        if method.name == "new" {
            constructor = Some(method);
        } else {
            methods.push(method);
        }
    }
    for method in &methods {
        if constructor.is_some() {
            if let Some(prop) = &method.prop {
                return Err(Error::new(prop.name.span(), "only a View has props"));
            }
        } else {
            in_view(method)?;
        }
    }
    if let Some(measure) = &measure {
        if constructor.is_some() {
            return Err(Error::new(
                measure.name.span(),
                "only a View has a size, so a trait with `new` has no `#[measure]`",
            ));
        }
        let mut props = methods.iter().filter_map(|method| method.prop.as_ref());
        if let Some((content, _)) = &measure.content
            && props.any(|prop| !prop.is_style && prop.name == *content)
        {
            return Err(Error::new(
                content.span(),
                format!("the View already has a prop `{content}`"),
            ));
        }
    }
    Ok(Methods {
        object,
        trait_name: item.ident.clone(),
        constructor,
        methods,
        measure,
    })
}

pub fn is_measure(attribute: &syn::Attribute) -> bool {
    attribute.path().is_ident("measure")
}

fn parse_measure(function: &syn::TraitItemFn) -> Result<Measure> {
    let signature = &function.sig;
    let name = &signature.ident;
    if let Some(body) = &function.default {
        return Err(Error::new(body.span(), "a method cannot have a body here"));
    }
    plain_signature(signature)?;
    if RESERVED_IN_VIEWS.contains(&name.unraw().to_string().as_str()) {
        return Err(Error::new(
            name.span(),
            format!("`{name}` is reserved for every View"),
        ));
    }
    if let Some(token) = &signature.asyncness {
        return Err(Error::new(
            token.span(),
            "layout waits for the size, so `#[measure]` cannot be `async`",
        ));
    }
    if let Some(attribute) = function.attrs.iter().find(|it| it.path().is_ident("prop")) {
        return Err(Error::new(attribute.span(), "`#[measure]` is not a prop"));
    }
    let is_size = matches!(&signature.output, ReturnType::Type(_, ty)
        if last_segment(ty).is_some_and(|segment| segment == "Size"));
    if !is_size {
        return Err(Error::new(
            name.span(),
            "`#[measure]` returns `whisker::event::Size`",
        ));
    }
    if let Some(FnArg::Receiver(receiver)) = signature.inputs.first() {
        return Err(Error::new(
            receiver.span(),
            "Whisker measures a View before it creates it, so `#[measure]` takes no `self`",
        ));
    }
    let mut inputs: Vec<_> = signature.inputs.iter().collect();
    let is_space = |argument: &&FnArg| {
        named_argument(argument)
            .is_ok_and(|(_, ty)| last_segment(ty).is_some_and(|name| name == "MeasureSpace"))
    };
    if inputs.pop_if(|argument| is_space(&&**argument)).is_none() {
        return Err(Error::new(
            name.span(),
            "the last argument of `#[measure]` is a `whisker::MeasureSpace`",
        ));
    }
    let mut content = None;
    let mut styles = Vec::new();
    for (index, argument) in inputs.into_iter().enumerate() {
        let FnArg::Typed(typed) = argument else {
            unreachable!("a receiver is always first");
        };
        if let Some(attribute) = typed.attrs.first() {
            let is_style = attribute.path().is_ident("prop")
                && attribute
                    .parse_args::<Ident>()
                    .is_ok_and(|setting| setting == "style");
            if !is_style {
                return Err(Error::new(
                    attribute.span(),
                    "the arguments of `#[measure]` have only `#[prop(style)]`",
                ));
            }
            let (style, _) = named_argument(argument)?;
            let style = parse_style(&style, argument)?;
            if styles.iter().any(|(name, _)| *name == style.0) {
                return Err(Error::new(argument.span(), "this style is already here"));
            }
            styles.push(style);
            continue;
        }
        if index != 0 {
            return Err(Error::new(
                argument.span(),
                "`#[measure]` takes one value from the app, which comes first. Put several into a struct with `#[whisker::data]`, and write `#[prop(style)]` before a style",
            ));
        }
        let (name, ty) = parse_argument(argument)?;
        if ty.borrows() || contains(&ty, &Type::Unit) {
            return Err(Error::new(
                argument.span(),
                "the content cannot borrow, because Whisker keeps it to compare it with the next one",
            ));
        }
        not_common(&name)?;
        content = Some((name, ty));
    }
    Ok(Measure {
        name: name.clone(),
        content,
        styles,
    })
}

/// What only the trait of a View forbids. A trait without `new` is one.
fn in_view(method: &Method) -> Result<()> {
    let name = &method.name;
    let error = |message: String| Err(Error::new(name.span(), message));
    if RESERVED_IN_VIEWS.contains(&name.unraw().to_string().as_str()) {
        return error(format!("`{name}` is reserved for every View"));
    }
    if method.is_async && method.prop.is_some() {
        return error("a prop cannot be `async`".into());
    }
    if method.fallible && !method.is_async {
        return error(
            "an operation returns nothing unless it is `async`, because it runs with the next frame. A trait for `#[whisker::module]` needs `new`"
                .into(),
        );
    }
    let is_style = method.prop.as_ref().is_some_and(|prop| prop.is_style);
    let mut types = method.arguments.iter().map(|(_, ty)| ty);
    if !is_style && types.any(|ty| matches!(ty, Type::Option(_))) {
        return error("a View cannot take an `Option` yet".into());
    }
    if method.prop.is_some() && method.arguments.len() != 1 {
        return error("a prop has one value".into());
    }
    Ok(())
}

fn parse_prop(function: &syn::TraitItemFn) -> Result<Option<Prop>> {
    let Some(attribute) = function
        .attrs
        .iter()
        .find(|attribute| attribute.path().is_ident("prop"))
    else {
        return Ok(None);
    };
    let mut default = None;
    let mut is_style = false;
    if !matches!(attribute.meta, syn::Meta::Path(_)) {
        attribute.parse_nested_meta(|meta| {
            if meta.path.is_ident("style") {
                is_style = true;
            } else if meta.path.is_ident("default") {
                default = Some(meta.value()?.parse()?);
            } else {
                return Err(meta.error("the settings of a prop are `default` and `style`"));
            }
            Ok(())
        })?;
    }
    if is_style && default.is_some() {
        return Err(Error::new(
            attribute.span(),
            "a style always has a value, so it needs no `default`",
        ));
    }
    let method = &function.sig.ident;
    let text = method.unraw().to_string();
    let Some(name) = text.strip_prefix("set_").filter(|name| !name.is_empty()) else {
        return Err(Error::new(
            method.span(),
            "the method of a prop starts with `set_`, such as `set_src` for `src`",
        ));
    };
    let mut name = syn::parse_str(name).unwrap_or_else(|_| Ident::new_raw(name, method.span()));
    name.set_span(method.span());
    not_common(&name)?;
    Ok(Some(Prop {
        name,
        default,
        is_style,
    }))
}

fn parse_method(function: &syn::TraitItemFn) -> Result<Method> {
    let signature = &function.sig;
    let name = &signature.ident;
    if let Some(body) = &function.default {
        return Err(Error::new(body.span(), "a method cannot have a body here"));
    }
    plain_signature(signature)?;
    let is_new = name == "new";
    if let (true, Some(token)) = (is_new, &signature.asyncness) {
        return Err(Error::new(token.span(), "`new` cannot be `async`"));
    }
    let mut inputs = signature.inputs.iter().peekable();
    if let Some(FnArg::Receiver(receiver)) = inputs.peek() {
        if is_new || receiver.reference.is_none() || receiver.mutability.is_some() {
            return Err(Error::new(
                receiver.span(),
                "`new` takes no `self`, and every other method takes `&self`",
            ));
        }
        inputs.next();
    } else if !is_new {
        return Err(Error::new(name.span(), "a method needs `&self`"));
    }
    let prop = parse_prop(function)?;
    if let Some(prop) = &prop
        && prop.is_style
    {
        let arguments = inputs
            .map(|argument| parse_style(&prop.name, argument))
            .collect::<Result<_>>()?;
        let Output {
            value,
            fallible,
            error,
        } = parse_output(name, &signature.output)?;
        return Ok(Method {
            name: name.clone(),
            arguments,
            output: value,
            fallible,
            error,
            is_async: signature.asyncness.is_some(),
            prop: Some(prop.clone()),
        });
    }
    let arguments = inputs
        .map(|argument| {
            let (name, ty) = parse_argument(argument)?;
            let message = match &ty {
                Type::Unit => Some("an argument cannot be `()`"),
                Type::String => Some("a text argument is a `&str`"),
                Type::Option(inner) if **inner == Type::String => {
                    Some("an optional text argument is an `Option<&str>`")
                }
                Type::OwnedBytes => Some("an argument of bytes is a `&[u8]`"),
                _ => None,
            };
            if let Some(message) = message {
                return Err(Error::new(argument.span(), message));
            }
            Ok((name, ty))
        })
        .collect::<Result<Vec<_>>>()?;
    if arguments.len() > MAX_ARGUMENTS {
        return Err(Error::new(
            name.span(),
            format!("a method takes at most {MAX_ARGUMENTS} arguments"),
        ));
    }
    let Output {
        value,
        fallible,
        error,
    } = parse_output(name, &signature.output)?;
    if signature.asyncness.is_some() && !fallible {
        return Err(Error::new(
            name.span(),
            "an `async` method must return `Result`, because the object can end while it runs",
        ));
    }
    Ok(Method {
        name: name.clone(),
        arguments,
        output: value,
        fallible,
        error,
        is_async: signature.asyncness.is_some(),
        prop,
    })
}

/// The argument that receives the style `name`.
fn parse_style(name: &Ident, argument: &FnArg) -> Result<(Ident, Type)> {
    let Some((ty, written)) = style_type(&name.unraw().to_string()) else {
        return Err(Error::new(
            name.span(),
            format!(
                "`{name}` is not a style that a View can receive. Those are `{}`",
                STYLES.join("`, `")
            ),
        ));
    };
    let (argument_name, argument) = named_argument(argument)?;
    let matches = match &ty {
        Type::Color => last_segment(argument).is_some_and(|segment| segment == "Color"),
        Type::Data(data) => last_segment(argument) == Some(data),
        ty => parse_type(argument).is_ok_and(|argument| argument == *ty),
    };
    if !matches {
        return Err(Error::new(
            argument.span(),
            format!("the style `{name}` is a `{written}`"),
        ));
    }
    Ok((argument_name, ty))
}

fn plain_signature(signature: &Signature) -> Result<()> {
    let name = &signature.ident;
    no_generics(&signature.generics)?;
    if let Some(token) = &signature.unsafety {
        return Err(Error::new(token.span(), "it cannot be `unsafe`"));
    }
    if RESERVED.contains(&name.unraw().to_string().as_str()) {
        return Err(Error::new(
            name.span(),
            format!("`{name}` is reserved for every object"),
        ));
    }
    Ok(())
}

fn parse_argument(argument: &FnArg) -> Result<(Ident, Type)> {
    let (name, ty) = named_argument(argument)?;
    Ok((name, parse_type(ty)?))
}

fn named_argument(argument: &FnArg) -> Result<(Ident, &syn::Type)> {
    let FnArg::Typed(argument) = argument else {
        unreachable!("a receiver is always first");
    };
    let Pat::Ident(pattern) = &*argument.pat else {
        return Err(Error::new(argument.pat.span(), "an argument needs a name"));
    };
    Ok((pattern.ident.clone(), &argument.ty))
}

pub fn parse_handlers(item: &ItemImpl) -> Result<Handlers> {
    no_generics(&item.generics)?;
    let object = match &item.trait_ {
        None => plain_name(&item.self_ty),
        Some(_) => None,
    };
    let object = object.ok_or_else(|| {
        Error::new(
            item.self_ty.span(),
            "`#[whisker::handlers]` needs an `impl` of the struct itself, such as `impl Player`",
        )
    })?;
    let handlers = item
        .items
        .iter()
        .map(|item| match item {
            ImplItem::Fn(function) => parse_handler(&function.sig),
            _ => Err(Error::new(item.span(), "only handlers are allowed here")),
        })
        .collect::<Result<_>>()?;
    Ok(Handlers { object, handlers })
}

fn parse_handler(signature: &Signature) -> Result<Handler> {
    plain_signature(signature)?;
    let receiver = match signature.inputs.first() {
        Some(FnArg::Receiver(receiver)) => Some(receiver),
        _ => None,
    };
    if let Some(receiver) = receiver
        && (receiver.reference.is_none() || receiver.mutability.is_some())
    {
        return Err(Error::new(receiver.span(), "a handler takes `&self`"));
    }
    let has_self = receiver.is_some();
    let answer = match &signature.asyncness {
        Some(token) if has_self => {
            return Err(Error::new(
                token.span(),
                "`async` handlers with `&self` are not implemented yet",
            ));
        }
        Some(_) => parse_future(&signature.output)?,
        None => parse_answer(&signature.output, has_self)?,
    };
    let mut has_surface = false;
    let arguments = signature
        .inputs
        .iter()
        .skip(usize::from(has_self))
        .map(|argument| {
            let (name, ty) = named_argument(argument)?;
            if !has_self && camel_case(&name) == "context" {
                return Err(Error::new(
                    name.span(),
                    "a handler without `&self` gets a `context` in Kotlin, so no argument can have this name",
                ));
            }
            if plain_name(ty).is_some_and(|name| name == "NativeSurface") {
                if !has_self {
                    return Err(Error::new(
                        argument.span(),
                        "a `NativeSurface` belongs to an object, so its handler takes `&self`",
                    ));
                }
                if answer != Answer::Done {
                    return Err(Error::new(argument.span(), SURFACE_PLACE));
                }
                if std::mem::replace(&mut has_surface, true) {
                    return Err(Error::new(
                        argument.span(),
                        "a handler takes only one `NativeSurface`",
                    ));
                }
                return Ok((name, Type::Surface));
            }
            let ty = parse_type(ty)?;
            if contains(&ty, &Type::Str) {
                return Err(Error::new(
                    argument.span(),
                    "a handler takes `String`, because it can run after the Host has continued",
                ));
            }
            if contains(&ty, &Type::Bytes) {
                return Err(Error::new(
                    argument.span(),
                    "a handler cannot borrow bytes, because it can run after the Host has continued",
                ));
            }
            if contains(&ty, &Type::Unit) {
                return Err(Error::new(argument.span(), "an argument cannot be `()`"));
            }
            Ok((name, ty))
        })
        .collect::<Result<_>>()?;
    Ok(Handler {
        name: signature.ident.clone(),
        has_self,
        arguments,
        answer,
    })
}

const SURFACE_PLACE: &str =
    "a `NativeSurface` can only be an argument of a handler that returns `Done`";

fn parse_answer(output: &ReturnType, has_self: bool) -> Result<Answer> {
    let ReturnType::Type(_, ty) = output else {
        return Ok(Answer::Notification);
    };
    let fail = |message| Err(Error::new(ty.span(), message));
    match last_segment(ty)
        .map(|segment| segment.to_string())
        .as_deref()
    {
        Some("Done") => return Ok(Answer::Done),
        Some("Option") if has_self => {
            return fail(
                "an answer cannot be an `Option`, because the Host gets `null` when the object is gone",
            );
        }
        Some("Result") => return fail("an answer that is a `Result` is not implemented yet"),
        _ => {}
    }
    let answer = parse_type(ty)?;
    if answer == Type::Unit {
        return fail("a handler that the Host waits for returns `Done`");
    }
    if answer.borrows() {
        return fail("an answer cannot be borrowed");
    }
    Ok(Answer::Value(answer))
}

/// What an `async` handler gives to the Host that awaits it.
fn parse_future(output: &ReturnType) -> Result<Answer> {
    let ReturnType::Type(_, ty) = output else {
        return Ok(Answer::Future {
            value: Type::Unit,
            error: None,
        });
    };
    if last_segment(ty).is_some_and(|name| name == "Done") {
        return Err(Error::new(
            ty.span(),
            "the Host already waits for an `async` handler, so it returns nothing instead of `Done`",
        ));
    }
    let parsed = generic(ty);
    let (value, error) = match &parsed {
        Some((name, arguments)) if name == "Result" => match &arguments[..] {
            [value, error] => match parse_type(error) {
                Ok(Type::Data(error)) if error != "ModuleError" => (value, Some(error)),
                _ => {
                    return Err(Error::new(
                        error.span(),
                        "the error of a handler is a type with `#[whisker::data]`",
                    ));
                }
            },
            _ => {
                return Err(Error::new(
                    ty.span(),
                    "a `Result` needs a value and an error",
                ));
            }
        },
        _ => (&**ty, None),
    };
    let answer = parse_type(value)?;
    if answer.borrows() {
        return Err(Error::new(value.span(), "an answer cannot be borrowed"));
    }
    Ok(Answer::Future {
        value: answer,
        error,
    })
}

/// What a method returns.
struct Output {
    value: Type,
    fallible: bool,
    error: Option<Ident>,
}

fn parse_output(name: &Ident, output: &ReturnType) -> Result<Output> {
    let is_new = name == "new";
    let missing = |span| {
        Error::new(
            span,
            if is_new {
                "`new` must return `Result<Self, ModuleError>`, because a platform may have no implementation"
            } else {
                "a method that returns a value must return `Result`, because the object can end at any time"
            },
        )
    };
    let ReturnType::Type(_, ty) = output else {
        return if is_new {
            Err(missing(name.span()))
        } else {
            Ok(Output {
                value: Type::Unit,
                fallible: false,
                error: None,
            })
        };
    };
    let parsed = generic(ty);
    let Some(("Result", [value, error])) = parsed
        .as_ref()
        .map(|(name, arguments)| (name.as_str(), &arguments[..]))
    else {
        return Err(missing(ty.span()));
    };
    let error = match last_segment(error) {
        Some(segment) if segment == "ModuleError" => None,
        _ => match parse_type(error) {
            Ok(Type::Data(error)) => Some(error),
            _ => {
                return Err(Error::new(
                    error.span(),
                    "an error is `ModuleError` or a type with `#[whisker::data]`",
                ));
            }
        },
    };
    if is_new {
        return match last_segment(value) {
            Some(segment) if segment == "Self" => Ok(Output {
                value: Type::Unit,
                fallible: true,
                error,
            }),
            _ => Err(missing(ty.span())),
        };
    }
    let value_type = parse_type(value)?;
    if contains(&value_type, &Type::Str) {
        return Err(Error::new(value.span(), "a method returns `String`"));
    }
    if contains(&value_type, &Type::Bytes) {
        return Err(Error::new(
            value.span(),
            "a method returns bytes as a `Vec<u8>`",
        ));
    }
    Ok(Output {
        value: value_type,
        fallible: true,
        error,
    })
}

fn parse_type(ty: &syn::Type) -> Result<Type> {
    match ty {
        syn::Type::Tuple(tuple) if tuple.elems.is_empty() => return Ok(Type::Unit),
        syn::Type::Reference(reference) if reference.mutability.is_none() => {
            if last_segment(&reference.elem).is_some_and(|name| name == "str") {
                return Ok(Type::Str);
            }
            if let syn::Type::Slice(slice) = &*reference.elem
                && plain_name(&slice.elem).is_some_and(|name| name == "u8")
            {
                return Ok(Type::Bytes);
            }
        }
        _ => {}
    }
    if let Some((name, arguments)) = generic(ty)
        && name == "Option"
        && let [inner] = &arguments[..]
    {
        return match parse_type(inner)? {
            Type::Bytes => Err(Error::new(
                inner.span(),
                "an `Option` cannot contain `&[u8]`; an empty slice can stand for no value",
            )),
            Type::Option(_) | Type::Unit => Err(Error::new(
                inner.span(),
                "the Host has only one empty value, so an `Option` cannot contain this type",
            )),
            inner => Ok(Type::Option(Box::new(inner))),
        };
    }
    if let Some((name, arguments)) = generic(ty)
        && name == "Vec"
        && let [item] = &arguments[..]
    {
        if plain_name(item).is_some_and(|name| name == "u8") {
            return Ok(Type::OwnedBytes);
        }
        let parsed = parse_type(item)?;
        if parsed.borrows() || contains(&parsed, &Type::Unit) {
            return Err(Error::new(item.span(), "a `Vec` cannot contain this type"));
        }
        return Ok(Type::List(Box::new(parsed)));
    }
    if let Some((name, arguments)) = generic(ty)
        && name == "BTreeMap"
        && let [key, value] = &arguments[..]
    {
        if plain_name(key).is_none_or(|name| name != "String") {
            return Err(Error::new(
                key.span(),
                "the key of a `BTreeMap` is a `String`",
            ));
        }
        let parsed = parse_type(value)?;
        if parsed.borrows() || contains(&parsed, &Type::Unit) {
            return Err(Error::new(
                value.span(),
                "a `BTreeMap` cannot contain this type",
            ));
        }
        return Ok(Type::Map(Box::new(parsed)));
    }
    let Some(name) = plain_name(ty) else {
        return Err(Error::new(
            ty.span(),
            "this type cannot cross the boundary, or is not implemented yet",
        ));
    };
    match name.to_string().as_str() {
        "bool" => Ok(Type::Bool),
        "i32" => Ok(Type::I32),
        "i64" => Ok(Type::I64),
        "f32" => Ok(Type::F32),
        "f64" => Ok(Type::F64),
        "String" => Ok(Type::String),
        "u8" | "u16" | "u32" | "u64" | "u128" | "usize" => Err(Error::new(
            ty.span(),
            "a contract has no unsigned integers. Use `i64`",
        )),
        "i8" | "i16" | "i128" | "isize" => Err(Error::new(
            ty.span(),
            "a contract has only `i32` and `i64` as integers",
        )),
        "char" => Err(Error::new(ty.span(), "a character is a `String`")),
        "NativeSurface" => Err(Error::new(ty.span(), SURFACE_PLACE)),
        _ => Ok(Type::Data(name)),
    }
}

fn contains(ty: &Type, wanted: &Type) -> bool {
    let inner = match ty {
        Type::Option(inner) | Type::List(inner) | Type::Map(inner) => inner,
        _ => return ty == wanted,
    };
    contains(inner, wanted)
}

fn no_generics(generics: &syn::Generics) -> Result<()> {
    if generics.params.is_empty() && generics.where_clause.is_none() {
        return Ok(());
    }
    Err(Error::new(
        generics.span(),
        "a module contract cannot be generic",
    ))
}

fn plain_name(ty: &syn::Type) -> Option<Ident> {
    match ty {
        syn::Type::Path(path) if path.qself.is_none() => path.path.get_ident().cloned(),
        _ => None,
    }
}

fn last_segment(ty: &syn::Type) -> Option<&Ident> {
    match ty {
        syn::Type::Path(path) => path.path.segments.last().map(|segment| &segment.ident),
        _ => None,
    }
}

fn generic(ty: &syn::Type) -> Option<(String, Vec<syn::Type>)> {
    let syn::Type::Path(path) = ty else {
        return None;
    };
    let segment = path.path.segments.last()?;
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    let arguments = arguments
        .args
        .iter()
        .map(|argument| match argument {
            GenericArgument::Type(ty) => Some(ty.clone()),
            _ => None,
        })
        .collect::<Option<_>>()?;
    Some((segment.ident.to_string(), arguments))
}

/// The Rust module that a platform of a module crate names, and the Cargo feature it needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RustModule {
    pub module: String,
    pub feature: Option<String>,
}

/// Platforms whose implementation is a Rust module of the crate itself, read from
/// `[package.metadata.whisker.module.platforms]` of its `Cargo.toml`.
///
/// It understands the two forms `linux = { module = "…" }` and
/// `[….platforms.linux]`, which is what Cargo writes into a published package.
/// The CLI compares the result with a real TOML parser.
pub fn rust_modules(cargo_toml: &str) -> BTreeMap<String, RustModule> {
    let mut modules = BTreeMap::<String, RustModule>::new();
    for_each_platform_entry(cargo_toml, |platform, key, value| {
        let module = modules.entry(platform.to_owned()).or_default();
        match key {
            "module" => module.module = value.to_owned(),
            "feature" => module.feature = Some(value.to_owned()),
            _ => {}
        }
    });
    modules.retain(|_, module| !module.module.is_empty());
    modules
}

/// `set_excluded_from_backup` → `setExcludedFromBackup`
pub fn camel_case(name: &Ident) -> String {
    let name = name.unraw().to_string();
    let mut out = String::with_capacity(name.len());
    let mut upper = false;
    for character in name.chars() {
        if character == '_' && !out.is_empty() {
            upper = true;
        } else if upper {
            out.extend(character.to_uppercase());
            upper = false;
        } else {
            out.push(character);
        }
    }
    out
}

/// `font_size` → `FontSize`
pub fn pascal_case(name: &Ident) -> String {
    let name = camel_case(name);
    name[..1].to_uppercase() + &name[1..]
}

/// `Light` → `light`
pub fn case_name(name: &Ident) -> String {
    let name = name.unraw().to_string();
    let mut characters = name.chars();
    characters
        .next()
        .into_iter()
        .flat_map(char::to_lowercase)
        .chain(characters)
        .collect()
}

/// Whether `windows = { sources = "…" }` names C++ sources, read as [`rust_modules`] does.
pub fn has_windows_sources(cargo_toml: &str) -> bool {
    let mut found = false;
    for_each_platform_entry(cargo_toml, |platform, key, _| {
        found |= (platform, key) == ("windows", "sources");
    });
    found
}

/// Calls `add` with the platform, the key, and the string of each entry.
fn for_each_platform_entry(cargo_toml: &str, mut add: impl FnMut(&str, &str, &str)) {
    const TABLE: &str = "package.metadata.whisker.module.platforms";
    let mut add = |platform: &str, entry: &str| {
        if let Some((key, value)) = entry.split_once('=')
            && let Some(value) = value.trim().strip_prefix('"')
        {
            let value = value.split('"').next().unwrap_or_default();
            add(platform.trim(), key.trim(), value);
        }
    };
    let mut table = String::new();
    for line in cargo_toml.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[') {
            table = header.split(']').next().unwrap_or_default().trim().into();
        } else if table == TABLE {
            let Some((platform, value)) = line.split_once('=') else {
                continue;
            };
            let entries = value.trim().strip_prefix('{').unwrap_or_default();
            let entries = entries.split('}').next().unwrap_or_default();
            entries.split(',').for_each(|entry| add(platform, entry));
        } else if let Some(platform) = table
            .strip_prefix(TABLE)
            .and_then(|rest| rest.strip_prefix('.'))
        {
            add(platform, line);
        }
    }
}

/// What the check value of an item is computed from, in order.
///
/// The compiler evaluates types through trait constants and the generator
/// through the parsed source, so an alias or a shadowed name gives two values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Text(String),
    Type(Type),
}

impl Data {
    pub fn parts(&self) -> Vec<Part> {
        let name = self.name.unraw();
        match &self.kind {
            DataKind::Struct(fields) => {
                let mut parts = vec![Part::Text(format!("data {name}"))];
                for (name, ty) in fields {
                    parts.push(Part::Text(name.unraw().to_string()));
                    parts.push(Part::Type(ty.clone()));
                }
                parts
            }
            DataKind::Enum(cases) => std::iter::once(format!("enum {name}"))
                .chain(cases.iter().map(|case| case.unraw().to_string()))
                .map(Part::Text)
                .collect(),
            DataKind::Cases(cases) => {
                let mut parts = vec![Part::Text(format!("cases {name}"))];
                for case in cases {
                    parts.push(Part::Text(format!("case {}", case.name.unraw())));
                    for (name, ty) in &case.fields {
                        parts.push(Part::Text(name.unraw().to_string()));
                        parts.push(Part::Type(ty.clone()));
                    }
                }
                parts
            }
        }
    }
}

impl Methods {
    pub fn parts(&self) -> Vec<Part> {
        let mut parts = vec![Part::Text(format!(
            "glue {GLUE_VERSION} object {}",
            self.object.unraw()
        ))];
        for method in self.constructor.iter().chain(&self.methods) {
            if let Some(prop) = &method.prop
                && prop.is_style
            {
                // The name decides the type, which the compiler checks.
                parts.push(Part::Text(format!("style {}", prop.name.unraw())));
                continue;
            }
            let kind = match (&method.prop, method.is_async) {
                (Some(_), _) => "prop",
                (None, true) => "async fn",
                (None, false) => "fn",
            };
            parts.push(Part::Text(format!("{kind} {}", method.name.unraw())));
            for (name, ty) in &method.arguments {
                parts.push(Part::Text(name.unraw().to_string()));
                parts.push(Part::Type(ty.clone()));
            }
            parts.push(Part::Text(
                if method.fallible { "result" } else { "value" }.into(),
            ));
            parts.push(Part::Type(method.output.clone()));
            if let Some(error) = &method.error {
                parts.push(Part::Type(Type::Data(error.clone())));
            }
        }
        if let Some(measure) = &self.measure {
            parts.push(Part::Text(format!("measure {}", measure.name.unraw())));
            if let Some((name, ty)) = &measure.content {
                parts.push(Part::Text(name.unraw().to_string()));
                parts.push(Part::Type(ty.clone()));
            }
            for (name, _) in &measure.styles {
                parts.push(Part::Text(format!("style {}", name.unraw())));
            }
        }
        parts
    }
}

impl Handlers {
    pub fn parts(&self) -> Vec<Part> {
        let mut parts = Vec::new();
        for handler in &self.handlers {
            let kind = if handler.has_self {
                "handler"
            } else {
                "handler without self"
            };
            parts.push(Part::Text(format!("{kind} {}", handler.name.unraw())));
            for (name, ty) in &handler.arguments {
                parts.push(Part::Text(name.unraw().to_string()));
                parts.push(Part::Type(ty.clone()));
            }
            match &handler.answer {
                Answer::Notification => {}
                Answer::Done => parts.push(Part::Text("done".into())),
                Answer::Value(ty) => {
                    parts.push(Part::Text("answer".into()));
                    parts.push(Part::Type(ty.clone()));
                }
                Answer::Future { value, error } => {
                    parts.push(Part::Text("async".into()));
                    parts.push(Part::Type(value.clone()));
                    if let Some(error) = error {
                        parts.push(Part::Text("error".into()));
                        parts.push(Part::Type(Type::Data(error.clone())));
                    }
                }
            }
        }
        parts
    }
}

/// The check value of an object, which `whisker::__module::object_check` computes in the compiler.
pub fn object_check(
    methods: &Methods,
    handlers: Option<&Handlers>,
    data: &BTreeMap<String, Data>,
) -> std::result::Result<u64, String> {
    let check = check_value(&methods.parts(), data)?;
    handlers.map_or(Ok(check), |handlers| {
        Ok(hash_number(check, check_value(&handlers.parts(), data)?))
    })
}

/// The check value the generator computes. `whisker::__module` has the same functions as `const fn`.
pub fn check_value(
    parts: &[Part],
    data: &BTreeMap<String, Data>,
) -> std::result::Result<u64, String> {
    check_inside(parts, data, &mut Vec::new())
}

/// `outer` has the names of the data around `parts`.
fn check_inside(
    parts: &[Part],
    data: &BTreeMap<String, Data>,
    outer: &mut Vec<String>,
) -> std::result::Result<u64, String> {
    parts.iter().try_fold(HASH_START, |hash, part| match part {
        Part::Text(text) => Ok(hash_text(hash, text)),
        Part::Type(ty) => Ok(hash_number(hash, type_value(ty, data, outer)?)),
    })
}

fn type_value(
    ty: &Type,
    data: &BTreeMap<String, Data>,
    outer: &mut Vec<String>,
) -> std::result::Result<u64, String> {
    Ok(match ty {
        Type::Unit => hash_text(HASH_START, "()"),
        Type::Bool => hash_text(HASH_START, "bool"),
        Type::I32 => hash_text(HASH_START, "i32"),
        Type::I64 => hash_text(HASH_START, "i64"),
        Type::F32 => hash_text(HASH_START, "f32"),
        Type::F64 => hash_text(HASH_START, "f64"),
        Type::Str => hash_text(HASH_START, "str"),
        Type::String => hash_text(HASH_START, "String"),
        Type::Bytes => hash_text(HASH_START, "bytes"),
        Type::OwnedBytes => hash_text(HASH_START, "Vec<u8>"),
        Type::Surface => hash_text(HASH_START, "NativeSurface"),
        Type::Color => unreachable!("only a style has it, which has no part"),
        Type::Option(inner) => hash_number(
            hash_text(HASH_START, "Option"),
            type_value(inner, data, outer)?,
        ),
        Type::List(inner) => hash_number(
            hash_text(HASH_START, "Vec"),
            type_value(inner, data, outer)?,
        ),
        Type::Map(inner) => hash_number(
            hash_text(HASH_START, "BTreeMap"),
            type_value(inner, data, outer)?,
        ),
        Type::Data(name) if outer.last().is_some_and(|outer| name.unraw() == *outer) => {
            hash_text(HASH_START, ITSELF)
        }
        Type::Data(name) => {
            let name = name.unraw().to_string();
            let found = data
                .get(&name)
                .ok_or_else(|| format!("`{name}` has no `#[whisker::data]` in this crate"))?;
            if outer.contains(&name) {
                return Err(format!(
                    "`{name}` contains itself through other data. Data can only contain itself directly"
                ));
            }
            outer.push(name);
            let check = check_inside(&found.parts(), data, outer)?;
            outer.pop();
            check
        }
    })
}

/// Stands for data inside of itself in a check value.
pub const ITSELF: &str = "itself";

const HASH_START: u64 = 0xcbf2_9ce4_8422_2325;

fn hash_bytes(hash: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(hash, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn hash_text(hash: u64, text: &str) -> u64 {
    hash_number(hash_bytes(hash, text.as_bytes()), text.len() as u64)
}

fn hash_number(hash: u64, number: u64) -> u64 {
    hash_bytes(hash, &number.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn methods(source: &str) -> Result<Methods> {
        parse_methods(
            syn::parse_str("Player").unwrap(),
            &syn::parse_str(source).unwrap(),
        )
    }

    fn message(source: &str) -> String {
        methods(source).unwrap_err().to_string()
    }

    #[test]
    fn numbers_methods_after_new_in_source_order() {
        let methods = methods(
            "trait S { fn stop(&self); fn new(url: &str) -> Result<Self, ModuleError>;
             fn title(&self) -> Result<Option<String>, whisker::ModuleError>;
             fn at(&self) -> Result<Option<f64>, ModuleError>; }",
        )
        .unwrap();
        let new = methods.constructor.as_ref().unwrap();
        assert_eq!(new.arguments[0].1, Type::Str);
        assert!(!methods.methods[1].output.is_packed());
        assert!(methods.methods[2].output.is_packed());
        let numbered: Vec<_> = methods
            .numbered()
            .map(|(number, method)| (number, method.name.to_string(), method.fallible))
            .collect();
        assert_eq!(
            numbered,
            [
                (3, "stop".into(), false),
                (4, "title".into(), true),
                (5, "at".into(), true)
            ]
        );
    }

    #[test]
    fn a_measurement_has_no_number_and_is_a_part_of_the_check() {
        let view = methods(
            "trait S { #[prop(style)] fn set_color(&self, color: Color);
             #[measure] fn measure(content: Content, #[prop(style)] font_size: f64,
                space: whisker::MeasureSpace) -> whisker::event::Size;
             fn focus(&self); }",
        )
        .unwrap();
        let numbered: Vec<_> = view.numbered().map(|(_, it)| it.name.to_string()).collect();
        assert_eq!(numbered, ["set_color", "focus"]);
        let measure = view.measure.as_ref().unwrap();
        assert_eq!(measure.content.as_ref().unwrap().0, "content");
        assert_eq!(measure.styles[0].1, Type::F64);
        assert!(
            view.parts()
                .ends_with(&[Part::Text("style font_size".into())])
        );
    }

    #[test]
    fn rejects_what_a_measurement_cannot_have() {
        let space = "space: MeasureSpace) -> Size;";
        for (source, expected) in [
            (format!("fn measure(&self, {space}"), "takes no `self`"),
            (format!("async fn measure({space}"), "cannot be `async`"),
            ("fn measure() -> Size;".into(), "the last argument"),
            ("fn measure(space: MeasureSpace);".into(), "returns"),
            (format!("fn measure(text: &str, {space}"), "cannot borrow"),
            (
                format!("fn measure(text: String, font_size: f64, {space}"),
                "takes one value from the app",
            ),
            (
                format!("fn measure(#[prop(style)] size: f64, {space}"),
                "is not a style",
            ),
            (
                format!("fn measure(#[prop(style)] font_size: i32, {space}"),
                "is a `f64`",
            ),
            (
                format!("fn measure(#[prop] text: String, {space}"),
                "have only `#[prop(style)]`",
            ),
            (format!("fn measure(on_tap: String, {space}"), "already"),
            (
                format!("fn measure(text: String, {space} #[prop] fn set_text(&self, text: &str);"),
                "already has a prop `text`",
            ),
            (
                format!("fn measure({space} #[measure] fn other({space}"),
                "one function",
            ),
            (
                format!("fn measure({space} fn new() -> Result<Self, ModuleError>;"),
                "only a View has a size",
            ),
        ] {
            let message = message(&format!("trait S {{ #[measure] {source} }}"));
            assert!(message.contains(expected), "{source}: {message}");
        }
    }

    #[test]
    fn rejects_what_the_contract_forbids() {
        let new = "fn new() -> Result<Self, ModuleError>;";
        for (source, expected) in [
            ("fn new();".to_owned(), "`new` must return `Result"),
            (
                format!("{new} fn on(&self) -> bool;"),
                "must return `Result`",
            ),
            (format!("{new} fn close(&self);"), "reserved"),
            (format!("{new} fn all();"), "needs `&self`"),
            (format!("{new} fn set(&self, to: u32);"), "Use `i64`"),
            (
                format!("{new} fn title(&self) -> Result<Option<&str>, ModuleError>;"),
                "returns `String`",
            ),
            (
                format!("{new} fn title(&self) -> Result<Option<Option<bool>>, ModuleError>;"),
                "only one empty value",
            ),
            (
                format!("{new} fn set<T>(&self, to: T);"),
                "cannot be generic",
            ),
            (format!("{new} fn set(&self, to: Vec<u8>);"), "is a `&[u8]`"),
            (
                format!("{new} fn set(&self, to: Vec<&str>);"),
                "cannot contain this type",
            ),
            (format!("{new} fn set(&self, to: String);"), "is a `&str`"),
            (
                format!("{new} fn set(&self, to: Option<String>);"),
                "is an `Option<&str>`",
            ),
            (
                format!("{new} fn set(&self) -> Result<(), String>;"),
                "an error is `ModuleError` or",
            ),
            (
                format!("{new} fn set(&self, to: BTreeMap<i32, bool>);"),
                "is a `String`",
            ),
            (
                format!("{new} fn set(&self, to: BTreeMap<String, &str>);"),
                "cannot contain this type",
            ),
            (
                format!("{new} fn read(&self) -> Result<&[u8], ModuleError>;"),
                "as a `Vec<u8>`",
            ),
            (
                format!("{new} fn read(&self) -> Result<Option<&[u8]>, ModuleError>;"),
                "an empty slice",
            ),
            (
                format!("{new} fn set(&self, to: Vec<&[u8]>);"),
                "cannot contain this type",
            ),
            (
                format!("{new} async fn load(&self);"),
                "must return `Result`",
            ),
            (
                "async fn new() -> Result<Self, ModuleError>;".into(),
                "cannot be `async`",
            ),
        ] {
            let message = message(&format!("trait S {{ {source} }}"));
            assert!(message.contains(expected), "{source}: {message}");
        }
    }

    #[test]
    fn an_enum_has_values_when_one_of_its_cases_has() {
        let parse = |source: &str| parse_data(&syn::parse_str(source).unwrap());
        let kind = |source: &str| parse(source).unwrap().kind;
        assert!(matches!(kind("enum A { B, C }"), DataKind::Enum(cases) if cases.len() == 2));
        let DataKind::Cases(cases) = kind("enum A { B, C(i64), D { x: Vec<Vec<f64>> } }") else {
            panic!("it has values");
        };
        assert!(cases[0].fields.is_empty());
        assert_eq!(cases[1].fields[0].0, "value");
        assert_eq!((cases[1].is_tuple, cases[2].is_tuple), (true, false));
        for (source, expected) in [
            ("enum A { B(i64, i64) }", "needs names"),
            ("enum A { B {} }", "has no braces"),
            ("enum A { B { r#type: i64 } }", "another name"),
            ("enum A { B(&str) }", "cannot have this type"),
            ("enum A { B(A) }", "only in a `Vec`"),
            ("struct A { b: Option<A> }", "only in a `Vec`"),
            ("struct A { b: Vec<Self> }", "write `A`"),
        ] {
            let message = parse(source).unwrap_err().to_string();
            assert!(message.contains(expected), "{source}: {message}");
        }
        assert!(parse("enum A { B(Vec<A>), C(BTreeMap<String, Option<A>>) }").is_ok());
    }

    #[test]
    fn data_that_contains_itself_through_other_data_is_an_error() {
        let data = ["struct A { b: Vec<B> }", "enum B { C(A) }"].map(|source| {
            let data = parse_data(&syn::parse_str(source).unwrap()).unwrap();
            (data.name.to_string(), data)
        });
        let parts = data[0].1.parts();
        let message = check_value(&parts, &data.into()).unwrap_err();
        assert!(message.contains("through other data"), "{message}");
    }

    #[test]
    fn a_trait_without_new_belongs_to_a_view() {
        let methods = methods(
            "trait S { #[prop] fn set_src(&self, src: &str); fn play(&self);
             #[prop(default = Fit::Cover)] fn set_fit(&self, fit: Fit);
             #[prop(default = 1)] fn set_type(&self, kind: i32); }",
        )
        .unwrap();
        assert!(methods.constructor.is_none());
        let props: Vec<_> = methods
            .numbered()
            .filter_map(|(number, method)| {
                let prop = method.prop.as_ref()?;
                Some((number, prop.name.to_string(), prop.default.is_some()))
            })
            .collect();
        assert_eq!(
            props,
            [
                (3, "src".into(), false),
                (5, "fit".into(), true),
                (6, "r#type".into(), true)
            ]
        );
        for (source, expected) in [
            ("#[prop] fn src(&self, src: &str);", "starts with `set_`"),
            ("#[prop] fn set_src(&self);", "one value"),
            (
                "#[prop] fn set_style(&self, to: &str);",
                "every element has",
            ),
            (
                "#[prop(optional)] fn set_a(&self, a: i32);",
                "are `default`",
            ),
            (
                "#[prop(style)] fn set_width(&self, to: f64);",
                "Those are `color`, `font_family`",
            ),
            (
                "#[prop(style)] fn set_color(&self, to: &str);",
                "the style `color` is a `Color`",
            ),
            (
                "#[prop(style)] fn set_line_height(&self, to: f64);",
                "is a `Option<f64>`",
            ),
            (
                "#[prop(style, default = 1.0)] fn set_font_size(&self, to: f64);",
                "always has a value",
            ),
            ("#[prop(style)] fn set_font_size(&self);", "one value"),
            (
                "#[prop] fn set_a(&self, a: Option<i32>);",
                "cannot take an `Option`",
            ),
            ("fn bound(&self);", "reserved for every View"),
            (
                "fn at(&self) -> Result<f64, ModuleError>;",
                "returns nothing",
            ),
            ("async fn at(&self);", "must return `Result`"),
            (
                "#[prop] async fn set_a(&self, a: i32) -> Result<(), ModuleError>;",
                "cannot be `async`",
            ),
            (
                "fn new() -> Result<Self, ModuleError>; #[prop] fn set_a(&self, a: i32);",
                "only a View has props",
            ),
        ] {
            let message = message(&format!("trait S {{ {source} }}"));
            assert!(message.contains(expected), "{source}: {message}");
        }
    }

    #[test]
    fn a_style_has_the_type_of_its_name() {
        let types = [
            ("color", "whisker::css::Color"),
            ("font_family", "Option<&str>"),
            ("font_size", "f64"),
            ("font_weight", "i32"),
            ("font_style", "FontStyle"),
            ("line_height", "Option<f64>"),
            ("letter_spacing", "f64"),
            ("text_align", "TextAlign"),
            ("direction", "css::Direction"),
        ];
        assert_eq!(types.map(|(name, _)| name), STYLES);
        for (name, ty) in types {
            let source = format!("trait S {{ #[prop(style)] fn set_{name}(&self, to: {ty}); }}");
            let methods = methods(&source).unwrap();
            let method = &methods.methods[0];
            assert!(method.prop.as_ref().unwrap().is_style);
            if let Type::Data(name) = &method.arguments[0].1 {
                assert!(style_data().iter().any(|data| data.name == *name));
            }
        }
        let value =
            |source: &str| object_check(&methods(source).unwrap(), None, &BTreeMap::new()).unwrap();
        assert_ne!(
            value("trait S { #[prop(style)] fn set_font_size(&self, to: f64); }"),
            value("trait S { #[prop(default = 1.0)] fn set_font_size(&self, to: f64); }")
        );
    }

    #[test]
    fn a_view_lists_its_events() {
        let parse = |source: &str| parse_view(&syn::parse_str(source).unwrap());
        let view = parse(
            "struct Video { on_ended: EventCallback<f64>, on_load: whisker::EventCallback,
             on_navigate: EventCallback<String, bool>, pub position: RwSignal<f64> }",
        )
        .unwrap();
        let events: Vec<_> = view
            .events
            .iter()
            .map(|(name, argument, answer)| {
                let name_of = |ty| plain_name(ty).map(|name| name.to_string());
                (name.to_string(), name_of(argument), name_of(answer))
            })
            .collect();
        assert_eq!(
            events,
            [
                ("on_ended".into(), Some("f64".into()), None),
                ("on_load".into(), None, None),
                (
                    "on_navigate".into(),
                    Some("String".into()),
                    Some("bool".into())
                )
            ]
        );
        let error = parse("struct Video { on_tap: EventCallback }").err();
        let message = error.unwrap().to_string();
        assert!(message.contains("every element has"), "{message}");
    }

    #[test]
    fn a_handler_tells_an_object_something() {
        let parse = |source: &str| parse_handlers(&syn::parse_str(source).unwrap());
        let handlers =
            parse("impl Player { fn on_time(&self, at: f64, title: Option<String>) { at; } }")
                .unwrap();
        assert_eq!(handlers.object, "Player");
        assert_eq!(handlers.handlers[0].arguments[0].1, Type::F64);
        let value = |source: &str| {
            let methods = methods("trait S { fn new() -> Result<Self, ModuleError>; }").unwrap();
            object_check(&methods, parse(source).ok().as_ref(), &BTreeMap::new()).unwrap()
        };
        assert_eq!(
            value("impl P { fn on(&self) {} }"),
            value("impl P { pub fn on(&self) { 1; } }")
        );
        assert_ne!(
            value("impl P { fn on(&self) {} }"),
            value("impl P { fn off(&self) {} }")
        );
        assert_ne!(value("impl P {}"), value("impl Display for P {}"));
        for (source, expected) in [
            ("impl Drop for P {}", "`impl` of the struct itself"),
            ("impl P { const A: i32 = 1; }", "only handlers"),
            ("impl P { fn close(&self) {} }", "reserved"),
            ("impl P { fn on(&mut self) {} }", "takes `&self`"),
            ("impl P { fn on(self) {} }", "takes `&self`"),
            ("impl P { fn on(&self, a: &str) {} }", "takes `String`"),
            (
                "impl P { fn on(&self, a: Option<&str>) {} }",
                "takes `String`",
            ),
            (
                "impl P { fn on(&self, a: &[u8]) {} }",
                "cannot borrow bytes",
            ),
            ("impl P { fn on(&self, a: ()) {} }", "cannot be `()`"),
            ("impl P { fn on(&self) -> () {} }", "returns `Done`"),
            ("impl P { fn on(&self) -> &str {} }", "cannot be borrowed"),
            ("impl P { fn on(&self) -> Option<bool> {} }", "gets `null`"),
            (
                "impl P { fn on(&self) -> Result<bool, E> {} }",
                "not implemented yet",
            ),
            ("impl P { async fn on(&self) {} }", "not implemented yet"),
            (
                "impl P { fn on() -> Result<bool, E> {} }",
                "not implemented yet",
            ),
            ("impl P { fn on(context: i32) {} }", "`context` in Kotlin"),
            ("impl P { fn on(a: &str) {} }", "takes `String`"),
            (
                "impl P { fn on(a: NativeSurface) -> Done {} }",
                "takes `&self`",
            ),
            ("impl P { async fn on() -> Done {} }", "returns nothing"),
            ("impl P { async fn on() -> &str {} }", "cannot be borrowed"),
            (
                "impl P { async fn on() -> Result<(), ModuleError> {} }",
                "`#[whisker::data]`",
            ),
            (
                "impl P { fn on(&self, a: NativeSurface) {} }",
                "returns `Done`",
            ),
            (
                "impl P { fn on(&self, a: NativeSurface) -> bool {} }",
                "returns `Done`",
            ),
            (
                "impl P { fn on(&self, a: Option<NativeSurface>) -> Done {} }",
                "returns `Done`",
            ),
            (
                "impl P { fn on(&self, a: NativeSurface, b: NativeSurface) -> Done {} }",
                "only one",
            ),
        ] {
            let message = parse(source).unwrap_err().to_string();
            assert!(message.contains(expected), "{source}: {message}");
        }
    }

    #[test]
    fn a_surface_does_not_go_with_the_packed_arguments() {
        let source = "impl P { fn on(&self, a: i32, b: NativeSurface, c: f32) -> Done {} }";
        let handlers = parse_handlers(&syn::parse_str(source).unwrap()).unwrap();
        let handler = &handlers.handlers[0];
        assert_eq!(handler.surface().unwrap(), "b");
        let packed: Vec<_> = handler
            .packed_arguments()
            .map(|(name, _)| name.to_string())
            .collect();
        assert_eq!(packed, ["a", "c"]);
    }

    #[test]
    fn the_answer_of_a_handler_belongs_to_the_contract() {
        let handlers = |output: &str| {
            let source = format!("impl P {{ fn on(&self) {output} {{}} }}");
            parse_handlers(&syn::parse_str(&source).unwrap()).unwrap()
        };
        let answer = |output| handlers(output).handlers.remove(0).answer;
        assert_eq!(answer(""), Answer::Notification);
        assert_eq!(answer("-> Done"), Answer::Done);
        assert_eq!(answer("-> whisker::Done"), Answer::Done);
        assert_eq!(answer("-> bool"), Answer::Value(Type::Bool));
        let values = ["", "-> Done", "-> bool", "-> i32"]
            .map(|output| check_value(&handlers(output).parts(), &BTreeMap::new()).unwrap());
        let different: std::collections::BTreeSet<_> = values.into_iter().collect();
        assert_eq!(different.len(), values.len());
    }

    #[test]
    fn a_handler_without_self_can_be_awaited() {
        let handler = |source: &str| {
            let source = format!("impl P {{ {source} {{}} }}");
            let handlers = parse_handlers(&syn::parse_str(&source).unwrap()).unwrap();
            let check = check_value(&handlers.parts(), &BTreeMap::new());
            (handlers.handlers[0].clone(), check)
        };
        let (awaited, _) = handler("async fn on(a: i32) -> Result<String, E>");
        assert!(!awaited.has_self);
        assert!(matches!(
            awaited.answer,
            Answer::Future { value: Type::String, error: Some(error) } if error == "E"
        ));
        let nothing = Answer::Future {
            value: Type::Unit,
            error: None,
        };
        assert_eq!(handler("async fn on()").0.answer, nothing);
        assert_eq!(handler("async fn on() -> ()").0.answer, nothing);
        let optional = Type::Option(Box::new(Type::Bool));
        assert_eq!(
            handler("fn on() -> Option<bool>").0.answer,
            Answer::Value(optional)
        );
        let checks = [
            "fn on(&self)",
            "fn on()",
            "async fn on()",
            "async fn on() -> bool",
        ]
        .map(|source| handler(source).1.unwrap());
        let different: std::collections::BTreeSet<_> = checks.into_iter().collect();
        assert_eq!(different.len(), checks.len());
    }

    #[test]
    fn an_enum_is_its_cases_in_order() {
        let parse = |source: &str| parse_data(&syn::parse_str(source).unwrap());
        let value = |source| check_value(&parse(source).unwrap().parts(), &BTreeMap::new());
        assert_eq!(value("enum A { B, C }"), value("pub enum A { B, C, }"));
        assert_ne!(value("enum A { B, C }"), value("enum A { C, B }"));
        for (source, expected) in [
            ("enum A {}", "needs a case"),
            ("trait A {}", "needs a struct or an enum"),
        ] {
            let message = parse(source).unwrap_err().to_string();
            assert!(message.contains(expected), "{message}");
        }
    }

    #[test]
    fn reads_the_rust_modules_an_author_or_cargo_wrote() {
        let written = r#"
            [package.metadata.whisker.module.platforms]
            android = { manifest = "android/build.gradle.kts", package = "a.module" }
            linux = { module = "desktop", feature = "gtk" } # it's shared
            windows={module="desktop"}

            [dependencies]
            linux = { module = "no" }
        "#;
        let published = "[package.metadata.whisker.module.platforms.linux]\nfeature = \"gtk\"\nmodule = \"desktop\"\n
            [package.metadata.whisker.module.platforms.windows]\nmodule = \"desktop\"\n
            [package.metadata.whisker.module.platforms.web]\nmanifest = \"web/package.json\"";
        let expected = [("linux", Some("gtk")), ("windows", None)].map(|(name, feature)| {
            let module = RustModule {
                module: "desktop".into(),
                feature: feature.map(str::to_owned),
            };
            (name.to_owned(), module)
        });
        assert_eq!(rust_modules(written), expected.clone().into());
        assert_eq!(rust_modules(published), expected.into());
    }

    #[test]
    fn finds_the_cpp_sources_an_author_or_cargo_wrote() {
        let table = "[package.metadata.whisker.module.platforms";
        for (source, expected) in [
            (
                format!("{table}]\nwindows = {{ sources = \"windows\" }}"),
                true,
            ),
            (format!("{table}.windows]\nsources = \"windows\""), true),
            (
                format!("{table}]\nwindows = {{ module = \"desktop\" }}"),
                false,
            ),
            (
                format!("{table}]\nlinux = {{ sources = \"linux\" }}"),
                false,
            ),
            ("[other]\nwindows = { sources = \"windows\" }".into(), false),
        ] {
            assert_eq!(has_windows_sources(&source), expected, "{source}");
        }
    }

    #[test]
    fn check_value_follows_names_types_and_data() {
        let value = |methods_source: &str, field: &str| {
            let data =
                parse_data(&syn::parse_str(&format!("struct Info {{ {field}: String }}")).unwrap())
                    .unwrap();
            check_value(
                &methods(methods_source).unwrap().parts(),
                &[("Info".to_owned(), data)].into(),
            )
            .unwrap()
        };
        let source = "trait S { fn new() -> Result<Self, ModuleError>; fn info(&self) -> Result<Info, ModuleError>; }";
        let original = value(source, "title");
        assert_eq!(original, value(&source.replace("; }", ";\n}"), "title"));
        assert_ne!(original, value(source, "name"));
        assert_ne!(original, value(&source.replace("info", "data"), "title"));
        assert_ne!(
            original,
            value(&source.replace("fn info", "async fn info"), "title")
        );
        assert_ne!(
            original,
            value(&source.replace("<Info,", "<String,"), "title")
        );
    }
}
