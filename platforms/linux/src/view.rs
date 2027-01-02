use gtk4 as gtk;

/// Content object of one mounted module view.
pub trait LinuxView: 'static {
    /// GTK widget placed in the node's content box.
    fn widget(&self) -> gtk::Widget;
}

impl LinuxView for gtk::Widget {
    fn widget(&self) -> gtk::Widget {
        self.clone()
    }
}
