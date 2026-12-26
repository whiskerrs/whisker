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
    self as syntax, Data, Method, Methods, Part, Type, check_value,
};

mod kotlin;
mod swift;

pub(crate) use kotlin::render as render_kotlin;
pub(crate) use swift::render as render_swift;

/// Everything one crate declares with `#[whisker::…]`.
#[derive(Debug, Default)]
pub(crate) struct Contract {
    pub objects: Vec<Object>,
    pub data: Vec<Data>,
}

#[derive(Debug)]
pub(crate) struct Object {
    pub methods: Methods,
    /// Compared with the value the compiler computed.
    pub check: u64,
}

impl Contract {
    /// Reads the crate whose library starts at `lib_source`. `None` when it has no contract.
    pub fn read(lib_source: &Path) -> Result<Option<Self>> {
        let mut reader = Reader::default();
        let directory = lib_source.parent().context("library without a directory")?;
        reader.file(lib_source, directory, false)?;
        reader.finish()
    }
}

#[derive(Default)]
struct Reader {
    modules: Vec<Ident>,
    methods: Vec<Methods>,
    data: Vec<Data>,
}

impl Reader {
    fn file(&mut self, path: &Path, children: &Path, conditional: bool) -> Result<()> {
        let source =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        // A crate without annotations never has to parse with this version of `syn`.
        let parsed = syn::parse_file(&source).map_err(|error| located(path, &error))?;
        self.items(&parsed.items, path, children, conditional)
    }

    fn items(
        &mut self,
        items: &[Item],
        path: &Path,
        children: &Path,
        conditional: bool,
    ) -> Result<()> {
        for item in items {
            let attributes = attributes(item);
            if attributes.iter().any(is_test) {
                continue;
            }
            let conditional = conditional || attributes.iter().any(|a| a.path().is_ident("cfg"));
            match item {
                Item::Mod(module) => self.module(module, path, children, conditional)?,
                Item::Macro(call) => ensure!(
                    !mentions_annotation(&call.mac.tokens.to_string()),
                    "{}: `#[whisker::…]` items cannot be inside a macro call",
                    path.display()
                ),
                _ => {
                    if let Some((name, attribute)) = annotation(attributes) {
                        ensure!(
                            !conditional,
                            "{}: `#[whisker::{name}]` items cannot be behind `#[cfg]`",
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

    fn module(
        &mut self,
        module: &ItemMod,
        path: &Path,
        children: &Path,
        conditional: bool,
    ) -> Result<()> {
        let name = module.ident.unraw().to_string();
        let own = children.join(&name);
        if let Some((_, items)) = &module.content {
            return self.items(items, path, &own, conditional);
        }
        if let Some(relative) = explicit_path(&module.attrs) {
            let file = path.parent().unwrap_or(children).join(relative);
            let children = file.parent().unwrap_or(children).to_path_buf();
            return self.file(&file, &children, conditional);
        }
        let flat = children.join(format!("{name}.rs"));
        let nested = own.join("mod.rs");
        for file in [flat, nested] {
            if file.is_file() {
                return self.file(&file, &own, conditional);
            }
        }
        // A file for another platform or a disabled feature may not be packaged.
        ensure!(conditional, "{}: no file for `mod {name}`", path.display());
        Ok(())
    }

    fn annotated(&mut self, item: &Item, name: &str, attribute: &Attribute) -> syn::Result<()> {
        match (name, item) {
            ("module", Item::Struct(item)) => self.modules.push(syntax::parse_module(item)?),
            ("data", Item::Struct(item)) => self.data.push(syntax::parse_data(item)?),
            ("methods", Item::Trait(item)) => {
                let object = attribute.parse_args()?;
                self.methods.push(syntax::parse_methods(object, item)?);
            }
            // The macro reports the wrong kind of item with a better position.
            _ => {}
        }
        Ok(())
    }

    fn finish(self) -> Result<Option<Contract>> {
        if self.modules.is_empty() && self.methods.is_empty() {
            return Ok(None);
        }
        let mut names = std::collections::BTreeSet::new();
        for name in self
            .modules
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
        for name in &self.modules {
            let mut declared = self.methods.iter().filter(|m| m.object == *name);
            let (Some(methods), None) = (declared.next(), declared.next()) else {
                bail!("`{name}` needs exactly one trait with `#[whisker::methods({name})]`");
            };
            let check = check(&methods.parts(), &by_name)
                .with_context(|| format!("in the methods of `{name}`"))?;
            objects.push(Object {
                methods: methods.clone(),
                check,
            });
        }
        if let Some(methods) = self
            .methods
            .iter()
            .find(|methods| !self.modules.contains(&methods.object))
        {
            bail!(
                "`#[whisker::methods({0})]` needs a struct `{0}` with `#[whisker::module]`",
                methods.object
            );
        }
        Ok(Some(Contract {
            objects,
            data: self.data,
        }))
    }
}

fn check(parts: &[Part], data: &BTreeMap<String, Data>) -> Result<u64> {
    check_value(parts, data).map_err(|message| anyhow!(message))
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

const ANNOTATIONS: [&str; 3] = ["module", "methods", "data"];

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

/// `set_excluded_from_backup` → `setExcludedFromBackup`
fn camel_case(name: &Ident) -> String {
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

/// Two names that differ in Rust but not on the Host.
fn ensure_distinct<'a>(what: &str, names: impl Iterator<Item = &'a Ident>) -> Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    for name in names {
        ensure!(
            seen.insert(camel_case(name)),
            "{what} has two names that become `{}`",
            camel_case(name)
        );
    }
    Ok(())
}

impl Contract {
    fn ensure_host_names(&self) -> Result<()> {
        for data in &self.data {
            ensure_distinct(
                &format!("`{}`", data.name),
                data.fields.iter().map(|(name, _)| name),
            )?;
        }
        for object in &self.objects {
            ensure_distinct(
                &format!("`{}`", object.methods.trait_name),
                object.methods.methods.iter().map(|method| &method.name),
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
        }
        #[whisker::data] struct Note { title: String, sub_title: Option<String>, author: Author }
        #[whisker::data] struct Author { r#class: String, known: Option<bool> }
    ";

    pub(super) fn notes() -> Contract {
        read(&[("lib.rs", NOTES)]).unwrap().unwrap()
    }

    #[test]
    fn follows_files_and_skips_tests() {
        let contract = read(&[
            (
                "lib.rs",
                "mod a; mod b { mod c; } #[path = \"else/where.rs\"] mod d;
                 #[cfg(test)] mod tests; #[cfg(windows)] mod missing;",
            ),
            ("a.rs", "mod inner;"),
            ("a/inner.rs", "#[whisker::module] struct One {}"),
            (
                "b/c.rs",
                "#[whisker::methods(One)] trait S { fn new() -> Result<Self, ModuleError>; }",
            ),
            ("else/where.rs", "#[whisker::data] struct Two { a: bool }"),
            ("tests.rs", "#[whisker::module] struct Three {}"),
        ])
        .unwrap()
        .unwrap();
        assert_eq!(contract.objects.len(), 1);
        assert_eq!(contract.data.len(), 1);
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
            (format!("any! {{ {one} }}"), "inside a macro call"),
            (
                format!("{one} {methods} #[whisker::data] struct One {{ a: bool }}"),
                "two annotated types",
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
