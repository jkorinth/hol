<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# 0012: iOS app on hol-core, built in CI

Status: accepted

## Decision

- The iOS app is SwiftUI. All data handling runs in Rust: `crates/hol-ffi`
  wraps the `hol-core` replica and exposes it with UniFFI. Swift does the
  networking (URLSession, WebSocket) and passes the server's JSON through
  unchanged; `Core` returns views, suggestions and the batches to send.
- `ios/build-core.sh` builds a static `HolCore.xcframework` for devices and
  Apple-silicon simulators and generates the Swift bindings. Generated files
  and the Xcode project (from `ios/project.yml`, XcodeGen) are not in git.
- Builds run on GitHub's Xcode 27 runners (App Store Connect requires the
  iOS 27 SDK from April 2027): the **ios** workflow tests on a
  simulator for changes under `ios/` and `crates/`; the manual
  **testflight** workflow archives with automatic cloud signing through an
  App Store Connect API key and uploads to TestFlight.
- Barcodes are scanned with VisionKit's `DataScannerViewController` (on
  device, retail symbologies only); photos are scaled to 2048 px and
  re-encoded by the server like web uploads.
- The device token is stored in the keychain, this device only. Plain HTTP
  is allowed only to local addresses (`NSAllowsLocalNetworking`).

## Rationale

- One implementation of ops, replica, ordering and search for web and iOS;
  the sync protocol cannot drift between clients.
- Networking in Swift follows the platform's proxy, VPN and lifecycle
  handling; Rust networking on iOS would duplicate it.
- XcodeGen and cloud signing need no Mac, no Xcode GUI and no certificates
  or profiles kept as secrets; the API key can be revoked at any time.
- macOS minutes are expensive on private repositories, hence path filters
  and a manual upload.
