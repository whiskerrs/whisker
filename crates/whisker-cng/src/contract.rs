//! Finds the module contracts a crate declares and writes their Host code.
//!
//! The source is read before anything is compiled, so only items the reader
//! can see without expanding macros or evaluating `cfg` count.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail, ensure};
use syn::ext::IdentExt;
use syn::{Attribute, Ident, Item, ItemMod};
use whisker_macro_syntax::contract::{
    self as syntax, Answer, Case, Data, DataKind, Handler, Handlers, Measure, Method, Methods,
    Type, ViewArguments, camel_case, case_name,
};

mod kotlin;
mod swift;
pub(crate) mod typescript;

pub(crate) use kotlin::render as render_kotlin;
pub(crate) use swift::render as render_swift;

/// Everything one crate declares with `#[whisker::…]`.
#[derive(Debug, Default)]
pub(crate) struct Contract {
    pub objects: Vec<Object>,
    pub data: Vec<Data>,
    /// The check values of the data that methods throw, by name.
    errors: BTreeMap<String, u64>,
}

#[derive(Debug)]
pub(crate) struct Object {
    pub methods: Methods,
    pub handlers: Option<Handlers>,
    /// `#[whisker::view(children)]`
    has_children: bool,
    /// Compared with the value the compiler computed.
    pub check: u64,
}

impl Object {
    fn is_view(&self) -> bool {
        self.methods.constructor.is_none()
    }

    fn all_handlers(&self) -> impl Iterator<Item = (u32, &Handler)> {
        let handlers = self.handlers.iter().flat_map(|handlers| &handlers.handlers);
        (0..).zip(handlers)
    }

    /// Those that the base class calls for its object.
    fn handlers(&self) -> impl Iterator<Item = (u32, &Handler)> {
        self.all_handlers().filter(|(_, handler)| handler.has_self)
    }

    /// Those that the Host calls with no object.
    fn handlers_without_self(&self) -> impl Iterator<Item = (u32, &Handler)> {
        self.all_handlers().filter(|(_, handler)| !handler.has_self)
    }
}

/// What a `#[measure]` takes before the space, in the order in which the runtime packs it.
fn measured(measure: &Measure) -> impl Iterator<Item = &(Ident, Type)> {
    measure.content.iter().chain(&measure.styles)
}

fn fields(kind: &DataKind) -> impl Iterator<Item = &(Ident, Type)> {
    let (own, cases): (&[_], &[Case]) = match kind {
        DataKind::Struct(fields) => (fields, &[]),
        DataKind::Enum(_) => (&[], &[]),
        DataKind::Cases(cases) => (&[], cases),
    };
    own.iter().chain(cases.iter().flat_map(|case| &case.fields))
}

impl Contract {
    fn is_measured(&self) -> bool {
        self.objects.iter().any(|it| it.methods.measure.is_some())
    }

    /// The check value of data that methods throw.
    fn error(&self, data: &Data) -> Option<u64> {
        let name = data.name.unraw().to_string();
        self.errors.get(&name).copied()
    }

    fn is_plain_enum(&self, ty: &Type) -> bool {
        let Type::Data(name) = ty else {
            return false;
        };
        let mut data = self.data.iter();
        data.any(|data| data.name.unraw() == name.unraw() && matches!(data.kind, DataKind::Enum(_)))
    }

    /// Whether an argument crosses as packed bytes. An enum without values is its position.
    fn packs(&self, ty: &Type) -> bool {
        ty.is_packed() && !self.is_plain_enum(ty)
    }

