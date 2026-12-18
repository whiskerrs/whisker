Closes #

## Summary

What problem this solves and how. Keep one PR to one change.

## Public API

Every public item this adds, changes or removes: Rust items, `render!` props, style keys, CLI commands and flags, `whisker.rs` configuration (`whisker_config::Config`), and module APIs on the Kotlin and Swift side. Give each item's signature, one line on what it is for, and why existing API or app-side code can't do it. Delete this section if nothing public changes.

- `whisker-foo`: `fn bar(x: u32) -> Baz`: what it is for; why it is needed.

## Breaking changes

Old and new usage for anything existing apps must change. Delete this section if there are none.

```diff
- old
+ new
```

## Performance

Before and after numbers, with the device and how they were measured, for changes to rendering, layout, scrolling or start-up. Delete this section if it doesn't apply.

## How it was tested

The commands you ran, and the platforms and devices you ran the change on. For visible changes, add screenshots or recordings.

## Checklist

- [ ] The title follows Conventional Commits with a crate scope, for example `fix(whisker-router): …`.
- [ ] `cargo test --workspace`, `cargo fmt --all` and `cargo clippy --workspace --all-targets` pass locally.
- [ ] Docs in `docs/` that describe the changed system are updated in this PR.
- [ ] A new feature or module has an issue a maintainer agreed to (see CONTRIBUTING.md, "What Whisker accepts").
- [ ] I reviewed any AI-generated code in this PR and can explain it.
