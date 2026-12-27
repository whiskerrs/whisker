import { VideoSpec, type ViewContext } from "./whisker.js";

export class Video extends VideoSpec {
  readonly view = document.createElement("video");

  constructor(_context: ViewContext) {
    super();
    this.view.autoplay = true;
    this.view.playsInline = true;
    this.view.style.objectFit = "cover";
  }

  setSrc(src: string) {
    this.view.src = src;
    this.view.load();
    if (src) this.play();
  }

  play() {
    // An autoplay policy can refuse. Playback can still start from a tap.
    this.view.play().catch(() => {});
  }

  pause() {
    this.view.pause();
  }

  seek(seconds: number) {
    const { duration } = this.view;
    this.view.currentTime = Math.min(
      Math.max(seconds, 0),
      Number.isFinite(duration) ? duration : Infinity,
    );
  }

  override close() {
    this.view.pause();
    this.view.removeAttribute("src");
    this.view.load();
  }
}
