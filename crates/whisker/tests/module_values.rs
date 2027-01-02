//! Values with a structure as arguments, results and errors of an object.

use std::cell::RefCell;
use std::collections::BTreeMap;

use whisker::__module::{
    Answer, Argument, Field, NativeClass, Object, Shape, Thrown, set_native_resolver,
};
use whisker::{Handlers, ModuleContext, ModuleError, RwSignal};
use whisker_macro_syntax::contract;

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
enum Shade {
    None,
    Named(String),
    Mixed { parts: Vec<Vec<f64>>, r#in: Space },
}

#[whisker::data]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Space {
    Rgb,
    Lab,
}

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
struct Brush {
    width: Option<f64>,
    shades: BTreeMap<String, Shade>,
}

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
enum PaintError {
    Dried,
    Spilled { amount: f64 },
    Module(String),
}

impl From<ModuleError> for PaintError {
    fn from(error: ModuleError) -> Self {
        Self::Module(error.to_string())
    }
}

#[whisker::data]
#[derive(Debug, PartialEq)]
struct Torn {
    message: String,
}

impl From<ModuleError> for Torn {
    fn from(error: ModuleError) -> Self {
        Self {
            message: error.to_string(),
        }
    }
}

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
enum Tree {
    Leaf(Vec<u8>),
    Branch(Vec<Tree>),
    Named(BTreeMap<String, Option<Tree>>),
}

#[whisker::module]
struct Canvas {
    seen: RwSignal<Vec<Shade>>,
    grown: RwSignal<Vec<Tree>>,
}

#[whisker::methods(Canvas)]
trait CanvasSpec {
    fn new(brush: Brush, title: Option<&str>) -> Result<Self, PaintError>;
    fn fill(&self, shade: Shade, space: Option<Space>) -> Result<f64, PaintError>;
    fn brushes(&self) -> Result<Vec<Brush>, ModuleError>;
    fn shades(&self) -> Result<Option<BTreeMap<String, Shade>>, Torn>;
    async fn dry(&self, brush: Brush, note: Option<&str>) -> Result<Shade, PaintError>;
    fn grow(&self, tree: Tree) -> Result<Vec<u8>, ModuleError>;
    async fn print(&self, image: &[u8]) -> Result<Vec<u8>, ModuleError>;
}

#[whisker::handlers]
impl Canvas {
    fn on_paint(&self, shades: Vec<Shade>) {
        self.seen.set(shades);
    }

    fn on_grown(&self, tree: Tree, image: Vec<u8>) {
        self.grown.set(vec![tree, Tree::Leaf(image)]);
    }
}

