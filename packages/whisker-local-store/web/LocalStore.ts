import { LocalStoreSpec } from "./whisker.js";

/** Keeps our items apart from others of the same origin. */
const PREFIX = "whisker-local-store:";

export class LocalStore extends LocalStoreSpec {
  save(key: string, value: string) {
    localStorage.setItem(PREFIX + key, value);
  }

  load(key: string) {
    return localStorage.getItem(PREFIX + key) ?? undefined;
  }

  remove(key: string) {
    localStorage.removeItem(PREFIX + key);
  }

  close() {}
}
