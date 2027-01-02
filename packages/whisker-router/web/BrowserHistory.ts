import { BrowserHistorySpec, type HistoryEntry } from "./whisker.js";

export class BrowserHistory extends BrowserHistorySpec {
  readonly #moved = (event: PopStateEvent) => this.onChange(entry(event.state));

  constructor() {
    super();
    addEventListener("popstate", this.#moved);
  }

  basePath() {
    const meta = document.querySelector('meta[name="whisker-base-path"]');
    return meta?.getAttribute("content") ?? "/";
  }

  current() {
    return entry(history.state);
  }

  push(path: string, state: string) {
    history.pushState(state, "", path);
  }

  replace(path: string, state: string) {
    history.replaceState(state, "", path);
  }

  back() {
    history.back();
  }

  close() {
    removeEventListener("popstate", this.#moved);
  }
}

function entry(state: unknown): HistoryEntry {
  return {
    path: location.pathname + location.search + location.hash,
    state: typeof state === "string" ? state : undefined,
  };
}
