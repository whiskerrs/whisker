import { SystemBackSpec } from "./whisker.js";

/** The router creates it only on Android. */
export class SystemBack extends SystemBackSpec {
  setEnabled() {}

  cornerRadius() {
    return undefined;
  }

  exitApp() {}

  close() {}
}
