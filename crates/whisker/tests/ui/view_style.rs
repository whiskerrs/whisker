use whisker::prelude::*;

#[whisker::view]
struct Label {}

#[whisker::methods(Label)]
trait LabelSpec {
    #[prop(style)]
    fn set_color(&self, color: Color);
}

fn main() {
    let _ = Label::builder().color(Color::rgb(0, 0, 0)).build();
}
