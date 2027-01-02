# whisker-status-bar

Shows, hides and colors the status bar of the system in
[Whisker](https://github.com/whiskerrs/whisker) apps on iOS and Android.

```rust
use whisker_status_bar::StatusBarStyle;

whisker_status_bar::set_style(StatusBarStyle::Light); // light icons, for a dark background
whisker_status_bar::set_hidden(true);
```

What was set last stays until the window ends. Other platforms have no status
bar, so the functions do nothing there.

## Embedding a `WhiskerView` in an existing iOS app

UIKit asks the root view controller of the window, which belongs to your app.
Pass the two questions on:

```swift
override var prefersStatusBarHidden: Bool {
    WhiskerApp.shared.prefersStatusBarHidden(self) ?? super.prefersStatusBarHidden
}

override var preferredStatusBarStyle: UIStatusBarStyle {
    WhiskerApp.shared.preferredStatusBarStyle(self) ?? super.preferredStatusBarStyle
}
```
