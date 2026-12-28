import {
  InputViewSpec,
  type AutoCapitalize,
  type Direction,
  type FontStyle,
  type InputContent,
  type KeyboardType,
  type MeasureSpace,
  type ReturnKey,
  type Size,
  type TextAlign,
  type ViewContext,
} from "./whisker.js";

const INPUT_MODES: Record<KeyboardType, string> = {
  default: "text",
  number: "numeric",
  decimal: "decimal",
  email: "email",
  phone: "tel",
  url: "url",
};

const PSEUDO_ELEMENTS = `
.whisker-input::placeholder { color: var(--whisker-placeholder-color, #999999); opacity: 1 }
.whisker-input::selection { background: var(--whisker-selection-color, Highlight) }`;

export class InputView extends InputViewSpec {
  /** Has the text style, which the control inherits. */
  readonly view = document.createElement("div");
  // In the view, because a style of the page does not reach into a shadow root.
  readonly #pseudoElements = document.createElement("style");
  readonly #attributes = new Map<string, string>();
  #control?: HTMLInputElement | HTMLTextAreaElement;
  #text = "";
  #multiline = false;
  #secure = false;
  #autoFocus = false;

  constructor(_context: ViewContext) {
    super();
    this.#pseudoElements.textContent = PSEUDO_ELEMENTS;
    Object.assign(this.view.style, { position: "absolute", inset: "0", padding: "inherit" });
  }