    /// The data inside packed arguments and answers, which the Host has to read.
    fn read_data(&self) -> impl Iterator<Item = &Data> {
        let methods = self.objects.iter().map(|object| &object.methods);
        let methods =
            methods.flat_map(|methods| methods.constructor.iter().chain(&methods.methods));
        let mut waiting: Vec<&Type> = methods
            .flat_map(|method| &method.arguments)
            .map(|(_, ty)| ty)
            .filter(|ty| self.packs(ty))
            .collect();
        let measures = self
            .objects
            .iter()
            .filter_map(|it| it.methods.measure.as_ref());
        waiting.extend(measures.flat_map(measured).map(|(_, ty)| ty));
        let handlers = self.objects.iter().flat_map(Object::all_handlers);
        let answers: Vec<_> = handlers.map(|(_, handler)| &handler.answer).collect();
        waiting.extend(answers.iter().filter_map(|answer| match answer {
            Answer::Value(value) | Answer::Future { value, .. } => Some(value),
            _ => None,
        }));
        let errors = answers.iter().filter_map(|answer| answer.error());
        let errors: Vec<_> = errors.map(|error| Type::Data(error.clone())).collect();
        waiting.extend(&errors);
        let mut names = std::collections::BTreeSet::new();
        while let Some(ty) = waiting.pop() {
            match ty {
                Type::List(inner) | Type::Map(inner) | Type::Option(inner) => waiting.push(inner),
                Type::Data(name) if names.insert(name.unraw().to_string()) => {
                    let data = self
                        .data
                        .iter()
                        .find(|data| data.name.unraw() == name.unraw());
                    let fields = data.into_iter().flat_map(|data| fields(&data.kind));
                    waiting.extend(fields.map(|(_, ty)| ty));
                }
                _ => {}
            }
        }
        self.data
            .iter()
            .filter(move |data| names.contains(&data.name.unraw().to_string()))
    }

    /// Reads the crate whose library starts at `lib_source`. `None` when it has no contract.
    pub fn read(lib_source: &Path) -> Result<Option<Self>> {
        let mut reader = Reader::default();
        let directory = lib_source.parent().context("library without a directory")?;
        reader.file(lib_source, directory, Gate::Open)?;
        reader.finish()
    }
}

/// The `#[cfg]` around an item.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gate {
    Open,
    /// `#[cfg(feature = "…")]`. The items are the same on every platform, so
    /// they are read as if the feature were on.
    Feature,
    Closed,
}

impl Gate {
    fn with(self, attributes: &[Attribute]) -> Self {
        let own = attributes
            .iter()
            .filter(|attribute| attribute.path().is_ident("cfg"))
            .map(|attribute| match attribute.parse_args::<syn::Meta>() {
                Ok(syn::Meta::NameValue(pair)) if pair.path.is_ident("feature") => Self::Feature,
                _ => Self::Closed,
            });
        own.fold(self, |gate, own| match (gate, own) {
            (Self::Closed, _) | (_, Self::Closed) => Self::Closed,
            _ => Self::Feature,
        })
    }
}

#[derive(Default)]
struct Reader {
    modules: Vec<Ident>,
    views: Vec<Ident>,
    /// The `views` with `children`.
    containers: Vec<Ident>,
    methods: Vec<Methods>,
    handlers: Vec<Handlers>,
    data: Vec<Data>,
}

impl Reader {
    fn file(&mut self, path: &Path, children: &Path, gate: Gate) -> Result<()> {
        let source =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        // A crate without annotations never has to parse with this version of `syn`.
        let parsed = syn::parse_file(&source).map_err(|error| located(path, &error))?;
        self.items(&parsed.items, path, children, gate)
    }

    fn items(&mut self, items: &[Item], path: &Path, children: &Path, gate: Gate) -> Result<()> {
        for item in items {
            let attributes = attributes(item);
            if attributes.iter().any(is_test) {
                continue;
            }
            let gate = gate.with(attributes);
            match item {
                Item::Mod(module) => self.module(module, path, children, gate)?,
                Item::Macro(call) => ensure!(
                    !mentions_annotation(&call.mac.tokens.to_string()),
                    "{}: `#[whisker::…]` items cannot be inside a macro call",
                    path.display()
                ),
                _ => {
                    if let Some((name, attribute)) = annotation(attributes) {
                        ensure!(
                            gate != Gate::Closed,
                            "{}: `#[whisker::{name}]` items cannot be behind `#[cfg]`, except `#[cfg(feature = \"…\")]`",
                            path.display()
                        );
                        self.annotated(item, &name, attribute)
                            .map_err(|error| located(path, &error))?;
                    }
                }
            }
        }
        Ok(())
    }

