//! Keyboard focus handling across navigations — a faithful port of
//! React Navigation's Stack Navigator `useKeyboardManager`
//! (`@react-navigation/stack`, `utils/useKeyboardManager`).
//!
//! ## Why not a global dismiss
//!
//! `whisker_keyboard::dismiss` takes the focus from whichever input has it,
//! which can be one that the entered screen focused itself. It also does not
//! tell which field to restore when a gesture is cancelled.
//!
//! The registry in [`whisker::focus`] knows that field, and we blur or
//! refocus exactly this one. Blurring a field that has since unmounted is a
//! no-op.
//!
//! ## The three hooks (named after the RN originals)
//!
//! - [`on_page_change_start`] — a back gesture began. Blur the focused
//!   field and remember it, so a cancelled gesture can restore it.
//! - [`on_page_change_cancel`] — the gesture was released below the
//!   commit threshold. Refocus the remembered field. If the whole
//!   interaction was shorter than [`KEYBOARD_FLASH_GUARD`], defer the
//!   refocus: the platform force-hides the keyboard for a beat after an
//!   interactive dismiss begins, so an immediate refocus would only
//!   flash it.
//! - [`on_page_change_confirm`] — a navigation committed. For a
//!   programmatic verb, blur whatever is focused (targeted). For a
//!   committed gesture, the remembered field stays blurred.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use whisker::focus::{Focused, focused};
use whisker::task::spawn_local;

/// Below this interaction length, defer a cancel's refocus to dodge the
/// keyboard-dismiss tail. Matches RN's 100ms guard.
const KEYBOARD_FLASH_GUARD: Duration = Duration::from_millis(100);

whisker::runtime_local! {
    static GENERATION: Cell<u64> = Cell::new(0);
    /// The field focused when the current back gesture began — restored
    /// on cancel, dropped on commit.
    static REMEMBERED: RefCell<Option<Focused>> = RefCell::new(None);
    /// When that gesture began, for the flash guard.
    static STARTED_AT: Cell<Option<Instant>> = Cell::new(None);
}

/// A back gesture began: blur the currently-focused field and remember it
/// so [`on_page_change_cancel`] can put it back. (RN `onPageChangeStart`.)
pub(crate) fn on_page_change_start() {
    // A second call within one gesture would replace the remembered field
    // with `None`.
    if STARTED_AT.with(|s| s.get().is_some()) {
        return;
    }
    GENERATION.with(|generation| generation.set(generation.get().wrapping_add(1)));
    let current = focused();
    STARTED_AT.with(|s| s.set(Some(Instant::now())));
    if let Some(field) = &current {
        field.blur();
    }
    REMEMBERED.with(|r| r.replace(current));
}

/// The gesture was cancelled: refocus the remembered field, deferring
/// briefly for a too-fast interaction so the keyboard doesn't flash.
/// (RN `onPageChangeCancel`.)
pub(crate) fn on_page_change_cancel() {
    let elapsed = STARTED_AT
        .with(Cell::take)
        .map(|t| t.elapsed())
        .unwrap_or(KEYBOARD_FLASH_GUARD);
    let Some(field) = REMEMBERED.with(RefCell::take) else {
        return;
    };
    if elapsed >= KEYBOARD_FLASH_GUARD {
        field.focus();
    } else {
        let wait = KEYBOARD_FLASH_GUARD - elapsed;
        let generation = GENERATION.with(Cell::get);
        spawn_local(async move {
            whisker::time::sleep(wait).await;
            if GENERATION.with(Cell::get) == generation {
                field.focus();
            }
        });
    }
}

