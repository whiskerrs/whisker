//! `new` with arguments that cannot be copied.

use std::cell::RefCell;
use std::collections::BTreeMap;

use whisker::__module::{Answer, Argument, NativeClass, Object, Thrown, set_native_resolver};
use whisker::{ModuleContext, ModuleError};

#[whisker::data]
#[derive(Debug)]
enum Order {
    Newest,
}

#[whisker::module]
struct Album {}

#[whisker::methods(Album)]
trait AlbumSpec {
    fn new(
        names: Vec<String>,
        widths: BTreeMap<String, Option<i32>>,
        order: Order,
    ) -> Result<Self, ModuleError>;
}

thread_local!(static CREATED: RefCell<String> = const { RefCell::new(String::new()) });

struct FakeAlbum;

impl AlbumSpec for FakeAlbum {
    fn new(
        _: ModuleContext<Album>,
        names: Vec<String>,
        widths: BTreeMap<String, Option<i32>>,
        order: Order,
    ) -> Result<Self, ModuleError> {
        CREATED.set(format!("{names:?} {widths:?} {order:?}"));
        Ok(Self)
    }
}

struct AlbumClass;

impl NativeClass for AlbumClass {
    fn check(&self) -> u64 {
        Album::CHECK
    }

    fn call(&self, method: u32, arguments: &[Argument<'_>]) -> Result<Answer, Thrown> {
        if method == 0 {
            CREATED.set(format!("{:?}", &arguments[1..arguments.len() - 1]));
        }
        Ok(Answer::default())
    }
}

fn create() {
    let widths = BTreeMap::from([("b".into(), Some(1)), ("a".into(), None)]);
    Album::new(vec!["c".into()], widths, Order::Newest).unwrap();
}

#[whisker::test]
async fn a_rust_implementation_receives_them() {
    whisker::test::set_host::<Album, FakeAlbum>();
    create();
    assert_eq!(CREATED.take(), r#"["c"] {"a": None, "b": Some(1)} Newest"#);
}

#[whisker::test]
async fn a_native_class_receives_them_packed() {
    set_native_resolver(|name| (name == "whisker:Album").then_some(&AlbumClass as _));
    create();
    assert_eq!(
        CREATED.take(),
        "[Bytes([1, 0, 0, 0, 1, 0, 0, 0, 99]), \
         Bytes([2, 0, 0, 0, 1, 0, 0, 0, 97, 0, 1, 0, 0, 0, 98, 1, 1, 0, 0, 0]), Case(0)]"
    );
}