    fn module(&mut self, module: &ItemMod, path: &Path, children: &Path, gate: Gate) -> Result<()> {
        let name = module.ident.unraw().to_string();
        let own = children.join(&name);
        if let Some((_, items)) = &module.content {
            return self.items(items, path, &own, gate);
        }
        if let Some(relative) = explicit_path(&module.attrs) {
            let file = path.parent().unwrap_or(children).join(relative);
            let children = file.parent().unwrap_or(children).to_path_buf();
            return self.file(&file, &children, gate);
        }
        let flat = children.join(format!("{name}.rs"));
        let nested = own.join("mod.rs");
        for file in [flat, nested] {
            if file.is_file() {
                return self.file(&file, &own, gate);
            }
        }
        // A file for another platform or a disabled feature may not be packaged.
        ensure!(
            gate != Gate::Open,
            "{}: no file for `mod {name}`",
            path.display()
        );
        Ok(())
    }

    fn annotated(&mut self, item: &Item, name: &str, attribute: &Attribute) -> syn::Result<()> {
        match (name, item) {
            ("module", Item::Struct(item)) => self.modules.push(syntax::parse_module(item)?),
            ("view", Item::Struct(item)) => {
                let name = syntax::parse_view(item)?.name;
                let has_arguments = matches!(attribute.meta, syn::Meta::List(_));
                if has_arguments && attribute.parse_args::<ViewArguments>()?.has_children {
                    self.containers.push(name.clone());
                }
                self.views.push(name);
            }
            ("data", item) => self.data.push(syntax::parse_data(item)?),
            ("methods", Item::Trait(item)) => {
                let object = attribute.parse_args()?;
                self.methods.push(syntax::parse_methods(object, item)?);
            }
            ("handlers", Item::Impl(item)) => self.handlers.push(syntax::parse_handlers(item)?),
            // The macro reports the wrong kind of item with a better position.
            _ => {}
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Option<Contract>> {
        if self.modules.is_empty() && self.views.is_empty() && self.methods.is_empty() {
            return Ok(None);
        }
        let types: Vec<_> = self.methods.iter().flat_map(Methods::style_types).collect();
        for data in syntax::style_data() {
            if types.contains(&&Type::Data(data.name.clone())) {
                self.data.push(data);
            }
        }
        let declared: Vec<Ident> = self.modules.iter().chain(&self.views).cloned().collect();
        let mut names = std::collections::BTreeSet::new();
        for name in declared
            .iter()
            .chain(self.data.iter().map(|data| &data.name))
        {
            ensure!(
                names.insert(name.unraw().to_string()),
                "two annotated types are named `{name}`, but they become Host classes of one package"
            );
        }
        let by_name: BTreeMap<String, Data> = self
            .data
            .iter()
            .map(|data| (data.name.unraw().to_string(), data.clone()))
            .collect();
        let mut objects = Vec::new();
        for name in &declared {
            let mut traits = self.methods.iter().filter(|m| m.object == *name);
            let (Some(methods), None) = (traits.next(), traits.next()) else {
                bail!("`{name}` needs exactly one trait with `#[whisker::methods({name})]`");
            };
            match (self.views.contains(name), &methods.constructor) {
                (false, None) => bail!("`{name}`: objects without `new` are not implemented yet"),
                (true, Some(_)) => {
                    bail!("`{name}` is a View, which `render!` creates, so it has no `new`")
                }
                _ => {}
            }
            let mut handlers = self.handlers.iter().filter(|h| h.object == *name);
            let handlers = match (handlers.next(), handlers.next()) {
                (handlers, None) => handlers,
                _ => bail!("`{name}` has two blocks with `#[whisker::handlers]`"),
            };
            let check = syntax::object_check(methods, handlers, &by_name)
                .map_err(|message| anyhow!(message))
                .with_context(|| format!("in `{name}`"))?;
            let mut arguments = methods.methods.iter().flat_map(|method| &method.arguments);
            let packed = arguments.find(|(_, ty)| {
                matches!(ty, Type::Data(data)
                    if !matches!(by_name[&data.unraw().to_string()].kind, DataKind::Enum(_)))
            });
            if let (Some((argument, _)), None) = (packed, &methods.constructor) {
                bail!(
                    "in the methods of `{name}`: `{argument}` has a structure, which a View cannot take yet, except in a `Vec` or `BTreeMap`"
                );
            }
            objects.push(Object {
                methods: methods.clone(),
                handlers: handlers.cloned(),
                has_children: self.containers.contains(name),
                check,
            });
        }
        if let Some(methods) = self
            .methods
            .iter()
            .find(|methods| !declared.contains(&methods.object))
        {
            bail!(
                "`#[whisker::methods({0})]` needs a struct `{0}` with `#[whisker::module]` or `#[whisker::view]`",
                methods.object
            );
        }
        if let Some(handlers) = self
            .handlers
            .iter()
            .find(|handlers| !declared.contains(&handlers.object))
        {
            bail!(
                "the handlers of `{0}` need a struct `{0}` with `#[whisker::module]` or `#[whisker::view]`",
                handlers.object
            );
        }
        let methods = objects.iter().map(|object| &object.methods);
        let methods = methods.flat_map(|it| it.constructor.iter().chain(&it.methods));
        let mut errors = BTreeMap::new();
        let answers = objects.iter().flat_map(Object::all_handlers);
        let answers = answers.filter_map(|(_, handler)| handler.answer.error());
        for error in methods
            .filter_map(|method| method.error.as_ref())
            .chain(answers)
        {
            let name = error.unraw().to_string();
            let check = syntax::check_value(&by_name[&name].parts(), &by_name)
                .map_err(|message| anyhow!(message))?;
            errors.insert(name, check);
        }
        Ok(Some(Contract {
            objects,
            data: self.data,
            errors,
        }))
    }
}

fn located(path: &Path, error: &syn::Error) -> anyhow::Error {
    let start = error.span().start();
    anyhow!("{}:{}: {error}", path.display(), start.line)
}

fn attributes(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        _ => &[],
    }
}

const ANNOTATIONS: [&str; 5] = ["module", "view", "methods", "handlers", "data"];

/// Matches `#[whisker::name]`. An imported `#[name]` could be another crate's macro.
fn annotation(attributes: &[Attribute]) -> Option<(String, &Attribute)> {
    attributes.iter().find_map(|attribute| {
        let segments = &attribute.path().segments;
        let [krate, name] = [segments.first()?, segments.last()?];
        let name = name.ident.to_string();
        (segments.len() == 2 && krate.ident == "whisker" && ANNOTATIONS.contains(&name.as_str()))
            .then_some((name, attribute))
    })
}

fn mentions_annotation(tokens: &str) -> bool {
    let tokens: String = tokens.split_whitespace().collect();
    ANNOTATIONS
        .iter()
        .any(|name| tokens.contains(&format!("#[whisker::{name}")))
}

fn is_test(attribute: &Attribute) -> bool {
    attribute.path().is_ident("cfg")
        && attribute
            .parse_args::<Ident>()
            .is_ok_and(|condition| condition == "test")
}

fn explicit_path(attributes: &[Attribute]) -> Option<PathBuf> {
    attributes.iter().find_map(|attribute| {
        let syn::Meta::NameValue(pair) = &attribute.meta else {
            return None;
        };
        if !pair.path.is_ident("path") {
            return None;
        }
        match &pair.value {
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(path),
                ..
            }) => Some(path.value().into()),
            _ => None,
        }
    })
}

