<!--
SPDX-FileCopyrightText: The hol authors
SPDX-License-Identifier: AGPL-3.0-or-later
-->

# iOS app

The app is built, signed and uploaded entirely on GitHub's macOS runners;
no Mac is needed. Testers install it with TestFlight.

## One-time setup

In [App Store Connect](https://appstoreconnect.apple.com) (Account Holder or
Admin):

1. **API key**: Users and Access → Integrations → App Store Connect API →
   Team Keys → generate a key with the **Admin** role (cloud signing needs
   it). Download the `.p8` file; it can be downloaded only once. Note the
   key ID and the issuer ID shown above the list.
2. **Bundle ID**: choose a reverse-DNS ID you own, e.g. `org.example.hol`.
   Register it under Certificates, Identifiers & Profiles → Identifiers
   (App IDs, no capabilities needed).
3. **App record**: Apps → + → New App, platform iOS, the bundle ID from
   step 2, any SKU.
4. **TestFlight**: in the app, TestFlight → Internal Testing → create a
   group and add yourself.

In the GitHub repository settings (Secrets and variables → Actions):

| Kind   | Name                          | Value                        |
| ------ | ----------------------------- | ---------------------------- |
| Secret | `APP_STORE_CONNECT_KEY_ID`    | Key ID                       |
| Secret | `APP_STORE_CONNECT_ISSUER_ID` | Issuer ID                    |
| Secret | `APP_STORE_CONNECT_KEY`       | Contents of the `.p8` file   |
| Secret | `IOS_BUNDLE_ID`               | Bundle ID from step 2        |
| Secret | `APPLE_TEAM_ID`               | Team ID (Membership details) |

Bundle and team ID are not confidential, but as secrets they stay out of
the repository and out of the workflow logs, which are public with the
repository.

## Getting a build onto the phone

1. Actions → **testflight** → Run workflow. It builds hol-core for iOS,
   archives and signs the app and uploads it.
2. After App Store Connect has processed the build (usually 10–30 minutes)
   it appears in the TestFlight app on the tester's iPhone. The first build
   asks for export compliance once; the app declares that it uses only
   exempt encryption.

## Connecting to a server

The app asks for the server address, user name and password. It accepts
HTTPS anywhere and plain HTTP only to local addresses (IP addresses and
host names without a dot), e.g. a test server reached over VPN. The device
token is kept in the keychain of this device only.

## Development

Pull requests that touch `ios/` or `crates/` run the **ios** workflow:
it builds the app, runs the unit tests on a simulator and stores
screenshots of the demo data (launch argument `-demo`, debug builds only)
as an artifact.

On a Mac with Xcode, `brew install xcodegen`, then:

```sh
ios/build-core.sh
cd ios && HOL_BUNDLE_ID=org.example.hol APPLE_TEAM_ID= xcodegen generate
open Hol.xcodeproj
```
