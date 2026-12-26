use std::cell::{Cell, RefCell};
use std::rc::Rc;

use whisker::{ModuleContext, ModuleError, Owner, RwSignal, effect};
use whisker_macro_syntax::contract;

const SOURCE: &str = include_str!("module_contract/notes.rs");
#[path = "module_contract/notes.rs"]
mod notes;
use notes::{Note, Notes, NotesSpec, Order};

struct FakeNotes {
    folder: String,
    calls: RefCell<Vec<String>>,
    order: Cell<Order>,
}

thread_local!(static DROPPED: Cell<u32> = const { Cell::new(0) });

impl NotesSpec for FakeNotes {
    fn new(_: ModuleContext<Notes>, folder: &str, _: bool) -> Result<Self, ModuleError> {
        if folder.is_empty() {
            return Err(ModuleError::Host {
                message: "no folder".into(),
            });
        }
        Ok(Self {
            folder: folder.into(),
            calls: RefCell::default(),
            order: Cell::new(Order::Newest),
        })
    }

    fn rename(&self, to: &str) {
        self.calls.borrow_mut().push(format!("rename {to}"));
    }

    fn read(&self, name: &str) -> Result<Option<String>, ModuleError> {
        Ok((name == "known").then(|| format!("{} text", self.folder)))
    }

    fn first(&self) -> Result<Note, ModuleError> {
        Ok(Note {
            title: "one".into(),
            body: None,
            pinned: true,
        })
    }

    fn sort(&self, order: Order) {
        self.order.set(order);
    }

    fn order(&self) -> Result<Order, ModuleError> {
        Ok(self.order.get())
    }
}

impl Drop for FakeNotes {
    fn drop(&mut self) {
        DROPPED.set(DROPPED.get() + 1);
    }
}

#[whisker::test]
async fn without_an_implementation_new_is_unavailable() {
    assert_eq!(Notes::new("a", true).err(), Some(ModuleError::Unavailable));
}

#[whisker::test]
async fn calls_reach_the_fake_until_the_object_ends() {
    let fakes = whisker::test::set_host::<Notes, FakeNotes>();
    let notes = Notes::new("inbox", false).unwrap();
    notes.rename("archive");
    assert_eq!(*fakes.alive()[0].calls.borrow(), ["rename archive"]);
    assert_eq!(notes.read("known"), Ok(Some("inbox text".into())));
    assert_eq!(notes.read("unknown"), Ok(None));
    assert!(notes.first().unwrap().pinned);
    notes.sort(Order::Title);
    assert_eq!(notes.order(), Ok(Order::Title));

    let copy = notes;
    notes.close();
    copy.close();
    copy.rename("ignored");
    assert_eq!(copy.read("known"), Err(ModuleError::Detached));
    assert!(fakes.alive().is_empty());
    assert_eq!(DROPPED.get(), 1);
}

#[whisker::test]
async fn a_failed_constructor_leaves_nothing_behind() {
    let fakes = whisker::test::set_host::<Notes, FakeNotes>();
    let error = Notes::new("", false).err().unwrap();
    assert_eq!(error.to_string(), "no folder");
    assert!(fakes.alive().is_empty());
}

#[whisker::test]
async fn an_object_ends_with_its_owner_and_its_id_is_not_reused() {
    let fakes = whisker::test::set_host::<Notes, FakeNotes>();
    let owner = Owner::new(None);
    let first = owner.with(|| Notes::new("first", false)).unwrap();
    owner.dispose();
    whisker::test::settled().await;
    let second = Notes::new("second", false).unwrap();
    assert_eq!(first.read("known"), Err(ModuleError::Detached));
    assert_eq!(second.read("known"), Ok(Some("second text".into())));
    assert_eq!(fakes.alive().len(), 1);
}

#[whisker::test]
async fn settled_waits_for_effects_and_tasks() {
    let source = RwSignal::new(0);
    let seen = Rc::new(Cell::new(0));
    let record = seen.clone();
    effect(move || record.set(source.get()));
    whisker::test::settled().await;
    whisker::task::spawn_local(async move {
        for _ in 0..3 {
            whisker::task::spawn_local(async {}).await.unwrap();
        }
        source.set(7);
    });
    whisker::test::settled().await;
    assert_eq!(seen.get(), 7);
}

#[whisker::test]
async fn a_test_can_wait_for_another_thread() -> Result<(), whisker::task::JoinError> {
    let value = whisker::task::spawn_blocking(|| 3).await?;
    assert_eq!(value, 3);
    Ok(())
}

#[whisker::test]
#[should_panic(expected = "from the body")]
async fn a_panic_fails_the_test() {
    panic!("from the body");
}

#[test]
#[should_panic(expected = "whisker:Notes can only be created on the UI thread")]
fn creating_outside_a_runtime_names_the_module() {
    let _ = Notes::new("a", false);
}

#[test]
fn the_generator_and_the_compiler_agree_on_the_check_value() {
    let file = syn::parse_file(SOURCE).unwrap();
    let mut data = std::collections::BTreeMap::new();
    let mut methods = None;
    for item in &file.items {
        match item {
            syn::Item::Struct(syn::ItemStruct { ident, .. })
            | syn::Item::Enum(syn::ItemEnum { ident, .. })
                if ident != "Notes" =>
            {
                data.insert(ident.to_string(), contract::parse_data(item).unwrap());
            }
            syn::Item::Trait(item) => {
                let object = syn::parse_str("Notes").unwrap();
                methods = Some(contract::parse_methods(object, item).unwrap());
            }
            _ => {}
        }
    }
    let expected = contract::check_value(&methods.unwrap().parts(), &data).unwrap();
    assert_eq!(<Notes as whisker::__module::Object>::CHECK, expected);
    assert_eq!(<Notes as whisker::__module::Object>::NAME, "whisker:Notes");
}
