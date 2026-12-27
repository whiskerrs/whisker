use whisker::ElementRef;

#[whisker::view]
struct Clip {}

#[whisker::methods(Clip)]
trait ClipSpec {
    #[prop]
    fn set_src(&self, src: &str);
    fn play(&self);
}

#[whisker::view]
struct Photo {}

#[whisker::methods(Photo)]
trait PhotoSpec {}

fn main() {
    let clip = ElementRef::<Clip>::new();
    clip.play();
    clip.set_src("a");
    let _ = Photo::builder().element_ref(clip).build();
}
