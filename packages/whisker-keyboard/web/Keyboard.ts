import { KeyboardSpec } from "./whisker.js";

/** Never reports a height, because the browser resizes the page for the keyboard itself. */
export class Keyboard extends KeyboardSpec {
  dismiss() {
    const { activeElement } = document;
    if (activeElement instanceof HTMLElement) activeElement.blur();
  }

  close() {}
}
