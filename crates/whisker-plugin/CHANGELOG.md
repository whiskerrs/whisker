# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- **Breaking:** There is one `Plugin` trait. `apply` edits the `Project` of the platform, and `NAME` is a constant of the trait. `PluginConfig`, `GenerateContext`, `MutationJournal`, and `PbxprojOp` are removed.

## [0.13.0](https://github.com/whiskerrs/whisker/compare/whisker-plugin-v0.12.0...whisker-plugin-v0.13.0) - 2026-09-03

### Other

- refresh architecture and Rust API guidance
- split large modules by responsibility

## [0.11.0](https://github.com/whiskerrs/whisker/compare/whisker-plugin-v0.10.12...whisker-plugin-v0.11.0) - 2026-08-11

### Other

- Sweep dev-server, cli, build, plugin, config, credentials comments ([#380](https://github.com/whiskerrs/whisker/pull/380))

## [0.10.0](https://github.com/whiskerrs/whisker/compare/whisker-plugin-v0.9.2...whisker-plugin-v0.10.0) - 2026-07-28

### Added

- *(cng,plugin)* plugin-settable splash-screen enablers

### Other

- Merge pull request #329 from whiskerrs/feat/whisker-splash-screen

## [0.9.0](https://github.com/whiskerrs/whisker/compare/whisker-plugin-v0.8.2...whisker-plugin-v0.9.0) - 2026-07-21

### Added

- *(web-browser)* add whisker-web-browser module for in-app OAuth ([#307](https://github.com/whiskerrs/whisker/pull/307))

## [0.7.0](https://github.com/whiskerrs/whisker/compare/whisker-plugin-v0.6.0...whisker-plugin-v0.7.0) - 2026-06-26

### Added

- *(whisker-router)* reactive rendering — Outlet/Stack/Switch, transitions, swipe-back (phase 2) ([#258](https://github.com/whiskerrs/whisker/pull/258))

## [0.4.0](https://github.com/whiskerrs/whisker/compare/whisker-plugin-v0.3.1...whisker-plugin-v0.4.0) - 2026-06-16

### Added

- *(whisker-asset)* build plugin bundles declared assets (Phase 2) ([#225](https://github.com/whiskerrs/whisker/pull/225))

## [0.2.0](https://github.com/whiskerrs/whisker/compare/whisker-plugin-v0.1.0...whisker-plugin-v0.2.0) - 2026-06-10

### Added

- *(ios)* standalone builds via remote SwiftPM (no platforms/ios local path)

### Other

- rename whisker-app-config → whisker-config, AppConfig → Config ([#191](https://github.com/whiskerrs/whisker/pull/191))
