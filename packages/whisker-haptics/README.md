# whisker-haptics

Haptic feedback for Whisker apps, like
[`expo-haptics`](https://docs.expo.dev/versions/latest/sdk/haptics/).

- `impact(ImpactStyle)` — a physical bump (`Light` / `Medium` / `Heavy`).
- `selection()` — a light tick for a value that changes in steps.
- `notification(NotificationType)` — a `Success` / `Warning` / `Error` pattern.

```rust
use whisker_haptics::ImpactStyle;

whisker_haptics::impact(ImpactStyle::Light);
```

iOS uses `UIImpact/Selection/NotificationFeedbackGenerator`, Android uses
`Vibrator` / `VibratorManager`, and the Web uses the Vibration API. Desktop
platforms and browsers without it do nothing.

Android needs `android.permission.VIBRATE`. Add this crate's plugin in
`whisker.rs` to get it:

```rust
app.plugin::<WhiskerHaptics>(|_| {});
```
