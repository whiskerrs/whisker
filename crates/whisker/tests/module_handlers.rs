//! What a Host tells an object through `#[whisker::handlers]`.

use std::cell::RefCell;
use std::rc::Rc;

use whisker::test::{set_host, settled};
use whisker::{Handlers, ModuleContext, ModuleError, Owner, ReadSignal, RwSignal, effect};
use whisker_engine::whisker_protocol::SurfaceId;
use whisker_engine::whisker_style::StyleEnvironment;
use whisker_runtime::{RuntimeInstance, RuntimeWakeHandle, SurfaceRuntime};

#[whisker::data]
#[derive(Clone, Debug, Default, PartialEq)]
struct Status {
    title: Option<String>,
    at: f64,
}

#[whisker::module]
struct Player {
    status: RwSignal<Status>,
    log: RwSignal<Vec<i64>>,
}

#[whisker::methods(Player)]
trait PlayerSpec {
    fn new(source: &str) -> Result<Self, ModuleError>;
    fn play(&self);
    async fn load(&self) -> Result<(), ModuleError>;
}

#[whisker::handlers]
impl Player {
    fn on_status(&self, status: Status) {
        self.status.set(status);
    }

    fn on_step(&self, step: i64) {
        assert!(step >= -1, "an unlucky step");
        let mut log = self.log.get();
        log.push(step);
        self.log.set(log);
    }

    fn on_end(&self) {
        self.close();
    }
}

struct FakePlayer {
    handlers: Handlers<Player>,
}

impl PlayerSpec for FakePlayer {
    fn new(context: ModuleContext<Player>, source: &str) -> Result<Self, ModuleError> {
        let handlers = context.handlers;
        handlers.on_status(Status {
            title: Some(source.into()),
            at: 0.0,
        });
        match source {
            "missing" => return Err(ModuleError::Unavailable),
            "empty" => {
                handlers.on_end();
                handlers.on_step(1);
            }
            "threaded" => {
                let handlers = handlers.clone();
                let steps = std::thread::spawn(move || (0..100).for_each(|n| handlers.on_step(n)));
                steps.join().unwrap();
            }
            _ => {}
        }
        Ok(Self { handlers })
    }

    fn play(&self) {
        self.handlers.on_step(-1);
    }

    async fn load(&self) -> Result<(), ModuleError> {
        self.handlers.on_step(1);
        Ok(())
    }
}

fn status(title: &str, at: f64) -> Status {
    Status {
        title: Some(title.into()),
        at,
    }
}

#[whisker::test]
async fn what_the_constructor_sent_is_there_when_new_returns() {
    set_host::<Player, FakePlayer>();
    let player = Player::new("threaded").unwrap();
    assert_eq!(player.status.get(), status("threaded", 0.0));
    assert_eq!(player.log.get(), (0..100).collect::<Vec<_>>());
}

#[whisker::test]
async fn a_handler_does_not_subscribe_the_code_that_calls_new() {
    let fakes = set_host::<Player, FakePlayer>();
    let runs = Rc::new(RefCell::new(0));
    let count = runs.clone();
    effect(move || {
        *count.borrow_mut() += 1;
        Player::new("threaded").unwrap();
    });
    settled().await;
    fakes.alive()[0].handlers.on_step(1);
    settled().await;
    assert_eq!(*runs.borrow(), 1);
}

#[whisker::test]
async fn notifications_run_after_the_current_work_in_the_order_they_were_sent() {
    let fakes = set_host::<Player, FakePlayer>();
    let player = Player::new("a").unwrap();
    let updates = Rc::new(RefCell::new(Vec::new()));
    let seen = updates.clone();
    effect(move || seen.borrow_mut().push(player.log.get().len()));
    settled().await;

    player.play();
    assert!(
        player.log.get().is_empty(),
        "a notification never runs inside a call"
    );
    let handlers = fakes.alive()[0].handlers.clone();
    let sent = whisker::task::spawn_blocking(move || {
        for step in 0..500 {
            handlers.on_step(step);
        }
    });
    sent.await.unwrap();
    settled().await;
    assert_eq!(player.log.get(), (-1..500).collect::<Vec<_>>());

    updates.borrow_mut().clear();
    let handlers = &fakes.alive()[0].handlers;
    for step in 0..500 {
        handlers.on_step(step);
    }
    settled().await;
    assert_eq!(*updates.borrow(), [1001], "one update for all of them");
}

#[whisker::test]
async fn a_completion_keeps_its_place_among_notifications() {
    let fakes = set_host::<Player, FakePlayer>();
    let player = Player::new("a").unwrap();
    let handlers = fakes.alive()[0].handlers.clone();
    let seen = whisker::task::spawn_local(async move {
        player.load().await.unwrap();
        player.log.get()
    });
    // Runs after the body has finished and before the task goes on.
    whisker::task::spawn_local(async move { handlers.on_step(2) });
    assert_eq!(seen.await.unwrap(), [1]);
    settled().await;
    assert_eq!(player.log.get(), [1, 2]);
}

