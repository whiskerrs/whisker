import { PrefetcherSpec } from "./whisker.js";

export class Prefetcher extends PrefetcherSpec {
  prefetch(urls: string[], headers: Map<string, string>) {
    // An `Image` with headers does not load here either.
    if (headers.size) return;
    for (const url of urls) {
      const link = document.createElement("link");
      link.rel = "prefetch";
      link.as = "image";
      link.href = url;
      document.head.append(link);
    }
  }

  close() {}
}
