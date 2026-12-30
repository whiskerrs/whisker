# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- An asset replaces a file that an earlier plugin placed at the same path. This was an error.
- Migrate asset generation to ProjectPlugin and `project_plugin::<WhiskerAsset>`; keep Android/iOS runtime locations unchanged.
- Declare app-relative file sources so renderers preserve file modes and fingerprint asset contents; reject escaping paths, symlinks, and duplicate logical paths.

### Added

- Windows/Linux distribution resources and automatic runtime paths relative to the application executable.

- macOS bundle resources through the same Apple IR contract and automatic runtime lookup from the bundled executable.
- Web asset distribution and route-independent, percent-encoded URLs using the configured deployment prefix.


## [0.13.1](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.13.0...whisker-asset-v0.13.1) - 2026-09-04

### Fixed

- fix ios host builds for clean consumers ([#661](https://github.com/whiskerrs/whisker/pull/661))

## [0.13.0](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.12.0...whisker-asset-v0.13.0) - 2026-09-03

### Added

- *(host)* package mobile runtimes as platform SDKs
- *(host)* unify retained module runtime across platforms

### Fixed

- *(android)* unblock SDK publication

### Other

- *(asset)* declare native platform support
- remove legacy Lynx runtime dependencies

## [0.11.1](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.11.0...whisker-asset-v0.11.1) - 2026-08-12

### Other

- Repair the release pins the batch E2E caught ([#394](https://github.com/whiskerrs/whisker/pull/394))
- Point apps at Lynx 4.0.1-whisker.2, Android SDK 0.1.19, iOS SwiftPM 0.1.9 ([#393](https://github.com/whiskerrs/whisker/pull/393))

## [0.11.0](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.10.12...whisker-asset-v0.11.0) - 2026-08-11

### Other

- Fix whisker-asset's iOS e2e call to the 4-arg inputs_from_with_engine ([#383](https://github.com/whiskerrs/whisker/pull/383))
- Sweep Kotlin/Swift comments and clear the Rust sweep's follow-ups ([#382](https://github.com/whiskerrs/whisker/pull/382))
- Sweep packages/* comments ([#379](https://github.com/whiskerrs/whisker/pull/379))

## [0.10.8](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.10.7...whisker-asset-v0.10.8) - 2026-08-07

### Other

- Reach Lynx's touch handler without its private headers ([#362](https://github.com/whiskerrs/whisker/pull/362))

## [0.10.7](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.10.5...whisker-asset-v0.10.7) - 2026-08-07

### Other

- release v0.10.6 ([#358](https://github.com/whiskerrs/whisker/pull/358))
- Move the iOS SwiftPM pin to 0.1.6 ([#359](https://github.com/whiskerrs/whisker/pull/359))

## [0.10.6](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.10.5...whisker-asset-v0.10.6) - 2026-08-06

### Other

- update Cargo.lock dependencies

## [0.10.3](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.10.2...whisker-asset-v0.10.3) - 2026-08-05

### Other

- whisker SDK 0.1.16 / iOS SwiftPM v0.1.5 for Lynx 4.0.1

## [0.10.0](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.9.2...whisker-asset-v0.10.0) - 2026-07-28

### Other

- *(release)* SDK pins for AsyncFunction + module-driven iOS floor

## [0.9.1](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.9.0...whisker-asset-v0.9.1) - 2026-07-22

### Other

- update Cargo.lock dependencies

## [0.9.0](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.8.2...whisker-asset-v0.9.0) - 2026-07-21

### Other

- *(ios)* bump module SwiftPM whisker pins 0.1.2 → 0.1.3

## [0.8.0](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.7.0...whisker-asset-v0.8.0) - 2026-07-06

### Added

- *(list)* exhaustive Lynx <list> binding + on-demand virtualization ([#276](https://github.com/whiskerrs/whisker/pull/276))

### Fixed

- *(ios)* bump module Package.swift whisker pins 0.1.1 -> 0.1.2 + lockstep guard ([#290](https://github.com/whiskerrs/whisker/pull/290))

## [0.7.0](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.6.0...whisker-asset-v0.7.0) - 2026-06-26

### Other

- migrate to Rust 2024 edition ([#248](https://github.com/whiskerrs/whisker/pull/248))

## [0.4.0](https://github.com/whiskerrs/whisker/compare/whisker-asset-v0.3.1...whisker-asset-v0.4.0) - 2026-06-16

### Other

- move whisker-asset to packages/ as a first-party module ([#227](https://github.com/whiskerrs/whisker/pull/227))
