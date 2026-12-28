import { ImageSpec, type ImageMode, type ViewContext } from "./whisker.js";

const FITS: Record<ImageMode, string> = {
  aspectFill: "cover",
  aspectFit: "contain",
  scaleToFill: "fill",
  center: "none",
};

export class Image extends ImageSpec {
  readonly view = document.createElement("img");
  #src = "";
  #headers = new Map<string, string>();
  #changed = false;

  constructor(_context: ViewContext) {
    super();
    this.view.decoding = "async";
    this.view.addEventListener("load", () => {
      const { naturalWidth: width, naturalHeight: height } = this.view;
      this.loaded({ width, height });
    });
    this.view.addEventListener("error", () => this.failed("browser failed to load the image"));
  }

  setSrc(src: string) {
    this.#src = src;
    this.#changed = true;
  }

  setMode(mode: ImageMode) {
    this.view.style.objectFit = FITS[mode];
  }

  setHeaders(headers: Map<string, string>) {
    this.#headers = headers;
    this.#changed = true;
  }

  override propsApplied() {
    if (!this.#changed) return;
    this.#changed = false;
    if (this.#src && !this.#headers.size) {
      this.view.src = this.#src;
      return;
    }
    this.view.removeAttribute("src");
    if (this.#src) this.failed("Web Image does not yet support custom request headers");
  }
}