/// Two names that differ in Rust but not on the Host.
fn ensure_distinct<'a>(
    what: &str,
    convert: fn(&Ident) -> String,
    names: impl Iterator<Item = &'a Ident>,
) -> Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    for name in names {
        ensure!(
            seen.insert(convert(name)),
            "{what} has two names that become `{}`",
            convert(name)
        );
    }
    Ok(())
}

impl Contract {
    fn ensure_host_names(&self) -> Result<()> {
        let is_measured = self.is_measured();
        for data in &self.data {
            ensure!(
                !is_measured || !["MeasureSpace", "Size"].iter().any(|it| data.name == it),
                "`{}` has the name of a type that `#[measure]` gives the Host",
                data.name
            );
            let what = format!("`{}`", data.name);
            match &data.kind {
                DataKind::Struct(fields) => {
                    ensure_distinct(&what, camel_case, fields.iter().map(|(name, _)| name))?;
                }
                DataKind::Enum(cases) => ensure_distinct(&what, case_name, cases.iter())?,
                DataKind::Cases(cases) => {
                    ensure_distinct(&what, case_name, cases.iter().map(|case| &case.name))?;
                    for case in cases {
                        let what = format!("`{}::{}`", data.name, case.name);
                        let fields = case.fields.iter().map(|(name, _)| name);
                        ensure_distinct(&what, camel_case, fields)?;
                    }
                }
            }
        }
        for object in &self.objects {
            ensure_distinct(
                &format!("`{}`", object.methods.trait_name),
                camel_case,
                object
                    .methods
                    .methods
                    .iter()
                    .map(|method| &method.name)
                    .chain(object.all_handlers().map(|(_, handler)| &handler.name)),
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crate_with(files: &[(&str, &str)]) -> tempdir::Dir {
        let directory = tempdir::Dir::new();
        for (path, source) in files {
            let path = directory.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, source).unwrap();
        }
        directory
    }

    mod tempdir {
        use std::sync::atomic::{AtomicU32, Ordering};

        pub struct Dir(std::path::PathBuf);

        impl Dir {
            pub fn new() -> Self {
                static NEXT: AtomicU32 = AtomicU32::new(0);
                let path = std::env::temp_dir().join(format!(
                    "whisker-contract-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                std::fs::create_dir_all(&path).unwrap();
                Self(path)
            }

            pub fn path(&self) -> &std::path::Path {
                &self.0
            }
        }

        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    fn read(files: &[(&str, &str)]) -> Result<Option<Contract>> {
        Contract::read(&crate_with(files).path().join("lib.rs"))
    }

    const NOTES: &str = "
        #[whisker::module] pub struct Notes {}
        #[whisker::methods(Notes)] trait NotesSpec {
            fn new(folder: &str, r#in: bool) -> Result<Self, ModuleError>;
            fn stop(&self);
            fn is_open(&self) -> Result<bool, ModuleError>;
            fn last_title(&self) -> Result<Option<String>, ModuleError>;
            fn first_note(&self, find_all: &str) -> Result<Note, ModuleError>;
            fn sort(&self, order: Order);
            fn order(&self) -> Result<Order, ModuleError>;
            async fn find(&self, signal: &str, order: Order) -> Result<Note, ModuleError>;
            async fn sync(&self) -> Result<(), ModuleError>;
            fn seek(&self, to: i64, by: f32) -> Result<i32, ModuleError>;
            async fn length(&self, line: i32) -> Result<f64, ModuleError>;
            fn width(&self) -> Result<Option<f32>, ModuleError>;
            async fn next(&self) -> Result<Option<Note>, ModuleError>;
            async fn tag(&self, tags: Vec<String>, orders: BTreeMap<String, Order>) -> Result<(), ModuleError>;
            fn attach(&self, name: &str, bytes: &[u8]) -> Result<bool, ModuleError>;
        }
        #[whisker::handlers] impl Notes {
            fn on_change(&self, note: Option<Note>, by: Order) {}
            fn on_moved(&self, writer: f64, r#in: i64) {}
            fn on_end(&self) {}
        }
        #[whisker::data] enum Order { Newest, Title }
        #[whisker::data] struct Note { title: String, sub_title: Option<String>, author: Author }
        #[whisker::data] struct Author { r#class: String, known: Option<bool> }
    ";

    pub(super) fn inbox() -> Contract {
        let source = "
            #[whisker::module] pub struct Inbox {}
            #[whisker::methods(Inbox)] trait InboxSpec { fn new() -> Result<Self, ModuleError>; }
            #[whisker::handlers] impl Inbox {
                fn on_opened(&self) {}
                fn on_message(message: Message, r#in: bool) {}
                fn count(add: i32) -> Option<i32> { None }
                fn flush() -> Done { Done }
                async fn save(message: Message) -> Result<i64, SaveError> { Ok(1) }
                async fn check() -> Result<(), SaveError> { Ok(()) }
                async fn forget(id: i32) {}
            }
            #[whisker::data] struct Message { id: i32 }
            #[whisker::data] enum SaveError { Refused { reason: String }, Failed }
        ";
        read(&[("lib.rs", source)]).unwrap().unwrap()
    }

    #[test]
    fn only_the_web_refuses_a_view_with_children() {
        let source = "
            #[whisker::view(children)] pub struct Card {}
            #[whisker::methods(Card)] trait CardSpec {}
            #[whisker::view] pub struct Leaf {}
            #[whisker::methods(Leaf)] trait LeafSpec {}";
        let contract = read(&[("lib.rs", source)]).unwrap().unwrap();
        let has_children: Vec<_> = contract.objects.iter().map(|it| it.has_children).collect();
        assert_eq!(has_children, [true, false]);
        let error = typescript::render(&contract, "a-card").unwrap_err();
        assert!(
            error.to_string().contains("`Card` has `children`"),
            "{error}"
        );
    }

    pub(super) fn clip() -> Contract {
        let source = "
            #[whisker::view] pub struct Clip { on_ended: EventCallback<f64> }
            #[whisker::methods(Clip)] trait ClipSpec {
                #[prop] fn set_src(&self, src: &str);
                #[prop(default = Fit::Cover)] fn set_fit(&self, fit: Fit);
                fn play(&self);
                fn seek(&self, to: f32, frame: i32, r#in: bool);
                async fn capture(&self, at: f32, name: &str) -> Result<Option<Fit>, ModuleError>;
                fn mark(&self, marks: Vec<Mark>, sizes: Vec<Option<f32>>);
                #[prop] fn set_poster(&self, poster: &[u8]);
                #[prop(default = BTreeMap::new())] fn set_fits(&self, fits: BTreeMap<String, Option<Fit>>);
                #[prop(style)] fn set_color(&self, color: Color);
                #[prop(style)] fn set_font_family(&self, family: Option<&str>);
                #[prop(style)] fn set_line_height(&self, height: Option<f64>);
                #[prop(style)] fn set_text_align(&self, align: TextAlign);
                async fn stamp(&self, image: &[u8]) -> Result<Vec<u8>, ModuleError>;
                #[measure] fn measure(
                    content: Mark, #[prop(style)] color: Color, #[prop(style)] font_weight: i32,
                    #[prop(style)] font_style: FontStyle, #[prop(style)] line_height: Option<f64>,
                    space: MeasureSpace,
                ) -> Size;
            }
            #[whisker::handlers] impl Clip {
                fn ended(&self, at: f64) {}
                fn frame(&self, time: f64) -> bool { true }
                fn placed(&self, by: Option<Fit>) -> Rect { todo!() }
                fn destroyed(&self) -> Done { Done }
                fn created(&self, width: i32, surface: NativeSurface, scale: f32) -> Done { Done }
            }
            #[whisker::data] struct Rect { left: f32, layer: i32 }
            #[whisker::data] enum Fit { Cover, Contain }
            #[whisker::data] struct Mark { at: i32, sub_title: Option<String>, fit: Fit }
        ";
        read(&[("lib.rs", source)]).unwrap().unwrap()
    }

    pub(super) fn paint() -> Contract {
        let source = "
            #[whisker::module] struct Paint {}
            #[whisker::methods(Paint)] trait PaintSpec {
                fn new(brush: Brush, title: Option<&str>) -> Result<Self, Dried>;
                fn fill(&self, shade: Shade, space: Option<Space>, order: Vec<Vec<i32>>) -> Result<Vec<Brush>, Spilled>;
                fn why(&self, last: Dried) -> Result<Option<Spilled>, ModuleError>;
                async fn dry(&self, brush: Brush) -> Result<BTreeMap<String, Shade>, Torn>;
                fn scan(&self, tree: Tree) -> Result<Vec<u8>, ModuleError>;
                async fn print(&self, name: &str, image: &[u8]) -> Result<Vec<u8>, ModuleError>;
            }
            #[whisker::handlers] impl Paint { fn on_paint(&self, shades: Vec<Shade>, last: Dried) {} fn palette(&self) -> Vec<Brush> {} }
            #[whisker::data] enum Tree { Leaf(Vec<u8>), Branch(Vec<Tree>), Named { trees: BTreeMap<String, Tree> } }
            #[whisker::data] enum Space { Rgb, Lab }
            #[whisker::data] enum Shade { None, String(String), Mixed { parts: Vec<Shape>, r#in: Space } }
            #[whisker::data] struct Shape { points: BTreeMap<String, f64> }
            #[whisker::data] struct Brush { width: Option<f64>, shades: Vec<Shade> }
            #[whisker::data] enum Dried { Out, Module }
            #[whisker::data] enum Spilled { All, Some { amount: f64 }, Module(String) }
            #[whisker::data] struct Torn { code: i32, message: String }
        ";
        read(&[("lib.rs", source)]).unwrap().unwrap()
    }

    pub(super) fn notes() -> Contract {
        read(&[("lib.rs", NOTES)]).unwrap().unwrap()
    }

    #[test]
    fn a_measured_view_keeps_the_names_of_its_types() {
        let read = |member: &str| {
            let source = format!(
                "#[whisker::view] struct Clip {{}}
                 #[whisker::methods(Clip)] trait ClipSpec {{ {member} }}
                 #[whisker::data] struct Size {{ width: f64 }}"
            );
            read(&[("lib.rs", &source)]).unwrap().unwrap()
        };
        assert!(read("").ensure_host_names().is_ok());
        let error = read("#[measure] fn measure(space: MeasureSpace) -> Size;")
            .ensure_host_names()
            .unwrap_err();
        assert!(error.to_string().contains("`Size` has the name"), "{error}");
    }

    #[test]
    fn follows_files_and_skips_tests() {
        let contract = read(&[
            (
                "lib.rs",
                "mod a; mod b { mod c; } #[path = \"else/where.rs\"] mod d;
                 #[cfg(test)] mod tests; #[cfg(windows)] mod missing;
                 #[cfg(feature = \"extra\")] mod extra;",
            ),
            ("a.rs", "mod inner;"),
            ("a/inner.rs", "#[whisker::module] struct One {}"),
            (
                "b/c.rs",
                "#[whisker::methods(One)] trait S { fn new() -> Result<Self, ModuleError>; }",
            ),
            ("else/where.rs", "#[whisker::data] struct Two { a: bool }"),
            ("tests.rs", "#[whisker::module] struct Three {}"),
            ("extra.rs", "#[whisker::data] enum Four { A }"),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(contract.objects.len(), 1);
        assert_eq!(contract.data.len(), 2);
    }

    #[test]
    fn a_crate_without_annotations_has_no_contract() {
        assert!(
            read(&[("lib.rs", "#[module] fn a() {}")])
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn reports_what_the_reader_cannot_link() {
        let one = "#[whisker::module] struct One {}";
        let methods = "#[whisker::methods(One)] trait S { fn new() -> Result<Self, ModuleError>; }";
        for (source, expected) in [
            (one.to_owned(), "needs exactly one trait"),
            (methods.to_owned(), "needs a struct `One`"),
            (format!("#[cfg(unix)] {one} {methods}"), "behind `#[cfg]`"),
            (
                "#[whisker::view] struct One {} #[whisker::data] struct Two { a: bool }
                 #[whisker::methods(One)] trait S { fn a(&self, two: Two); }"
                    .to_owned(),
                "`two` has a structure",
            ),
            (
                format!("{one} #[whisker::methods(One)] trait S {{ fn a(&self); }}"),
                "objects without `new`",
            ),
            (
                format!("#[whisker::view] struct One {{}} {methods}"),
                "so it has no `new`",
            ),
            (format!("any! {{ {one} }}"), "inside a macro call"),
            (
                format!("{one} {methods} #[whisker::data] struct One {{ a: bool }}"),
                "two annotated types",
            ),
            (
                format!("{one} {methods} #[whisker::handlers] impl Two {{}}"),
                "need a struct `Two`",
            ),
            (
                format!(
                    "{one} {methods} #[whisker::handlers] impl One {{}} #[whisker::handlers] impl One {{}}"
                ),
                "two blocks",
            ),
            (
                "#[whisker::module] struct One {}
                 #[whisker::methods(One)] trait S {
                     fn new() -> Result<Self, ModuleError>;
                     fn get(&self) -> Result<Missing, ModuleError>;
                 }"
                .to_owned(),
                "`Missing` has no `#[whisker::data]`",
            ),
        ] {
            let message = format!("{:#}", read(&[("lib.rs", &source)]).unwrap_err());
            assert!(message.contains(expected), "{message}");
        }
    }
}
