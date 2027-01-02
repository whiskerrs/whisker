use whisker::ElementRef;

#[whisker::view]
struct Clip {}

#[whisker::methods(Clip)]
trait ClipSpec {}

#[whisker::view]
struct Photo {}

#[whisker::methods(Photo)]
trait PhotoSpec {}

fn main() {
    let clip = ElementRef::<Clip>::new();
    let _ = Photo::builder().element_ref(clip).build();
}
