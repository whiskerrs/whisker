//! A View whose implementation for Linux is in the crate of its contract.

use whisker::{EventCallback, ModuleError};

#[cfg(all(target_os = "linux", feature = "gtk"))]
mod linux;

#[whisker::view]
pub struct Pad {
    on_press: EventCallback<i64>,
}

#[whisker::methods(Pad)]
pub trait PadSpec {
    #[prop]
    fn set_label(&self, utf8: &[u8]);
    fn press(&self);
    async fn width(&self) -> Result<f32, ModuleError>;
}

#[whisker::handlers]
impl Pad {
    fn pressed(&self, times: i64) {
        self.on_press.run(times);
    }
}
