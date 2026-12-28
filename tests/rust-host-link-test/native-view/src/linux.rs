use std::cell::Cell;
use std::time::Duration;

use whisker::{ModuleError, ViewContext};
use whisker_linux::LinuxView;
use whisker_linux::gtk4::{self, prelude::*};

use crate::PadSpec;

pub struct Pad(gtk4::Button);

impl PadSpec for Pad {
    fn new(context: ViewContext<super::Pad>) -> Self {
        let button = gtk4::Button::new();
        let times = Cell::new(0);
        button.connect_clicked(move |_| {
            times.set(times.get() + 1);
            context.handlers.pressed(times.get());
        });
        Self(button)
    }

    fn set_label(&self, utf8: &[u8]) {
        self.0.set_label(&String::from_utf8_lossy(utf8));
    }

    fn press(&self) {
        self.0.emit_clicked();
    }

    async fn width(&self) -> Result<f32, ModuleError> {
        whisker::time::sleep(Duration::from_millis(1)).await;
        let bounds = self.0.compute_bounds(&self.0);
        Ok(bounds.map_or(0.0, |bounds| bounds.width()))
    }
}

impl LinuxView for Pad {
    fn widget(&self) -> gtk4::Widget {
        self.0.clone().upcast()
    }
}
