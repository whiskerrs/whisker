use std::collections::BTreeMap;

use whisker::{ModuleError, RwSignal};

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub title: String,
    pub body: Option<String>,
    pub pinned: bool,
}

#[whisker::data]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    Newest,
    Title,
}

#[whisker::data]
#[derive(Debug, PartialEq)]
pub enum Format {
    Plain,
}

#[whisker::module]
pub struct Notes {
    /// The last note the Host reported.
    pub latest: RwSignal<Option<Note>>,
    pub changes: RwSignal<i64>,
}

#[whisker::methods(Notes)]
pub trait NotesSpec {
    fn new(folder: &str, shared: bool) -> Result<Self, ModuleError>;
    fn rename(&self, to: &str);
    fn read(&self, name: &str) -> Result<Option<String>, ModuleError>;
    fn first(&self) -> Result<Note, ModuleError>;
    fn sort(&self, order: Order);
    fn order(&self) -> Result<Order, ModuleError>;
    fn scale(&self, by: f32, times: i32) -> Result<f64, ModuleError>;
    fn seek(&self, to: i64) -> Result<i64, ModuleError>;
    fn width(&self) -> Result<Option<f64>, ModuleError>;
    fn last(&self) -> Result<Option<Note>, ModuleError>;
    fn tag(&self, tags: Vec<String>, notes: Vec<Note>, widths: BTreeMap<String, Option<f32>>);
    fn attach(&self, name: &str, bytes: &[u8]) -> Result<i64, ModuleError>;
    async fn load(&self, name: &str, order: Order, format: Format) -> Result<Note, ModuleError>;
}

#[whisker::handlers]
impl Notes {
    fn on_change(&self, note: Option<Note>, order: Order) {
        if order == Order::Title {
            self.close();
        }
        self.changes.set(self.changes.get() + 1);
        self.latest.set(note);
    }

    fn on_reset(&self) {
        self.changes.set(0);
    }

    fn on_moved(&self, at: f64, by: f32, line: i32, id: i64) {
        assert!(at.is_finite(), "moved to nowhere");
        self.changes
            .set(at as i64 + by as i64 + i64::from(line) + id);
    }
}
