use whisker::ModuleError;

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
pub struct Notes {}

#[whisker::methods(Notes)]
pub trait NotesSpec {
    fn new(folder: &str, shared: bool) -> Result<Self, ModuleError>;
    fn rename(&self, to: &str);
    fn read(&self, name: &str) -> Result<Option<String>, ModuleError>;
    fn first(&self) -> Result<Note, ModuleError>;
    fn sort(&self, order: Order);
    fn order(&self) -> Result<Order, ModuleError>;
    async fn load(&self, name: &str, order: Order, format: Format) -> Result<Note, ModuleError>;
}
