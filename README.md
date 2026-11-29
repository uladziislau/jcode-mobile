# Jcode Mobile

A native mobile client for Jcode, built in Rust with GPUI. Follow coding sessions, send messages, and work with your agents from your phone. Android support is being implemented using the same GPUI application, not a separate widget UI.

The GPUI app also runs in a phone-sized desktop window for development. Both mobile clients connect to a Jcode backend rather than running the coding agent locally on the phone.

**Try it:** join the public TestFlight beta at https://testflight.apple.com/join/ZHSYwcyf (needs a Jcode account).

**Release notes:** [attach notes to each TestFlight build and announce them on Discord](docs/RELEASE_NOTES.md).

> **Status:** Active development. Platform tooling, account setup, and iOS signing are not yet a one-command onboarding experience.

## What's here

- Chat transcripts with Markdown rendering and tool-call summaries.
- Multiple sessions, session tabs, and a sidebar.
- Model and provider selection.
- Cloud account and SSH connection support, plus paired-server connections.
- Mobile session synchronization and continuation.
- iOS integrations for notifications, sharing, deep links, and extensions.
- A desktop preview for iterating on the mobile interface.

Some capabilities require a configured account, a compatible Jcode server, or platform-specific provisioning. See the focused guides below for setup details and limitations.

## Development

### Requirements

- A Rust toolchain with Rust 2024 edition support.
- The native build dependencies required by the pinned GPUI fork for your platform.
- `justrust` for the development commands and helper scripts below.
- A graphical desktop session for the preview. The touch-preview helper specifically requires Linux and an existing Wayland session.

Dependencies on GPUI and the Jcode SDK are pinned in the Cargo manifests. A separate GPUI checkout is optional for the pinned-dependency workflows below.

### Desktop preview

```sh
git clone https://github.com/1jehuang/jcode-mobile.git
cd jcode-mobile
justrust run
```

The desktop app opens a phone-sized window and can connect to a real backend. Launching it is not an offline test.

For the native Wayland touch-preview workflow using pinned dependencies:

```sh
GPUI_LOCAL=0 ./scripts/touch-preview.sh
```

The helper defaults to a local `~/gpui` checkout when `GPUI_LOCAL=0` is omitted. See [Touch preview](docs/TOUCH_PREVIEW.md) for configuration and input limitations.

### Checks and tests

```sh
justrust check
justrust test -p jcode-mobile-core
GPUI_LOCAL=0 ./scripts/mobile-fuzz.sh
```

The mobile fuzz launcher runs the app's widget tests headlessly and serially rather than launching the application. Its dependency resolution is offline, so the required dependencies must already be cached.

To exercise the theme, motion, and text-scale matrix:

```sh
GPUI_LOCAL=0 ./scripts/mobile-fuzz.sh --matrix
```

See [Mobile fuzzing](docs/MOBILE_FUZZING.md) for replay controls, environment requirements, and coverage limits.

### iPhone builds

`scripts/ios-bundle.sh` builds and packages an iPhone app into `target/ios/JcodeMobile.ipa`.

This is a specialized workflow, not a standalone bootstrap script. It expects Apple SDK and cross-compilation tooling on Linux, or Xcode tooling on macOS. Device installation also needs signing and provisioning configuration. The Linux path currently selects Rust `1.98.1` and expects an SDK under `~/.swiftpm/swift-sdks/darwin.artifactbundle`.

```sh
CARGO=justrust ./scripts/ios-bundle.sh
```

For simulator packaging, the script supports `SIM=1`. The device development helper, `scripts/ios-dev.sh`, additionally expects a local `~/gpui` checkout, `xtool`, and `pymobiledevice3`.

For the managed Linux VM, see [Cloud iOS builds](docs/CLOUD_IOS_BUILD.md). The isolated cloud runner builds and signs an IPA without uploading another TestFlight release.

### Android builds and emulators

Android is being rebuilt around the same GPUI application used by iOS, with a new Android platform backend in the shared GPUI fork. The separate Java widget interface and its JNI session adapter have been withdrawn. Earlier Java-shell test results are not validation of the replacement GPUI application.

The Android SDK, NDK, JDK, and API 30/35 emulator images remain installed for development. Release readiness and publication require fresh validation of the actual shared GPUI application.

## Repository layout

| Path | Purpose |
| --- | --- |
| `src/` | GPUI application, mobile interface, and platform integration |
| `crates/jcode-mobile-core/` | UI-independent connection, account, session, and synchronization logic |
| `assets/` | Bundled fonts and icons |
| `ios-res/` | iOS resources and privacy manifest |
| `ios-ext/` | iOS extension sources |
| `android/` | Android native application packaging and platform services |
| `scripts/` | Preview, testing, packaging, and device tooling |
| `docs/` | Focused development and integration guides |
| `appstore/` | App Store assets and metadata |

## Further reading

- [Cloud machine and GitHub access](docs/CLOUD_MACHINE.md)
- [Touch preview](docs/TOUCH_PREVIEW.md)
- [Mobile fuzzing](docs/MOBILE_FUZZING.md)
- [Synced continuation](docs/SYNCED_CONTINUATION.md)
- [Push notifications](docs/PUSH.md)
- [iOS extensions](docs/IOS_EXTENSIONS.md)
- [Connection latency](docs/CONNECTION_LATENCY.md)
- [Local self-hosted prototype](docs/LOCAL_SELF_HOSTED_PROTOTYPE.md)

## Contributing

Small, focused changes are welcome. Include reproduction steps for bugs, describe any backend or device prerequisites, and run the relevant checks before submitting a pull request. Never commit account tokens, SSH private keys, signing credentials, or provisioning secrets.
