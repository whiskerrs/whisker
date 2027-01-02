#[whisker::view(children)]
struct Card {}

#[whisker::methods(Card)]
trait CardSpec {
    #[measure]
    fn measure(space: MeasureSpace) -> Size;
}

#[whisker::view(children = [Card])]
struct Cards {}

#[whisker::view(child)]
struct Frame {}

#[whisker::view]
struct Leaf {}

#[whisker::methods(Leaf)]
trait LeafSpec {}

fn main() {
    let _ = whisker::render! { Leaf { Leaf() } };
}
