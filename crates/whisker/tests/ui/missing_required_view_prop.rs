#[whisker::view]
struct Clip {}

#[whisker::methods(Clip)]
trait ClipSpec {
    #[prop]
    fn set_src(&self, src: &str);
    #[prop(default = false)]
    fn set_looping(&self, looping: bool);
}

fn main() {
    let _ = Clip::builder().looping(true).build();
}