thread_local!(static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

fn record(call: String) {
    CALLS.with_borrow_mut(|calls| calls.push(call));
}

struct FakeCanvas {
    brush: Brush,
    handlers: Handlers<Canvas>,
}

impl CanvasSpec for FakeCanvas {
    fn new(
        context: ModuleContext<Canvas>,
        brush: Brush,
        title: Option<&str>,
    ) -> Result<Self, PaintError> {
        if brush.shades.is_empty() {
            return Err(PaintError::Dried);
        }
        record(format!("new {title:?}"));
        Ok(Self {
            brush,
            handlers: context.handlers,
        })
    }

    fn fill(&self, shade: Shade, space: Option<Space>) -> Result<f64, PaintError> {
        record(format!("fill {shade:?} {space:?}"));
        if shade == Shade::None {
            return Err(PaintError::Spilled { amount: 0.5 });
        }
        self.handlers.on_paint(vec![shade]);
        Ok(1.5)
    }

    fn brushes(&self) -> Result<Vec<Brush>, ModuleError> {
        Ok(vec![self.brush.clone(); 2])
    }

    fn shades(&self) -> Result<Option<BTreeMap<String, Shade>>, Torn> {
        Ok(Some(self.brush.shades.clone()))
    }

    async fn dry(&self, _: Brush, note: Option<&str>) -> Result<Shade, PaintError> {
        match note {
            Some(note) => Ok(Shade::Named(note.into())),
            None => Err(PaintError::Dried),
        }
    }

    fn grow(&self, tree: Tree) -> Result<Vec<u8>, ModuleError> {
        self.handlers.on_grown(tree.clone(), vec![7]);
        Ok(tree.pack())
    }

    async fn print(&self, image: &[u8]) -> Result<Vec<u8>, ModuleError> {
        Ok(image.repeat(2))
    }
}

fn tree() -> Tree {
    Tree::Branch(vec![
        Tree::Leaf((0..=255).collect()),
        Tree::Leaf(Vec::new()),
        Tree::Named(BTreeMap::from([
            ("a".into(), Some(Tree::Leaf(vec![1]))),
            ("b".into(), None),
        ])),
    ])
}

fn mixed() -> Shade {
    Shade::Mixed {
        parts: vec![vec![0.5], Vec::new()],
        r#in: Space::Lab,
    }
}

fn brush() -> Brush {
    Brush {
        width: Some(2.0),
        shades: BTreeMap::from([("a".into(), mixed()), ("b".into(), Shade::None)]),
    }
}

#[whisker::test]
async fn a_rust_implementation_receives_and_returns_them() {
    whisker::test::set_host::<Canvas, FakeCanvas>();
    let empty = Brush {
        width: None,
        shades: BTreeMap::new(),
    };
    assert_eq!(Canvas::new(empty, None).err(), Some(PaintError::Dried));
    let canvas = Canvas::new(brush(), Some("é")).unwrap();
    assert_eq!(canvas.fill(mixed(), Some(Space::Rgb)), Ok(1.5));
    let error = canvas.fill(Shade::None, None).unwrap_err();
    assert_eq!(error, PaintError::Spilled { amount: 0.5 });
    assert_eq!(canvas.brushes(), Ok(vec![brush(), brush()]));
    assert_eq!(canvas.shades(), Ok(Some(brush().shades)));
    let dried = canvas.dry(brush(), Some("dry")).await;
    assert_eq!(dried, Ok(Shade::Named("dry".into())));
    assert_eq!(canvas.dry(brush(), None).await, Err(PaintError::Dried));
    whisker::test::settled().await;
    assert_eq!(canvas.seen.get(), [mixed()]);
    assert_eq!(CALLS.take()[0], r#"new Some("é")"#);
    assert_eq!(canvas.grow(tree()).map(|it| Tree::unpack(&it)), Ok(tree()));
    whisker::test::settled().await;
    assert_eq!(canvas.grown.get(), [tree(), Tree::Leaf(vec![7])]);
    let printed = {
        let image = vec![1, 2];
        canvas.print(&image).await
    };
    assert_eq!(printed, Ok(vec![1, 2, 1, 2]));

    canvas.close();
    let detached = ModuleError::Detached.to_string();
    let error = PaintError::Module(detached.clone());
    assert_eq!(canvas.fill(mixed(), None), Err(error.clone()));
    assert_eq!(canvas.dry(brush(), None).await, Err(error));
    assert_eq!(canvas.shades(), Err(Torn { message: detached }));
}

struct CanvasClass;

impl NativeClass for CanvasClass {
    fn check(&self) -> u64 {
        Canvas::CHECK
    }

    fn call(&self, method: u32, arguments: &[Argument<'_>]) -> Result<Answer, Thrown> {
        let packed = |index: usize| match &arguments[index] {
            Argument::Bytes(bytes) => bytes.to_vec(),
            other => panic!("{other:?} is not packed"),
        };
        match method {
            0 => {
                assert_eq!(Brush::unpack(&packed(1)), brush());
                assert_eq!(packed(2), [1, 1, 0, 0, 0, b't']);
            }
            3 => {
                assert_eq!(Shade::unpack(&packed(1)), mixed());
                assert_eq!(packed(2), [1, 1, 0, 0, 0]);
                return Err(Thrown::Typed {
                    check: PaintError::CHECK,
                    message: "spilled".into(),
                    value: PaintError::Spilled { amount: 2.0 }.pack(),
                });
            }
            4 => {
                return Ok(Answer {
                    bytes: vec![brush()].pack(),
                    ..Answer::default()
                });
            }
            5 => {
                return Err(Thrown::Typed {
                    check: PaintError::CHECK,
                    message: "another type".into(),
                    value: Vec::new(),
                });
            }
            7 => {
                assert_eq!(Tree::unpack(&packed(1)), tree());
                return Ok(Answer {
                    bytes: vec![0, 1],
                    ..Answer::default()
                });
            }
            _ => {}
        }
        Ok(Answer::default())
    }
}

#[whisker::test]
async fn a_native_class_receives_and_returns_them_packed() {
    set_native_resolver(|name| (name == "whisker:Canvas").then_some(&CanvasClass as _));
    let canvas = Canvas::new(brush(), Some("t")).unwrap();
    let error = canvas.fill(mixed(), Some(Space::Lab)).unwrap_err();
    assert_eq!(error, PaintError::Spilled { amount: 2.0 });
    assert_eq!(canvas.brushes(), Ok(vec![brush()]));
    let message = "another type".into();
    assert_eq!(canvas.shades(), Err(Torn { message }));
    assert_eq!(canvas.grow(tree()), Ok(vec![0, 1]));
}

#[test]
fn a_view_in_cpp_gets_bytes_and_data_inside_of_itself_by_name() {
    assert_eq!(Tree::from_value(&tree().to_value()), Some(tree()));
}

#[test]
fn the_generator_and_the_compiler_agree_on_the_check_value() {
    let file = syn::parse_file(include_str!("module_values.rs")).unwrap();
    let mut data = BTreeMap::new();
    let mut methods = None;
    let mut handlers = None;
    for item in &file.items {
        match item {
            syn::Item::Struct(syn::ItemStruct { ident, attrs, .. })
            | syn::Item::Enum(syn::ItemEnum { ident, attrs, .. })
                if attrs
                    .iter()
                    .any(|a| a.path().segments.last().unwrap().ident == "data") =>
            {
                data.insert(ident.to_string(), contract::parse_data(item).unwrap());
            }
            syn::Item::Trait(item) => {
                let object = syn::parse_str("Canvas").unwrap();
                methods = Some(contract::parse_methods(object, item).unwrap());
            }
            syn::Item::Impl(item) if item.attrs.len() == 1 => {
                handlers = Some(contract::parse_handlers(item).unwrap());
            }
            _ => {}
        }
    }
    let expected = contract::object_check(&methods.unwrap(), handlers.as_ref(), &data).unwrap();
    assert_eq!(Canvas::CHECK, expected);
    let error = contract::check_value(&data["PaintError"].parts(), &data).unwrap();
    assert_eq!(PaintError::CHECK, error);
}
