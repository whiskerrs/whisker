import { TargetViewSpec, type ViewContext } from "./whisker.js";

export class TargetView extends TargetViewSpec {
  readonly view = document.createElement("canvas");
  #context: ViewContext;
  #frameRequested = false;
  #sizes = new ResizeObserver(() => this.requestFrame());
  #created = false;
  #scale = 0;

  constructor(context: ViewContext) {
    super();
    this.#context = context;
    this.#sizes.observe(this.view);
  }

  setTextureView(_textureView: boolean) {}

  requestFrame() {
    if (this.#frameRequested) return;
    this.#frameRequested = true;
    this.#context.requestFrame(this.#draw);
  }

  /** Only a frame calls Rust. The canvas stays until the View ends, so nothing calls `destroyed`. */
  #draw = (time: number) => {
    this.#frameRequested = false;
    const { view } = this;
    if (!view.isConnected) return;
    const scale = window.devicePixelRatio;
    const width = Math.round(view.clientWidth * scale);
    const height = Math.round(view.clientHeight * scale);
    if (!width || !height) return;
    const resized = view.width !== width || view.height !== height;
    if (resized) {
      view.width = width;
      view.height = height;
    }
    const isNew = !this.#created;
    const changed = resized || scale !== this.#scale;
    this.#created = true;
    this.#scale = scale;
    if (isNew) this.created(view, width, height, scale);
    else if (changed) this.resized(width, height, scale);
    if (this.frame(time)) this.requestFrame();
  };

  override close() {
    this.#sizes.disconnect();
  }
}
