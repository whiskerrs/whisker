import { WebBrowserSpec } from "./whisker.js";

export class WebBrowser extends WebBrowserSpec {
  async open(url: string, signal: AbortSignal) {
    await openPopup(url, signal, () => false);
  }

  async authenticate(
    url: string,
    redirectUrl: string,
    _prefersEphemeral: boolean,
    signal: AbortSignal,
  ) {
    return openPopup(url, signal, (location) => location.startsWith(redirectUrl));
  }

  close() {}
}

/** Resolves with the location that `ends` the popup, or with nothing when the user closes it. */
function openPopup(url: string, signal: AbortSignal, ends: (location: string) => boolean) {
  const popup = window.open(url, "_blank");
  if (!popup) throw new Error("the browser blocked the popup");
  return new Promise<string | undefined>((resolve) => {
    const finish = (location?: string) => {
      clearInterval(timer);
      popup.close();
      resolve(location);
    };
    const timer = setInterval(() => {
      if (popup.closed) return finish();
      const location = readLocation(popup);
      if (location !== undefined && ends(location)) finish(location);
    }, 100);
    signal.addEventListener("abort", () => finish());
  });
}

/** Another origin's location cannot be read. */
function readLocation(popup: Window) {
  try {
    return popup.location.href;
  } catch {
    return undefined;
  }
}
