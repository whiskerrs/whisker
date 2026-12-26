use whisker::ModuleError;

#[whisker::data]
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub title: String,
    pub body: Option<String>,
    pub pinned: bool,
}

#[whisker::module]
pub struct Notes {}

#[whisker::methods(Notes)]
pub trait NotesSpec {
    fn new(folder: &str, shared: bool) -> Result<Self, ModuleError>;
    fn rename(&self, to: &str);
    fn read(&self, name: &str) -> Result<Option<String>, ModuleError>;
    fn first(&self) -> Result<Note, ModuleError>;
}
