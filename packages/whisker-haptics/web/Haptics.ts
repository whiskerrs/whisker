import { HapticsSpec, type ImpactStyle, type NotificationType } from "./whisker.js";

/** Milliseconds. */
const IMPACTS: Record<ImpactStyle, number> = { light: 10, medium: 20, heavy: 35 };

/** Milliseconds of vibration, pause, vibration. */
const NOTIFICATIONS: Record<NotificationType, number[]> = {
  success: [20, 30, 20],
  warning: [30, 35, 30],
  error: [45, 30, 45],
};

export class Haptics extends HapticsSpec {
  impact(style: ImpactStyle) {
    vibrate(IMPACTS[style]);
  }

  selection() {
    vibrate(8);
  }

  notification(kind: NotificationType) {
    vibrate(NOTIFICATIONS[kind]);
  }

  close() {}
}

function vibrate(pattern: number | number[]) {
  // Safari does not have this function, although its type says so.
  navigator.vibrate?.(pattern);
}
