//! Model of the annotated items of a module contract (`docs/module-contract.md`).
//!
//! The macros and the glue generator parse the same source through this
//! module, so both derive the same names, method numbers and check value.

use std::collections::BTreeMap;

use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{
    Error, Fields, FnArg, GenericArgument, Ident, ImplItem, Item, ItemEnum, ItemImpl, ItemStruct,
    ItemTrait, Pat, PathArguments, Result, ReturnType, Signature, TraitItem,
};

/// Changes whenever generated glue stops matching the Rust side it was written for.
pub const GLUE_VERSION: u32 = 3;

/// The boundary passes the object, the arguments and the number of an `async` call in one fixed
/// array of 16.
const MAX_ARGUMENTS: usize = 14;

const RESERVED: [&str; 4] = ["close", "shared", "end", "from_host"];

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
    Option(Box<Type>),
    Data(Ident),
}

impl Type {
    /// Whether a method returns it as bytes instead of as one plain value.
    pub fn is_packed(&self) -> bool {
        match self {
            Self::Data(_) => true,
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
}

/// `#[whisker::methods(Type)]`
#[derive(Clone, Debug)]
pub struct Methods {
    pub object: Ident,
    pub trait_name: Ident,
    /// `new` comes first and the rest keep their source order.
    pub methods: Vec<Method>,
}

#[derive(Clone, Debug)]
pub struct Method {
    pub name: Ident,
    pub arguments: Vec<(Ident, Type)>,
    /// The value inside `Result` when `fallible`.
    pub output: Type,
    pub fallible: bool,
    pub is_async: bool,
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
    pub arguments: Vec<(Ident, Type)>,
}

/// Host-side method numbers. Object methods start at [`FIRST_METHOD`].
pub const CREATE: u32 = 0;
pub const CLOSE: u32 = 1;
pub const CANCEL: u32 = 2;
pub const FIRST_METHOD: u32 = 3;

impl Methods {
    pub fn constructor(&self) -> &Method {
        &self.methods[0]
    }

    /// Methods that take `&self`, with their numbers.
    pub fn numbered(&self) -> impl Iterator<Item = (u32, &Method)> {
        (FIRST_METHOD..).zip(&self.methods[1..])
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
        .map(|case| match case.fields {
            Fields::Unit => Ok(case.ident.clone()),
            _ => Err(Error::new(
                case.span(),
                "cases with values are not implemented yet",
            )),
        })
        .collect::<Result<_>>()?;
    Ok(Data {
        name: item.ident.clone(),
        kind: DataKind::Enum(cases),
    })
}

fn parse_struct(item: &ItemStruct) -> Result<Data> {
    no_generics(&item.generics)?;
    let Fields::Named(fields) = &item.fields else {
        return Err(Error::new(
            item.ident.span(),
            "`#[whisker::data]` needs named fields",
        ));
    };
    let fields = fields
        .named
        .iter()
        .map(|field| {
            let ty = parse_type(&field.ty)?;
            if contains(&ty, &Type::Str) || contains(&ty, &Type::Unit) {
                return Err(Error::new(field.ty.span(), "a field cannot have this type"));
            }
            Ok((field.ident.clone().expect("named field"), ty))
        })
        .collect::<Result<_>>()?;
    Ok(Data {
        name: item.ident.clone(),
        kind: DataKind::Struct(fields),
    })
}

pub fn parse_methods(object: Ident, item: &ItemTrait) -> Result<Methods> {
    no_generics(&item.generics)?;
    if let Some(bound) = item.supertraits.first() {
        return Err(Error::new(bound.span(), "supertraits are not supported"));
    }
    let mut constructor = None;
    let mut methods = Vec::new();
    for item in &item.items {
        let TraitItem::Fn(function) = item else {
            return Err(Error::new(item.span(), "only methods are allowed here"));
        };
        let method = parse_method(function)?;
        if method.name == "new" {
            constructor = Some(method);
        } else {
            methods.push(method);
        }
    }
    let constructor = constructor.ok_or_else(|| {
        Error::new(
            item.ident.span(),
            "objects without `new` are not implemented yet",
        )
    })?;
    methods.insert(0, constructor);
    Ok(Methods {
        object,
        trait_name: item.ident.clone(),
        methods,
    })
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
    let arguments = inputs
        .map(|argument| {
            let (name, ty) = parse_argument(argument)?;
            if matches!(ty, Type::Unit | Type::String | Type::Option(_)) {
                return Err(Error::new(
                    argument.span(),
                    "only `bool`, numbers, `&str` and enum arguments are implemented so far",
                ));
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
    let (output, fallible) = parse_output(name, &signature.output)?;
    if signature.asyncness.is_some() && !fallible {
        return Err(Error::new(
            name.span(),
            "an `async` method must return `Result`, because the object can end while it runs",
        ));
    }
    Ok(Method {
        name: name.clone(),
        arguments,
        output,
        fallible,
        is_async: signature.asyncness.is_some(),
    })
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
    let FnArg::Typed(argument) = argument else {
        unreachable!("a receiver is always first");
    };
    let Pat::Ident(pattern) = &*argument.pat else {
        return Err(Error::new(argument.pat.span(), "an argument needs a name"));
    };
    Ok((pattern.ident.clone(), parse_type(&argument.ty)?))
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
    if let Some(token) = &signature.asyncness {
        return Err(Error::new(
            token.span(),
            "`async` handlers are not implemented yet",
        ));
    }
    if let ReturnType::Type(_, ty) = &signature.output {
        return Err(Error::new(
            ty.span(),
            "handlers that return a value are not implemented yet",
        ));
    }
    let mut inputs = signature.inputs.iter();
    match inputs.next() {
        Some(FnArg::Receiver(receiver))
            if receiver.reference.is_some() && receiver.mutability.is_none() => {}
        Some(FnArg::Receiver(receiver)) => {
            return Err(Error::new(receiver.span(), "a handler takes `&self`"));
        }
        _ => {
            return Err(Error::new(
                signature.ident.span(),
                "handlers without `&self` are not implemented yet",
            ));
        }
    }
    let arguments = inputs
        .map(|argument| {
            let (name, ty) = parse_argument(argument)?;
            if contains(&ty, &Type::Str) {
                return Err(Error::new(
                    argument.span(),
                    "a handler takes `String`, because it runs after the Host has continued",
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
        arguments,
    })
}

fn parse_output(name: &Ident, output: &ReturnType) -> Result<(Type, bool)> {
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
            Ok((Type::Unit, false))
        };
    };
    let parsed = generic(ty);
    let Some(("Result", [value, error])) = parsed
        .as_ref()
        .map(|(name, arguments)| (name.as_str(), &arguments[..]))
    else {
        return Err(missing(ty.span()));
    };
    if last_segment(error).is_none_or(|segment| segment != "ModuleError") {
        return Err(Error::new(
            error.span(),
            "only `ModuleError` is implemented as an error so far",
        ));
    }
    if is_new {
        return match last_segment(value) {
            Some(segment) if segment == "Self" => Ok((Type::Unit, true)),
            _ => Err(missing(ty.span())),
        };
    }
    let value_type = parse_type(value)?;
    if contains(&value_type, &Type::Str) {
        return Err(Error::new(value.span(), "a method returns `String`"));
    }
    Ok((value_type, true))
}

fn parse_type(ty: &syn::Type) -> Result<Type> {
    match ty {
        syn::Type::Tuple(tuple) if tuple.elems.is_empty() => return Ok(Type::Unit),
        syn::Type::Reference(reference) if reference.mutability.is_none() => {
            if last_segment(&reference.elem).is_some_and(|name| name == "str") {
                return Ok(Type::Str);
            }
        }
        _ => {}
    }
    if let Some((name, arguments)) = generic(ty)
        && name == "Option"
        && let [inner] = &arguments[..]
    {
        return match parse_type(inner)? {
            Type::Option(_) | Type::Unit => Err(Error::new(
                inner.span(),
                "the Host has only one empty value, so an `Option` cannot contain this type",
            )),
            inner => Ok(Type::Option(Box::new(inner))),
        };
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
        "char" | "WhiskerValue" => Err(Error::new(
            ty.span(),
            format!("`{name}` is not implemented yet"),
        )),
        _ => Ok(Type::Data(name)),
    }
}

fn contains(ty: &Type, wanted: &Type) -> bool {
    ty == wanted || matches!(ty, Type::Option(inner) if contains(inner, wanted))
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

/// Platforms whose implementation is a Rust module of the crate itself, read from
/// `[package.metadata.whisker.module.platforms]` of its `Cargo.toml`.
///
/// It understands the two forms `linux = { module = "…" }` and
/// `[….platforms.linux]`, which is what Cargo writes into a published package.
/// The CLI compares the result with a real TOML parser.
pub fn rust_modules(cargo_toml: &str) -> BTreeMap<String, String> {
    const TABLE: &str = "package.metadata.whisker.module.platforms";
    let mut modules = BTreeMap::new();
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
            if let Some(module) = entries.split(',').find_map(module_entry) {
                modules.insert(platform.trim().to_owned(), module);
            }
        } else if let Some(platform) = table
            .strip_prefix(TABLE)
            .and_then(|rest| rest.strip_prefix('.'))
            && let Some(module) = module_entry(line)
        {
            modules.insert(platform.to_owned(), module);
        }
    }
    modules
}

fn module_entry(entry: &str) -> Option<String> {
    let (key, value) = entry.split_once('=')?;
    let value = value.trim().strip_prefix('"')?;
    (key.trim() == "module").then(|| value.split('"').next().unwrap_or_default().to_owned())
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
        }
    }
}

impl Methods {
    pub fn parts(&self) -> Vec<Part> {
        let mut parts = vec![Part::Text(format!(
            "glue {GLUE_VERSION} object {}",
            self.object.unraw()
        ))];
        for method in &self.methods {
            parts.push(Part::Text(format!(
                "{} {}",
                if method.is_async { "async fn" } else { "fn" },
                method.name.unraw()
            )));
            for (name, ty) in &method.arguments {
                parts.push(Part::Text(name.unraw().to_string()));
                parts.push(Part::Type(ty.clone()));
            }
            parts.push(Part::Text(
                if method.fallible { "result" } else { "value" }.into(),
            ));
            parts.push(Part::Type(method.output.clone()));
        }
        parts
    }
}

impl Handlers {
    pub fn parts(&self) -> Vec<Part> {
        let mut parts = Vec::new();
        for handler in &self.handlers {
            parts.push(Part::Text(format!("handler {}", handler.name.unraw())));
            for (name, ty) in &handler.arguments {
                parts.push(Part::Text(name.unraw().to_string()));
                parts.push(Part::Type(ty.clone()));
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
    parts.iter().try_fold(HASH_START, |hash, part| match part {
        Part::Text(text) => Ok(hash_text(hash, text)),
        Part::Type(ty) => Ok(hash_number(hash, type_value(ty, data)?)),
    })
}

fn type_value(ty: &Type, data: &BTreeMap<String, Data>) -> std::result::Result<u64, String> {
    Ok(match ty {
        Type::Unit => hash_text(HASH_START, "()"),
        Type::Bool => hash_text(HASH_START, "bool"),
        Type::I32 => hash_text(HASH_START, "i32"),
        Type::I64 => hash_text(HASH_START, "i64"),
        Type::F32 => hash_text(HASH_START, "f32"),
        Type::F64 => hash_text(HASH_START, "f64"),
        Type::Str => hash_text(HASH_START, "str"),
        Type::String => hash_text(HASH_START, "String"),
        Type::Option(inner) => {
            hash_number(hash_text(HASH_START, "Option"), type_value(inner, data)?)
        }
        Type::Data(name) => {
            let name = name.unraw().to_string();
            let found = data
                .get(&name)
                .ok_or_else(|| format!("`{name}` has no `#[whisker::data]` in this crate"))?;
            check_value(&found.parts(), data)?
        }
    })
}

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
        assert_eq!(methods.constructor().arguments[0].1, Type::Str);
        assert!(!methods.methods[2].output.is_packed());
        assert!(methods.methods[3].output.is_packed());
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
            ("impl P { fn on(&self, a: ()) {} }", "cannot be `()`"),
            ("impl P { fn on(&self) -> bool {} }", "not implemented yet"),
            ("impl P { async fn on(&self) {} }", "not implemented yet"),
            ("impl P { fn on() {} }", "not implemented yet"),
        ] {
            let message = parse(source).unwrap_err().to_string();
            assert!(message.contains(expected), "{source}: {message}");
        }
    }

    #[test]
    fn an_enum_is_its_cases_in_order() {
        let parse = |source: &str| parse_data(&syn::parse_str(source).unwrap());
        let value = |source| check_value(&parse(source).unwrap().parts(), &BTreeMap::new());
        assert_eq!(value("enum A { B, C }"), value("pub enum A { B, C, }"));
        assert_ne!(value("enum A { B, C }"), value("enum A { C, B }"));
        for (source, expected) in [
            ("enum A { B(bool) }", "not implemented yet"),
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
            linux = { module = "desktop" } # it's shared
            windows={module="desktop"}

            [dependencies]
            linux = { module = "no" }
        "#;
        let published = "[package.metadata.whisker.module.platforms.linux]\nmodule = \"desktop\"\n
            [package.metadata.whisker.module.platforms.windows]\nmodule = \"desktop\"\n
            [package.metadata.whisker.module.platforms.web]\nmanifest = \"web/package.json\"";
        let expected = ["linux", "windows"].map(|name| (name.to_owned(), "desktop".to_owned()));
        assert_eq!(rust_modules(written), expected.clone().into());
        assert_eq!(rust_modules(published), expected.into());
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
