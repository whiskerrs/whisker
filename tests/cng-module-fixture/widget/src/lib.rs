//! Only the generator reads this contract. The feature is never on, so the crate needs no `whisker`.

#[cfg(feature = "contract")]
#[whisker::module]
pub struct Widget {}

#[cfg(feature = "contract")]
#[whisker::methods(Widget)]
trait WidgetSpec {
    fn new() -> Result<Self, ModuleError>;
}
