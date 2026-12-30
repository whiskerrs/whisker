# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `Config::project` edits the generated project from `whisker.rs`, without a plugin crate.

### Changed

- **Breaking:** `Config::plugin` takes every plugin. `Config::project_plugin` is removed, and `AppIcon` is in `whisker-cng`.

## [0.13.0](https://github.com/whiskerrs/whisker/compare/whisker-config-v0.12.0...whisker-config-v0.13.0) - 2026-09-03

### Fixed

- *(router)* complete cross-platform navigation

## [0.11.0](https://github.com/whiskerrs/whisker/compare/whisker-config-v0.10.12...whisker-config-v0.11.0) - 2026-08-11

### Other

- Sweep dev-server, cli, build, plugin, config, credentials comments ([#380](https://github.com/whiskerrs/whisker/pull/380))

## [0.10.0](https://github.com/whiskerrs/whisker/compare/whisker-config-v0.9.2...whisker-config-v0.10.0) - 2026-07-28

### Added

- *(config)* allow more than one custom URL scheme

### Fixed

- *(ios)* declare supported orientations in the generated Info.plist

## [0.9.0](https://github.com/whiskerrs/whisker/compare/whisker-config-v0.8.2...whisker-config-v0.9.0) - 2026-07-21

### Added

- *(web-browser)* add whisker-web-browser module for in-app OAuth ([#307](https://github.com/whiskerrs/whisker/pull/307))

## [0.8.0](https://github.com/whiskerrs/whisker/compare/whisker-config-v0.7.0...whisker-config-v0.8.0) - 2026-07-06

### Added

- *(cng)* whisker-app-icon builtin — source PNG + iOS .icon + Android adaptive ([#289](https://github.com/whiskerrs/whisker/pull/289))

## [0.2.0](https://github.com/whiskerrs/whisker/compare/whisker-config-v0.1.0...whisker-config-v0.2.0) - 2026-06-10

### Added

- *(ios)* standalone builds via remote SwiftPM (no platforms/ios local path)
