// Without this, the paths in the errors depend on the version of rustc.
extern crate whisker_runtime;

use whisker::ModuleError;

#[whisker::data]
enum Fill {
    Plain,
    Scaled(f64),
}

#[whisker::view]
struct Photo {}

#[whisker::methods(Photo)]
trait PhotoSpec {
    #[prop]
    fn set_fill(&self, fill: Fill);
}

#[whisker::data]
enum LoadError {
    Missing,
}

#[whisker::module]
struct Album {}

#[whisker::methods(Album)]
trait AlbumSpec {
    fn new() -> Result<Self, ModuleError>;
    fn load(&self) -> Result<(), LoadError>;
}

fn main() {}
