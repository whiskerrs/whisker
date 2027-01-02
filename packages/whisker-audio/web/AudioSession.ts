import { AudioSessionSpec } from "./whisker.js";

/** Browsers have neither a silent switch nor control over other audio. */
export class AudioSession extends AudioSessionSpec {
  setMode() {}

  close() {}
}