/// A navigation committed. `gesture` marks an interactive back gesture
/// (vs a programmatic verb). (RN `onPageChangeConfirm` with `closing`
/// always true here — the verb already happened.)
pub(crate) fn on_page_change_confirm(gesture: bool) {
    GENERATION.with(|generation| generation.set(generation.get().wrapping_add(1)));
    STARTED_AT.with(|started| started.set(None));
    let remembered = REMEMBERED.with(RefCell::take);
    if gesture {
        // The interactive back committed. The field captured at gesture
        // start stays blurred; just release it.
        if let Some(field) = remembered {
            field.blur();
        }
    } else {
        // Programmatic navigation: blur the currently-focused field, if
        // any. Targeted, so a late-landing blur hits only the departing
        // field — never the incoming screen's freshly-focused input.
        if let Some(field) = focused() {
            field.blur();
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use whisker::focus::{Focusable, note_focused};
    use whisker::prelude::*;
    use whisker::runtime::{RuntimeContext, RuntimeWakeHandle};
    use whisker::test::{Fakes, mount, set_host, settled};
    use whisker::{Owner, ViewContext};

    #[whisker::view]
    pub struct FieldView {}

    #[whisker::methods(FieldView)]
    pub trait FieldViewSpec {
        fn focus(&self);
        fn blur(&self);
    }

    struct FakeField(RefCell<Vec<&'static str>>);

    impl FieldViewSpec for FakeField {
        fn new(_: ViewContext<FieldView>) -> Self {
            Self(RefCell::default())
        }

        fn focus(&self) {
            self.0.borrow_mut().push("focus");
        }

        fn blur(&self) {
            self.0.borrow_mut().push("blur");
        }
    }

    #[derive(Clone, Copy, Default)]
    pub struct Field {
        view: ElementRef<FieldView>,
    }

    impl Focusable for Field {
        fn focus(&self) {
            self.view.focus();
        }

        fn blur(&self) {
            self.view.blur();
        }
    }

    #[component]
    pub fn field(element_ref: ElementRef<Field>) -> Element {
        render! { FieldView(element_ref: element_ref.view) }
    }

    async fn calls(fakes: &Fakes<FakeField>) -> Vec<Vec<&'static str>> {
        settled().await;
        fakes.alive().iter().map(|fake| fake.0.take()).collect()
    }

    async fn two_fields() -> (Fakes<FakeField>, [ElementRef<Field>; 2]) {
        let fakes = set_host::<FieldView, FakeField>();
        let fields = [ElementRef::<Field>::new(), ElementRef::<Field>::new()];
        let [leaving, entering] = fields;
        mount(render! { View { Field(element_ref: leaving) Field(element_ref: entering) } });
        settled().await;
        note_focused(leaving);
        (fakes, fields)
    }

    fn end_flash_guard() {
        STARTED_AT.with(|s| s.set(Some(Instant::now() - KEYBOARD_FLASH_GUARD)));
    }

    #[whisker::test]
    async fn a_navigation_blurs_only_the_field_that_had_the_focus() {
        let (fakes, [_, entering]) = two_fields().await;
        on_page_change_confirm(false);
        note_focused(entering);
        assert_eq!(calls(&fakes).await, [vec!["blur"], vec![]]);
    }

    #[whisker::test]
    async fn a_cancelled_gesture_gives_the_focus_back() {
        let (fakes, _) = two_fields().await;
        on_page_change_start();
        on_page_change_start();
        assert_eq!(calls(&fakes).await, [vec!["blur"], vec![]]);
        end_flash_guard();
        on_page_change_cancel();
        assert_eq!(calls(&fakes).await, [vec!["focus"], vec![]]);
    }

    #[whisker::test]
    async fn a_committed_gesture_leaves_the_field_blurred() {
        let (fakes, _) = two_fields().await;
        on_page_change_start();
        on_page_change_confirm(true);
        assert_eq!(calls(&fakes).await, [vec!["blur", "blur"], vec![]]);
        on_page_change_cancel();
        assert_eq!(calls(&fakes).await, [vec![], vec![]] as [Vec<&str>; 2]);
    }

    /// Gives the focus to a field that leaves the screen when `owner` ends.
    pub(crate) fn focused_field(owner: Owner) {
        let field = owner.with(ElementRef::<Field>::new);
        let reference = ElementRef::<()>::from(field);
        reference.__bind(whisker::runtime::view::Element::from_raw(42));
        owner.with(|| on_cleanup(move || reference.__unbind()));
        note_focused(field);
    }

    #[test]
    fn gesture_completion_ignores_a_disposed_input() {
        for commit in [false, true] {
            let runtime = RuntimeContext::new(RuntimeWakeHandle::new(|| {}));
            runtime.enter(|| {
                let owner = Owner::new(None);
                focused_field(owner);
                on_page_change_start();
                owner.dispose();
                end_flash_guard();

                if commit {
                    on_page_change_confirm(true);
                } else {
                    on_page_change_cancel();
                }

                assert!(REMEMBERED.with(|r| r.borrow().is_none()));
                assert!(STARTED_AT.with(Cell::get).is_none());
            });
        }
    }

    #[test]
    fn keyboard_gesture_state_is_isolated_between_runtimes() {
        let first = RuntimeContext::new(RuntimeWakeHandle::new(|| {}));
        let second = RuntimeContext::new(RuntimeWakeHandle::new(|| {}));
        first.enter(|| {
            focused_field(Owner::new(None));
            on_page_change_start();
        });
        second.enter(|| {
            assert!(REMEMBERED.with(|r| r.borrow().is_none()));
            focused_field(Owner::new(None));
            on_page_change_start();
            assert!(REMEMBERED.with(RefCell::take).is_some());
        });
        first.enter(|| assert!(REMEMBERED.with(|r| r.borrow().is_some())));
    }
}
