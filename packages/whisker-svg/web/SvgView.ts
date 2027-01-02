import { render } from "./displayList.js";
import { SvgViewSpec, type ViewContext } from "./whisker.js";

export class SvgView extends SvgViewSpec {
  readonly view = document.createElementNS("http://www.w3.org/2000/svg", "svg");

  constructor(_context: ViewContext) {
    super();
    this.view.setAttribute("preserveAspectRatio", "xMidYMid meet");
    this.view.setAttribute("aria-hidden", "true");
    this.view.setAttribute("focusable", "false");
  }

  setDisplayList(displayList: Uint8Array) {
    let content = { viewBox: "", body: "" };
    try {
      content = render(displayList);
    } catch (error) {
      console.error(error);
    }
    const { viewBox, body } = content;
    if (viewBox) this.view.setAttribute("viewBox", viewBox);
    else this.view.removeAttribute("viewBox");
    this.view.innerHTML = body;
  }

  setColor(color: string) {
    if (color.trim()) this.view.setAttribute("color", color);
    else this.view.removeAttribute("color");
  }
}
