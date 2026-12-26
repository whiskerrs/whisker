# Whisker internal documentation

Design notes, architecture, and conventions for people **working on
Whisker itself**.

> **Looking for how to *use* Whisker?** The user-facing documentation —
> getting started, guides, and the API reference — lives on the website:
> [whisker.rs/docs](https://whisker.rs/docs). This folder is for
> contributors and maintainers only.

## Contents

- [`../CONTRIBUTING.md`](../CONTRIBUTING.md) — the practical "how do I build
  from source, run an example on a device, and submit a change" guide.
  **Read this first if you're new.**
- [`reviewing.md`](reviewing.md) — how pull requests are reviewed and
  merged: scope first, review tiers, the review format, and the merge queue.
- [`architecture.md`](architecture.md) — how Rust and each platform Host
  share the work, how an input becomes a frame, who owns runtime state,
  and where to find the implementation. **Start here for the overall design.**
- [`reactivity-design.md`](reactivity-design.md) — the design and
  rationale of the fine-grained reactive runtime (signals, effects,
  the owner/scope tree, batching).
- [`text-design.md`](text-design.md) — paragraph compilation, atomic inline views,
  Host text layout, selection, and prepared-content lifetime.
- [`list-design.md`](list-design.md) — how Rust virtualizes keyed items
  over a ScrollView and reconciles their sizes and scroll position.
- [`hot-reload-internals.md`](hot-reload-internals.md) — how Hot Reload
  (subsecond patching) and Full Reload (cold rebuild) actually
  work, end to end.
- [`module-api-design.md`](module-api-design.md) — how to choose the
  user-facing surface shape for a new `whisker-*` module crate. Read
  before writing a new module.
- [`module-contract.md`](module-contract.md) — the agreed design for the
  next module API: objects, methods, handlers, and Views shared by every
  Host. Implemented in part.
- [`router-design.md`](router-design.md) — the router model: the static
  `RouteTree` (`routes!`) and the dynamic `NavState`, URL derivation,
  relative resolution, and the `navigate`/`back`/`replace`/`popTo`/`reset`
  operations.
- [`animation-design.md`](animation-design.md) — the continuous,
  signal-based animation engine (`AnimationController` + `Tween`), how it
  backs CSS animation/transition and the router's imperative transitions.
- [`submit-design.md`](submit-design.md) — `whisker submit` and
  `whisker store`: what each command owns, why `store.rs` is a separate
  program that mirrors the store APIs, and how a push stays safe on a
  store with no transactions.
- [`ios-spm-distribution.md`](ios-spm-distribution.md) — how iOS apps
  resolve the runtime from the remote SwiftPM package, version lockstep,
  and the monorepo-dev caveat.
- [`comment-style.md`](comment-style.md) — the comment/doc convention.
  Cite it in code review.
- [`documentation.md`](documentation.md) — which facts belong in internal docs,
  the website, or Rustdoc, plus the validation commands and update
  checklist.
- [`../.agents/skills/release-whisker/SKILL.md`](../.agents/skills/release-whisker/SKILL.md)
  — cutting a release: which of the four artifact streams a change
  needs, in what order, and how to recover one that stalled.

## Conventions

- These docs describe the **current** design, not historical plans.
  When you change a system, update its doc in the same PR (or delete the
  doc if it no longer applies). Git history keeps the past.
  [`module-contract.md`](module-contract.md) is the exception until it is
  implemented, and says so at the top.
- User-facing material belongs on the website, not here.
- Public Rust API contracts belong in Rustdoc. Internal docs may explain how
  those contracts compose, but should link to rather than duplicate signatures.
- Keep investigation logs, benchmark captures, migration handoffs, and temporary
  review inventories outside the repository. Move durable conclusions into the
  relevant design document instead of keeping a second, dated description.
