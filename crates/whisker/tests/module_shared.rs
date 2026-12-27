//! Objects that outlive their creator through `Shared`, and objects that the Host ends.

use std::cell::RefCell;
use std::rc::Rc;

use whisker::test::{Fakes, set_host, settled};
use whisker::{
    Handlers, ModuleContext, ModuleError, Owner, RwSignal, Shared, effect, on_cleanup,
    provide_context, use_context,
};
use whisker_runtime::{RuntimeContext, RuntimeWakeHandle};

#[whisker::module]
struct Photo {
    size: RwSignal<i64>,
    context: RwSignal<Option<i64>>,
}

#[whisker::methods(Photo)]
trait PhotoSpec {
    fn new(at_end: &str) -> Result<Self, ModuleError>;
    fn width(&self) -> Result<i64, ModuleError>;
    async fn pixels(&self, name: &str) -> Result<i64, ModuleError>;
}

#[whisker::handlers]
impl Photo {
    fn on_size(&self, size: i64) {
        assert!(size >= 0, "a negative size");
        self.size.set(size);
        if size == SHARES_ITSELF {
            assert_eq!(self.shared().get().width(), Ok(7));
        }
        self.context.set(use_context::<i64>());
    }
}

const SHARES_ITSELF: i64 = 1234;

thread_local!(static CLOSED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

struct FakePhoto {
    handlers: Handlers<Photo>,
    name: String,
}

impl PhotoSpec for FakePhoto {
    fn new(context: ModuleContext<Photo>, name: &str) -> Result<Self, ModuleError> {
        if name == "ended" {
            context.handlers.on_size(1);
            context.handlers.end();
            context.handlers.on_size(2);
        }
        Ok(Self {
            handlers: context.handlers,
            name: name.into(),
        })
    }

    fn width(&self) -> Result<i64, ModuleError> {
        Ok(7)
    }

    async fn pixels(&self, name: &str) -> Result<i64, ModuleError> {
        if name == "slow" {
            std::future::pending::<()>().await;
        }
        Ok(49)
    }
}

impl Drop for FakePhoto {
    fn drop(&mut self) {
        CLOSED.with_borrow_mut(|closed| closed.push(self.name.clone()));
    }
}

fn closed() -> Vec<String> {
    CLOSED.with_borrow(Clone::clone)
}

fn photo(owner: Owner, name: &str) -> Photo {
    owner.with(|| Photo::new(name).unwrap())
}

fn handlers(fakes: &Fakes<FakePhoto>) -> Handlers<Photo> {
    fakes.alive()[0].handlers.clone()
}

#[whisker::test]
async fn it_stays_until_the_last_component_that_uses_it_is_gone() {
    let fakes = set_host::<Photo, FakePhoto>();
    let (camera, album) = (Owner::new(None), Owner::new(None));
    let taken = photo(camera, "a");
    let shared = taken.shared();
    let again = taken.shared();
    let sent = handlers(&fakes);
    sent.on_size(1);
    camera.dispose();
    settled().await;
    assert_eq!(taken.width(), Ok(7));
    assert_eq!(taken.size.get(), 1, "sent while the creator was alive");

    let shown = album.with(|| shared.get());
    album.with(|| shared.get());
    sent.on_size(2);
    settled().await;
    assert_eq!(shown.size.get(), 2);
    drop(shared);
    drop(again);
    assert_eq!(shown.width(), Ok(7));
    assert!(closed().is_empty());
    album.dispose();
    settled().await;
    assert_eq!(closed(), ["a"]);
    assert_eq!(shown.width(), Err(ModuleError::Detached));
}

#[whisker::test]
async fn a_signal_can_hold_and_drop_shared_objects() {
    set_host::<Photo, FakePhoto>();
    let library = Owner::new(None);
    let photos = library.with(|| RwSignal::new(Vec::<Shared<Photo>>::new()));
    for name in ["a", "b", "c"] {
        let camera = Owner::new(None);
        let taken = photo(camera, name);
        photos.update(|list| list.push(taken.shared()));
        camera.dispose();
    }
    settled().await;
    assert!(closed().is_empty());
    photos.update(|list| drop(list.remove(1)));
    settled().await;
    assert_eq!(closed(), ["b"]);
    let page = Owner::new(None);
    let shown = page.with(|| photos.get()[0].get());
    library.dispose();
    settled().await;
    assert_eq!(closed(), ["b", "c"]);
    assert_eq!(shown.width(), Ok(7));
    page.dispose();
    settled().await;
    assert_eq!(closed(), ["b", "c", "a"]);
}

#[whisker::test]
async fn a_handler_that_uses_its_own_object_does_not_keep_it() {
    let fakes = set_host::<Photo, FakePhoto>();
    let camera = Owner::new(None);
    let taken = photo(camera, "a");
    handlers(&fakes).on_size(SHARES_ITSELF);
    settled().await;
    assert_eq!(taken.size.get(), SHARES_ITSELF);
    camera.dispose();
    settled().await;
    assert_eq!(closed(), ["a"]);
}

#[whisker::test]
async fn the_last_shared_ends_it_when_no_component_uses_it() {
    set_host::<Photo, FakePhoto>();
    let camera = Owner::new(None);
    let shared = photo(camera, "a").shared();
    let other = shared.clone();
    camera.dispose();
    settled().await;
    drop(shared);
    assert!(closed().is_empty());
    drop(other);
    assert_eq!(closed(), ["a"]);
}

#[whisker::test]
async fn without_a_shared_left_it_ends_with_its_creator() {
    set_host::<Photo, FakePhoto>();
    let camera = Owner::new(None);
    let taken = photo(camera, "a");
    drop(taken.shared());
    assert_eq!(taken.width(), Ok(7));
    let shared = taken.shared();
    let read = Rc::new(RefCell::new(None));
    let seen = read.clone();
    camera
        .with(|| on_cleanup(move || *seen.borrow_mut() = Some((taken.size.get(), taken.width()))));
    drop(shared);
    camera.dispose();
    settled().await;
    assert_eq!(*read.borrow(), Some((0, Ok(7))));
    assert_eq!(closed(), ["a"]);
}

#[whisker::test]
async fn it_can_be_handed_over_by_code_that_has_just_closed_its_page() {
    let fakes = set_host::<Photo, FakePhoto>();
    let page = Owner::new(None);
    let taken = photo(page, "a");
    let album = Rc::new(RefCell::new(Vec::<Shared<Photo>>::new()));
    let kept = album.clone();
    // The page is only marked until the effect returns.
    effect(move || {
        page.dispose();
        kept.borrow_mut().push(taken.shared());
    });
    settled().await;
    assert!(!page.is_alive());
    handlers(&fakes).on_size(3);
    settled().await;
    assert_eq!(taken.size.get(), 3);
    album.borrow_mut().clear();
    assert_eq!(closed(), ["a"]);
}

#[whisker::test]
async fn closing_it_takes_effect_in_spite_of_a_shared() {
    let fakes = set_host::<Photo, FakePhoto>();
    let camera = Owner::new(None);
    let shared = photo(camera, "a").shared();
    let sent = handlers(&fakes);
    sent.on_size(4);
    shared.get().close();
    assert_eq!(closed(), ["a"]);
    camera.dispose();
    settled().await;
    assert_eq!(shared.get().size.get(), 4, "sent before the end");
    assert_eq!(shared.get().width(), Err(ModuleError::Detached));
    let ended = photo(Owner::new(None), "b");
    ended.close();
    assert_eq!(ended.shared().get().size.get(), 0);
    drop(shared);
    assert_eq!(closed(), ["a", "b"]);
}

#[whisker::test]
async fn sharing_keeps_the_context_and_the_error_boundary_of_the_creator() {
    let fakes = set_host::<Photo, FakePhoto>();
    let caught = Rc::new(RefCell::new(Vec::new()));
    let sink = caught.clone();
    let camera = Owner::new(None);
    let taken = camera.with(|| {
        whisker::error::set_error_boundary(move |error| sink.borrow_mut().push(error.message));
        provide_context(5_i64);
        Photo::new("a").unwrap()
    });
    let _shared = taken.shared();
    handlers(&fakes).on_size(1);
    handlers(&fakes).on_size(-1);
    settled().await;
    assert_eq!(taken.context.get(), Some(5));
    assert_eq!(caught.borrow().len(), 1);
}

#[test]
fn it_ends_with_its_runtime() {
    let runtimes = [(); 2].map(|_| RuntimeContext::new(RuntimeWakeHandle::new(|| {})));
    let create = |runtime: usize, name: &str| {
        runtimes[runtime].enter(|| {
            set_host::<Photo, FakePhoto>();
            photo(Owner::new(None), name).shared()
        })
    };
    let (kept, other) = (create(0, "kept"), create(1, "other"));
    runtimes[0].shutdown();
    assert_eq!(closed(), ["kept"]);
    runtimes[1].enter(|| {
        drop(kept);
        whisker_runtime::drain_runtime_dispatches();
        assert!(other.get().width().is_ok());
    });
    runtimes[1].shutdown();
    drop(other);
    assert_eq!(closed(), ["kept", "other"]);
}

#[test]
fn the_last_one_can_be_dropped_outside_the_runtime() {
    let runtime = RuntimeContext::new(RuntimeWakeHandle::new(|| {}));
    let shared = runtime.enter(|| {
        set_host::<Photo, FakePhoto>();
        let camera = Owner::new(None);
        let shared = photo(camera, "a").shared();
        camera.dispose();
        shared
    });
    RuntimeContext::new(RuntimeWakeHandle::new(|| {})).enter(|| drop(shared));
    assert!(closed().is_empty());
    runtime.enter(whisker_runtime::drain_runtime_dispatches);
    assert_eq!(closed(), ["a"]);
    runtime.shutdown();
}

#[whisker::test]
async fn the_host_ends_it_after_what_it_sent_before() {
    let fakes = set_host::<Photo, FakePhoto>();
    let taken = photo(Owner::new(None), "a");
    let sent = handlers(&fakes);
    let sending = whisker::task::spawn_blocking(move || {
        for size in 0..100 {
            sent.on_size(size);
        }
        sent.end();
        sent.on_size(1000);
        sent.end();
    });
    sending.await.unwrap();
    settled().await;
    assert_eq!(taken.size.get(), 99);
    assert_eq!(taken.width(), Err(ModuleError::Detached));
    assert_eq!(closed(), ["a"]);
    taken.close();
    assert_eq!(closed(), ["a"]);
}

#[whisker::test]
async fn both_sides_can_end_it_at_once() {
    let fakes = set_host::<Photo, FakePhoto>();
    let taken = photo(Owner::new(None), "a");
    let sent = handlers(&fakes);
    sent.on_size(1);
    sent.end();
    taken.close();
    settled().await;
    assert_eq!(taken.size.get(), 1);
    assert_eq!(closed(), ["a"]);
}

#[whisker::test]
async fn an_object_ended_by_its_constructor_is_returned_ended() {
    set_host::<Photo, FakePhoto>();
    let taken = photo(Owner::new(None), "ended");
    assert_eq!(taken.size.get(), 1);
    assert_eq!(taken.width(), Err(ModuleError::Detached));
    settled().await;
    assert_eq!(taken.size.get(), 1);
    assert_eq!(closed(), ["ended"]);
}

#[whisker::test]
async fn a_running_call_waits_for_close_and_is_cancelled_by_the_host() {
    let fakes = set_host::<Photo, FakePhoto>();
    let taken = photo(Owner::new(None), "a");
    let slow = whisker::task::spawn_local(async move { taken.pixels("slow").await });
    settled().await;
    taken.close();
    settled().await;
    assert!(closed().is_empty(), "the call still uses it");
    slow.abort();
    settled().await;
    assert_eq!(closed(), ["a"]);

    let taken = photo(Owner::new(None), "b");
    let slow = whisker::task::spawn_local(async move { taken.pixels("slow").await });
    settled().await;
    handlers(&fakes).end();
    assert_eq!(slow.await.unwrap(), Err(ModuleError::Detached));
    settled().await;
    assert_eq!(closed(), ["a", "b"]);
    assert_eq!(taken.pixels("").await, Err(ModuleError::Detached));
}
