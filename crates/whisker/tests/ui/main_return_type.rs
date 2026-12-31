// Without this, the paths in the errors depend on the version of rustc.
extern crate whisker_runtime;

#[whisker::main]
fn app() -> u32 {
    0
}

fn main() {}
