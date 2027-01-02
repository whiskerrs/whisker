use whisker::ModuleError;

/// How strong the bump of [`impact`] is.
#[whisker::data]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImpactStyle {
    Light,
    Medium,
    Heavy,
}

/// The outcome [`notification`] communicates.
#[whisker::data]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationType {
    Success,
    Warning,
    Error,
}

#[whisker::module]
struct Haptics {}

#[whisker::methods(Haptics)]
trait HapticsSpec {
    fn new() -> Result<Self, ModuleError>;
    fn impact(&self, style: ImpactStyle);
    fn selection(&self);
    fn notification(&self, kind: NotificationType);
}

whisker::runtime_local! {
    static HAPTICS: Option<Haptics> = match Haptics::new() {
        Ok(haptics) => Some(haptics),
        Err(ModuleError::Unavailable) => None,
        Err(error) => panic!("haptic feedback could not start: {error}"),
    };
}

fn with_haptics(run: impl FnOnce(Haptics)) {
    if let Some(haptics) = HAPTICS.with(|haptics| *haptics) {
        run(haptics);
    }
}

/// Makes a physical bump.
///
/// Call it when a tap resolves, such as in `on_tap`. A touch that starts may
/// still become a scroll, which should not bump.
pub fn impact(style: ImpactStyle) {
    with_haptics(|haptics| haptics.impact(style));
}

/// Makes a light tick for a value that changes in steps, such as in a picker.
pub fn selection() {
    with_haptics(|haptics| haptics.selection());
}

/// Makes a longer pattern that communicates an outcome.
pub fn notification(kind: NotificationType) {
    with_haptics(|haptics| haptics.notification(kind));
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use whisker::ModuleContext;

    use super::*;

    #[derive(Default)]
    struct Recorder(RefCell<Vec<String>>);

    impl HapticsSpec for Recorder {
        fn new(_: ModuleContext<Haptics>) -> Result<Self, ModuleError> {
            Ok(Self::default())
        }

        fn impact(&self, style: ImpactStyle) {
            self.0.borrow_mut().push(format!("impact {style:?}"));
        }

        fn selection(&self) {
            self.0.borrow_mut().push("selection".into());
        }

        fn notification(&self, kind: NotificationType) {
            self.0.borrow_mut().push(format!("notification {kind:?}"));
        }
    }

    #[whisker::test]
    async fn one_object_receives_every_call() {
        let hosts = whisker::test::set_host::<Haptics, Recorder>();
        impact(ImpactStyle::Heavy);
        selection();
        notification(NotificationType::Success);
        let hosts = hosts.alive();
        assert_eq!(hosts.len(), 1);
        assert_eq!(
            *hosts[0].0.borrow(),
            ["impact Heavy", "selection", "notification Success"]
        );
    }

    #[whisker::test]
    async fn does_nothing_without_an_implementation() {
        impact(ImpactStyle::Light);
        selection();
        notification(NotificationType::Error);
    }
}
