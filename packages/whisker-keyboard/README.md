# whisker-keyboard

The on-screen keyboard for [Whisker](https://github.com/whiskerrs/whisker) apps.

- **`keyboard_height() -> ReadSignal<f64>`** is how much the keyboard covers
  from the bottom of the screen, in points on iOS and in dp on Android. Pad or
  scroll a container by it so that the focused input stays visible.
- **`dismiss()`** takes the focus from the focused input, which hides the
  keyboard. A hardware keyboard then no longer types into that input either.

```rust
use whisker::prelude::*;
use whisker_keyboard::keyboard_height;

#[component]
fn form() -> Element {
    let height = keyboard_height();
    let style = computed(move || Css::new().padding_bottom(px(height.get() as f32)));
    render! {
        ScrollView(style: style) { /* fields … */ }
    }
}
```

The height is always zero on the Web, where the browser resizes the page itself,
and on desktop platforms, where `dismiss()` does nothing.
