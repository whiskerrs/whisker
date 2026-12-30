# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- The plugin moves to `app.project_plugin::<WhiskerSplashScreen>`. On Android, `installSplashScreen()` runs in a module of this crate instead of in code added to `MainActivity`.

### Fixed

- The background color and image show on iOS. The app's launch storyboard was used instead.

## [0.13.4](https://github.com/whiskerrs/whisker/compare/whisker-splash-screen-v0.13.3...whisker-splash-screen-v0.13.4) - 2026-09-05

### Other

- update Cargo.lock dependencies

## [0.13.1](https://github.com/whiskerrs/whisker/compare/whisker-splash-screen-v0.13.0...whisker-splash-screen-v0.13.1) - 2026-09-04

### Fixed

- fix ios host builds for clean consumers ([#661](https://github.com/whiskerrs/whisker/pull/661))

## [0.13.0](https://github.com/whiskerrs/whisker/compare/whisker-splash-screen-v0.12.0...whisker-splash-screen-v0.13.0) - 2026-09-03

### Other

- refresh architecture and Rust API guidance

## [0.11.0](https://github.com/whiskerrs/whisker/compare/whisker-splash-screen-v0.10.12...whisker-splash-screen-v0.11.0) - 2026-08-11

### Other

- Sweep packages/* comments ([#379](https://github.com/whiskerrs/whisker/pull/379))

## [0.10.7](https://github.com/whiskerrs/whisker/compare/whisker-splash-screen-v0.10.6...whisker-splash-screen-v0.10.7) - 2026-08-07

### Other

- update Cargo.lock dependencies

## [0.10.6](https://github.com/whiskerrs/whisker/compare/whisker-splash-screen-v0.10.5...whisker-splash-screen-v0.10.6) - 2026-08-06

### Other

- update Cargo.lock dependencies

## [0.10.4](https://github.com/whiskerrs/whisker/compare/whisker-splash-screen-v0.10.3...whisker-splash-screen-v0.10.4) - 2026-08-06

### Other

- update Cargo.lock dependencies

## [0.10.0](https://github.com/whiskerrs/whisker/compare/whisker-splash-screen-v0.9.2...whisker-splash-screen-v0.10.0) - 2026-07-28

### Added

- *(splash-screen)* graduate whisker-splash-screen into the workspace