  setText(text: string) {
    this.#text = text;
    // Setting the same text again would move the caret to its end.
    if (this.#control && this.#control.value !== text) this.#control.value = text;
  }

  setPlaceholder(placeholder: string) {
    this.#setAttribute("placeholder", placeholder);
  }

  setPlaceholderColor(color: string) {
    this.view.style.setProperty("--whisker-placeholder-color", color);
  }

  setCaretColor(color: string) {
    this.view.style.caretColor = color;
  }

  setSelectionColor(color: string) {
    this.view.style.setProperty("--whisker-selection-color", color);
  }

  setMultiline(multiline: boolean) {
    this.#multiline = multiline;
  }

  setSecure(secure: boolean) {
    this.#secure = secure;
  }

  setEditable(editable: boolean) {
    this.#setAttribute("disabled", editable ? undefined : "");
  }

  setAutoFocus(autoFocus: boolean) {
    this.#autoFocus = autoFocus;
  }

  setMaxLength(maxLength: number) {
    this.#setAttribute("maxlength", maxLength > 0 ? `${maxLength}` : undefined);
  }

  setKeyboardType(keyboardType: KeyboardType) {
    this.#setAttribute("inputmode", INPUT_MODES[keyboardType]);
  }

  setReturnKey(returnKey: ReturnKey) {
    this.#setAttribute("enterkeyhint", returnKey === "default" ? undefined : returnKey);
  }

  setAutoCapitalize(autoCapitalize: AutoCapitalize) {
    this.#setAttribute("autocapitalize", autoCapitalize);
  }

  setAutocorrect(autocorrect: boolean) {
    this.#setAttribute("autocorrect", autocorrect ? "on" : "off");
  }

  setSpellCheck(spellCheck: boolean) {
    this.#setAttribute("spellcheck", `${spellCheck}`);
  }

  setColor(color: string) {
    this.view.style.color = color;
  }

  setFontFamily(family: string | undefined) {
    this.view.style.fontFamily = cssFamily(family);
  }

  setFontSize(size: number) {
    this.view.style.fontSize = `${size}px`;
  }

  setFontWeight(weight: number) {
    this.view.style.fontWeight = `${weight}`;
  }

  setFontStyle(style: FontStyle) {
    this.view.style.fontStyle = style;
  }

  setLineHeight(height: number | undefined) {
    this.view.style.lineHeight = cssLineHeight(height);
  }

  setLetterSpacing(spacing: number) {
    this.view.style.letterSpacing = `${spacing}px`;
  }

  setTextAlign(align: TextAlign) {
    this.view.style.textAlign = align;
  }

  setDirection(_direction: Direction) {}

  override propsApplied() {
    if (!this.#control) {
      // The control covers the padding, so that a click there reaches it.
      this.view.parentElement!.style.setProperty("overflow-clip-margin", "padding-box");
    }
    const kind = this.#multiline && !this.#secure ? "textarea" : "input";
    if (this.#control?.localName !== kind) this.#replaceControl(kind);
    if (this.#control instanceof HTMLInputElement) {
      const type = this.#secure ? "password" : "text";
      if (this.#control.type !== type) this.#control.type = type;
    }
    if (this.#autoFocus) {
      this.#autoFocus = false;
      // The element is not in the page yet.
      queueMicrotask(() => this.focus());
    }
  }

  #setAttribute(name: string, value: string | undefined) {
    if (value === undefined) {
      this.#attributes.delete(name);
      this.#control?.removeAttribute(name);
    } else {
      this.#attributes.set(name, value);
      this.#control?.setAttribute(name, value);
    }
  }

  #replaceControl(kind: "input" | "textarea") {
    const hadFocus = this.#control?.matches(":focus");
    const control = document.createElement(kind);
    control.className = "whisker-input";
    Object.assign(control.style, {
      position: "absolute",
      inset: "0",
      width: "100%",
      height: "100%",
      boxSizing: "border-box",
      border: "0",
      outline: "0",
      margin: "0",
      padding: "inherit",
      background: "transparent",
      font: "inherit",
      letterSpacing: "inherit",
      textAlign: "inherit",
      color: "inherit",
      resize: "none",
    });
    for (const [name, value] of this.#attributes) control.setAttribute(name, value);
    control.value = this.#text;
    control.addEventListener("input", () => {
      this.#text = control.value;
      this.edited(control.value);
    });
    control.addEventListener("change", () => this.committed(control.value));
    control.addEventListener("focus", () => this.focused());
    control.addEventListener("blur", () => this.blurred());
    control.addEventListener("keydown", (event) => {
      if (!submits(event as KeyboardEvent, kind === "textarea")) return;
      event.preventDefault();
      this.submitted(control.value);
    });
    this.#control = control;
    this.view.replaceChildren(this.#pseudoElements, control);
    if (hadFocus) control.focus();
  }

  focus() {
    this.#control?.focus();
  }

  blur() {
    this.#control?.blur();
  }

  clear() {
    this.setText("");
    this.edited("");
  }

  static measure(
    content: InputContent,
    fontFamily: string | undefined,
    fontSize: number,
    fontWeight: number,
    fontStyle: FontStyle,
    lineHeight: number | undefined,
    letterSpacing: number,
    space: MeasureSpace,
  ): Size {
    const { text, multiline } = content;
    const probe = document.createElement("div");
    Object.assign(probe.style, {
      position: "absolute",
      visibility: "hidden",
      left: "-100000px",
      top: "0",
      whiteSpace: multiline ? "pre-wrap" : "pre",
      overflowWrap: "anywhere",
      fontFamily: cssFamily(fontFamily),
      fontSize: `${fontSize}px`,
      fontWeight: `${fontWeight}`,
      fontStyle,
      lineHeight: cssLineHeight(lineHeight),
      letterSpacing: `${letterSpacing}px`,
      width: space.maxWidth === 0 ? "min-content" : "max-content",
      maxWidth: space.maxWidth ? `${space.maxWidth}px` : "none",
    });
    // An empty last line has no height without a character.
    probe.textContent = text === "" || text.endsWith("\n") ? `${text}\u200b` : text;
    document.body.append(probe);
    const { width, height } = probe.getBoundingClientRect();
    const size = { width, height: multiline ? textAreaHeight(probe, text, width) : height };
    probe.remove();
    return size;
  }
}

/** A `<textarea>` breaks lines differently from other elements. */
function textAreaHeight(probe: HTMLElement, text: string, width: number): number {
  const control = document.createElement("textarea");
  control.rows = 1;
  control.value = text;
  Object.assign(control.style, {
    font: "inherit",
    letterSpacing: "inherit",
    padding: "0",
    border: "0",
    margin: "0",
    // Without a width it reports no height.
    width: `${Math.max(width, 1)}px`,
    height: "0",
    overflow: "hidden",
    resize: "none",
    boxSizing: "content-box",
  });
  probe.replaceChildren(control);
  return control.scrollHeight;
}

/** Whether a key submits the text. In a `<textarea>` the return key alone starts a new line. */
function submits(event: KeyboardEvent, multiline: boolean): boolean {
  if (event.key !== "Enter" || event.isComposing || event.repeat) return false;
  return !multiline || ((event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey);
}

function cssFamily(family: string | undefined): string {
  return family === undefined ? "system-ui" : JSON.stringify(family);
}

function cssLineHeight(height: number | undefined): string {
  return height === undefined ? "normal" : `${height}px`;
}