#[whisker::test]
async fn what_was_sent_before_the_end_arrives_while_the_creator_is_alive() {
    let fakes = set_host::<Player, FakePlayer>();
    let owner = Owner::new(None);
    let player = owner.with(|| Player::new("a").unwrap());
    let handlers = fakes.alive()[0].handlers.clone();
    handlers.on_status(status("a", 1.0));
    settled().await;
    handlers.on_status(status("a", 2.0));
    player.close();
    handlers.on_status(status("a", 3.0));
    settled().await;
    assert_eq!(player.status.get(), status("a", 2.0), "sent before the end");

    let player = owner.with(|| Player::new("b").unwrap());
    fakes.alive()[0].handlers.on_step(1);
    player.close();
    owner.dispose();
    handlers.on_end();
    settled().await;
}

#[whisker::test]
async fn a_handler_can_close_its_object() {
    let fakes = set_host::<Player, FakePlayer>();
    let closed_early = Player::new("empty").unwrap();
    assert!(fakes.alive().is_empty());
    assert_eq!(closed_early.status.get(), status("empty", 0.0));
    assert_eq!(closed_early.log.get(), [1]);

    let player = Player::new("a").unwrap();
    let fake = fakes.alive().remove(0);
    fake.handlers.on_end();
    fake.handlers.on_step(1);
    settled().await;
    assert!(fakes.alive().is_empty());
    assert_eq!(player.log.get(), [1]);
    fake.handlers.on_step(2);
    settled().await;
    assert_eq!(player.log.get(), [1]);
}

#[whisker::test]
async fn a_failed_constructor_drops_what_it_sent() {
    set_host::<Player, FakePlayer>();
    assert_eq!(Player::new("missing").err(), Some(ModuleError::Unavailable));
    assert_eq!(Player::new("a").unwrap().status.get(), status("a", 0.0));
}

#[whisker::test]
async fn a_panic_reaches_the_boundary_around_the_creator_and_the_rest_still_run() {
    let fakes = set_host::<Player, FakePlayer>();
    let caught = Rc::new(RefCell::new(Vec::new()));
    let sink = caught.clone();
    let player = Owner::new(None).with(|| {
        whisker::error::set_error_boundary(move |error| sink.borrow_mut().push(error.message));
        Owner::new(None).with(|| Player::new("a").unwrap())
    });
    let handlers = &fakes.alive()[0].handlers;
    for step in [12, -13, 14] {
        handlers.on_step(step);
    }
    settled().await;
    assert_eq!(player.log.get(), [12, 14]);
    assert_eq!(caught.borrow().len(), 1);
    assert!(caught.borrow()[0].contains("an unlucky step"));
}

#[whisker::test]
#[should_panic(expected = "an unlucky step")]
async fn a_panic_without_a_boundary_stops_the_app() {
    let fakes = set_host::<Player, FakePlayer>();
    let _player = Player::new("a").unwrap();
    fakes.alive()[0].handlers.on_step(-13);
    settled().await;
}

whisker::window_local! {
    static STATUS: ReadSignal<Status> = match Player::new("window") {
        Ok(player) => player.status.read_only(),
        Err(_) => RwSignal::new(Status::default()).read_only(),
    };
}

fn shared_status() -> ReadSignal<Status> {
    STATUS.with(|status| *status)
}

#[whisker::test]
async fn a_window_local_object_outlives_the_component_that_used_it_first() {
    let fakes = set_host::<Player, FakePlayer>();
    let component = Owner::new(None);
    let first = component.with(shared_status);
    component.dispose();
    fakes.alive()[0].handlers.on_status(status("window", 5.0));
    settled().await;
    assert_eq!(first.get(), status("window", 5.0));
    assert_eq!(shared_status().get(), status("window", 5.0));
    assert_eq!(fakes.alive().len(), 1);
}

#[whisker::test]
async fn without_an_implementation_the_value_is_the_default() {
    assert_eq!(shared_status().get(), Status::default());
}

#[test]
fn each_runtime_receives_only_its_own_notifications() {
    let runtimes = [(); 2].map(|_| {
        let environment = StyleEnvironment::new(320.0, 480.0, 1.0, 14.0);
        RuntimeInstance::new(
            SurfaceRuntime::new(SurfaceId::new(1).unwrap(), environment),
            RuntimeWakeHandle::new(|| {}),
        )
    });
    let [first, second] = runtimes.each_ref().map(|runtime| {
        runtime.run(|| {
            let fakes = set_host::<Player, FakePlayer>();
            let status = shared_status();
            (status, fakes.alive().remove(0).handlers.clone())
        })
    });
    let [a, b] = runtimes;
    let at = |runtime: &RuntimeInstance, status: ReadSignal<Status>| {
        runtime.run(|| {
            whisker_runtime::drain_runtime_dispatches();
            status.get().at
        })
    };
    second.1.on_status(status("b", 2.0));
    first.1.on_status(status("a", 1.0));
    assert_eq!((at(&a, first.0), at(&b, second.0)), (1.0, 2.0));

    b.run(|| first.1.on_status(status("a", 3.0)));
    second.1.on_status(status("b", 4.0));
    drop(a);
    first.1.on_status(status("a", 5.0));
    assert_eq!(at(&b, second.0), 4.0);
}
