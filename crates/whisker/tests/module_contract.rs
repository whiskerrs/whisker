use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use futures_channel::oneshot;
use whisker::{ModuleContext, ModuleError, Owner, RwSignal, effect};
use whisker_macro_syntax::contract;

const SOURCE: &str = include_str!("module_contract/notes.rs");
#[path = "module_contract/notes.rs"]
mod notes;
use notes::{Format, Note, Notes, NotesSpec, Order};

struct FakeNotes {
    folder: String,
    answers: RefCell<Vec<oneshot::Sender<bool>>>,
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
            answers: RefCell::default(),
            calls: RefCell::default(),
            order: Cell::new(Order::Newest),
        })
    }

    fn rename(&self, to: &str) {
        self.calls.borrow_mut().push(format!("rename {to}"));
    }

    fn tag(&self, tags: Vec<String>, notes: Vec<Note>, widths: BTreeMap<String, Option<f32>>) {
        let call = format!("tag {tags:?} {} {widths:?}", notes.len());
        self.calls.borrow_mut().push(call);
    }

    fn read(&self, name: &str) -> Result<Option<String>, ModuleError> {
        Ok((name == "known").then(|| format!("{} text", self.folder)))
    }

    fn width(&self) -> Result<Option<f64>, ModuleError> {
        Ok(Some(1.5))
    }

    fn last(&self) -> Result<Option<Note>, ModuleError> {
        Ok(None)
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

    fn scale(&self, by: f32, times: i32) -> Result<f64, ModuleError> {
        Ok(f64::from(by) * f64::from(times))
    }

    fn seek(&self, to: i64) -> Result<i64, ModuleError> {
        Ok(to)
    }

    fn attach(&self, name: &str, bytes: &[u8]) -> Result<i64, ModuleError> {
        self.calls.borrow_mut().push(format!("attach {name}"));
        Ok(bytes.iter().map(|byte| i64::from(*byte)).sum())
    }

    async fn load(&self, name: &str, order: Order, _: Format) -> Result<Note, ModuleError> {
        self.calls.borrow_mut().push(format!("load {name}"));
        let (sender, receiver) = oneshot::channel();
        self.answers.borrow_mut().push(sender);
        let pinned = receiver.await.map_err(|_| ModuleError::Host {
            message: "no answer".into(),
        })?;
        self.order.set(order);
        Ok(Note {
            title: name.into(),
            body: Some(self.folder.clone()),
            pinned,
        })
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
    let widths = BTreeMap::from([("é".into(), None), ("b".into(), Some(0.5))]);
    notes.tag(vec!["a".into()], Vec::new(), widths);
    assert_eq!(
        *fakes.alive()[0].calls.borrow(),
        [
            "rename archive",
            r#"tag ["a"] 0 {"b": Some(0.5), "é": None}"#
        ]
    );
    assert_eq!(notes.attach("a", &[1, 255]), Ok(256));
    assert_eq!(notes.read("known"), Ok(Some("inbox text".into())));
    assert_eq!(notes.read("unknown"), Ok(None));
    assert!(notes.first().unwrap().pinned);
    assert_eq!(notes.width(), Ok(Some(1.5)));
    assert_eq!(notes.last(), Ok(None));
    notes.sort(Order::Title);
    assert_eq!(notes.order(), Ok(Order::Title));
    assert_eq!(notes.scale(0.5, -3), Ok(-1.5));
    assert_eq!(notes.seek(i64::MIN), Ok(i64::MIN));

    let copy = notes;
    notes.close();
    copy.close();
    copy.rename("ignored");
    assert_eq!(copy.read("known"), Err(ModuleError::Detached));
    assert!(fakes.alive().is_empty());
    assert_eq!(DROPPED.get(), 1);
}

#[whisker::test]
async fn an_async_method_starts_when_it_is_awaited_and_outlives_close() {
    DROPPED.set(0);
    let fakes = whisker::test::set_host::<Notes, FakeNotes>();
    let notes = Notes::new("inbox", false).unwrap();
    let fake = fakes.alive().remove(0);
    let call = notes.load("first", Order::Title, Format::Plain);
    assert!(fake.calls.borrow().is_empty());
    let task = whisker::task::spawn_local(async move {
        notes.load("second", Order::Title, Format::Plain).await
    });
    drop(call);
    whisker::test::settled().await;
    assert_eq!(*fake.calls.borrow(), ["load second"]);

    let answer = fake.answers.borrow_mut().remove(0);
    drop(fake);
    notes.close();
    assert_eq!(DROPPED.get(), 0);
    answer.send(true).unwrap();
    let note = task.await.unwrap().unwrap();
    assert_eq!((note.title.as_str(), note.pinned), ("second", true));
    assert_eq!(DROPPED.get(), 1);
    assert_eq!(
        notes.load("third", Order::Title, Format::Plain).await,
        Err(ModuleError::Detached)
    );
}

#[whisker::test]
async fn aborting_a_task_drops_the_async_method() {
    let fakes = whisker::test::set_host::<Notes, FakeNotes>();
    let notes = Notes::new("inbox", false).unwrap();
    let task =
        whisker::task::spawn_local(
            async move { notes.load("a", Order::Title, Format::Plain).await },
        );
    whisker::test::settled().await;
    let fake = fakes.alive().remove(0);
    let answer = fake.answers.borrow_mut().remove(0);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(answer.is_canceled());
    assert_eq!(notes.order(), Ok(Order::Newest));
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
    let mut handlers = None;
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
            syn::Item::Impl(item) => handlers = Some(contract::parse_handlers(item).unwrap()),
            _ => {}
        }
    }
    let handlers = handlers.expect("Notes has handlers");
    let expected = contract::object_check(&methods.unwrap(), Some(&handlers), &data).unwrap();
    assert_eq!(<Notes as whisker::__module::Object>::CHECK, expected);
    assert_eq!(<Notes as whisker::__module::Object>::NAME, "whisker:Notes");
}
