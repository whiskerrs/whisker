import { PlayerSpec, type ModuleContext } from "./whisker.js";

const EVENTS = [
  "loadedmetadata",
  "durationchange",
  "play",
  "playing",
  "pause",
  "timeupdate",
  "seeking",
  "seeked",
  "waiting",
  "canplay",
  "ended",
  "error",
  "emptied",
];

export class Player extends PlayerSpec {
  readonly #audio: HTMLAudioElement;
  readonly #report = () => {
    const { currentTime, duration, readyState, paused, ended } = this.#audio;
    this.onStatus({
      position: currentTime,
      duration: Number.isFinite(duration) ? duration : 0,
      isLoaded: readyState >= HTMLMediaElement.HAVE_METADATA,
      isPlaying: !paused && !ended,
    });
  };

  constructor(_context: ModuleContext, source: string) {
    super();
    this.#audio = new Audio(source);
    this.#audio.preload = "auto";
    for (const event of EVENTS) this.#audio.addEventListener(event, this.#report);
  }

  setSource(source: string) {
    this.#audio.pause();
    this.#audio.src = source;
    this.#audio.load();
    this.#report();
  }

  play() {
    // The browser can refuse to play before the user's first interaction. The status shows it.
    this.#audio.play().catch(() => {});
    this.#report();
  }

  pause() {
    this.#audio.pause();
    this.#report();
  }

  stop() {
    this.#audio.pause();
    this.#audio.currentTime = 0;
    this.#report();
  }

  seekTo(positionSeconds: number) {
    if (!Number.isFinite(positionSeconds)) return;
    const { duration } = this.#audio;
    const end = Number.isFinite(duration) ? duration : Infinity;
    this.#audio.currentTime = Math.min(Math.max(positionSeconds, 0), end);
    this.#report();
  }

  setVolume(value: number) {
    if (Number.isFinite(value)) this.#audio.volume = Math.min(Math.max(value, 0), 1);
  }

  setLoop(looping: boolean) {
    this.#audio.loop = looping;
  }

  close() {
    for (const event of EVENTS) this.#audio.removeEventListener(event, this.#report);
    this.#audio.pause();
    this.#audio.src = "";
    this.#audio.load();
  }
}
