# <img src="src/lib/assets/res/svg/logo.svg" alt="Spyble" width="32" height="32"> Spyble

A Matrix client forked from Sable, written in Rust and Svelte.
This fork adds **local message archive** — opt-in retention of deleted messages and full edit history on your device.

Join the Matrix space at [#spyble:gitseas.github.io](https://matrix.to/#/#spyble:gitseas.github.io) for discussions and help.

---

# Installation

Pre-built packages are available from [GitHub Releases](https://github.com/gitseas/sable-next/releases/latest).

## Android

Download the `*-android-aarch64-foss-release.apk` from the latest release and install via `adb` or your file manager:

```bash
adb install spyble-0.1.2-android-aarch64-foss-release.apk
```

Or use [Obtainium](https://obtainium.imranr.dev) with this repository's releases.

## Desktop (Linux)

### AppImage (recommended)

Download `spyble-<version>-x86_64.AppImage`, make it executable, and run:

```bash
chmod +x spyble-0.1.2-x86_64.AppImage
./spyble-0.1.2-x86_64.AppImage
```

### Debian / Ubuntu

```bash
sudo dpkg -i spyble-0.1.2-amd64.deb
sudo apt-get install -f  # install dependencies if needed
```

### Fedora / RHEL / openSUSE

```bash
sudo dnf install ./spyble-0.1.2-x86_64.rpm
# or
sudo rpm -i spyble-0.1.2-x86_64.rpm
```

### Arch Linux (pacman package)

```bash
sudo pacman -U spyble-0.1.2-1-x86_64.pkg.tar.zst
```

### From source (Nix)

```bash
nix run git+https://github.com/gitseas/sable-next#spyble-desktop
```

---

# Features

## Local Message Archive (Opt-in)

Spyble can locally retain deleted message content and complete edit history on your device. This is **disabled by default** and must be explicitly enabled per-account/per-device.

Enable under **Settings → Privacy → Local message archive**:

- **Retain deleted messages locally** — Keeps decrypted message content after a sender deletes it, showing it with a muted deletion badge.
- **Record message edit history locally** — Preserves the original and every edit received by this device for the version history dialog.

When enabled, Spyble archives the original plaintext immediately after decryption, so later redactions, edits, or app restarts never lose retained content. On Android, push-delivered events are also decrypted and archived by the native background process while the app is closed, including when notification banners are disabled. A short background sync records related edits and redactions. For best Android coverage, allow message pushes in rooms you want archived; an event that produces no push cannot wake the closed app.

On desktop, enabling either archive feature automatically uses **Close to tray**, so closing the window hides Spyble while its existing native core continues syncing. Choose **Quit Spyble** from the tray to stop it. This is best-effort client-side retention: fully quitting the app, powering off the device, or having every device offline can still miss messages. Plaintext already redacted before an authorized device received and decrypted it cannot be recovered retroactively.

Deleted messages display the latest retained revision with a muted deletion badge. The `(edited)` button opens a chronological history showing **Original** and every retained revision, merged with any server-provided revisions.

Archive data is stored in your encrypted local SQLite database (SQLCipher on desktop, OPFS on web) and is **never synced to other devices or the server**. Only an explicit **Clear local message archive** action (with confirmation) removes retained content; content-free replay markers are retained so the archive is not repopulated from local cache after restart.

## End-to-end Encryption

Spyble uses Matrix's end-to-end encryption by default. All messages in encrypted rooms are encrypted on your device before being sent, and only the recipients can decrypt them. Spyble supports cross-signing, verification, and key backup.

---

# Downloads

[![Latest Release](https://img.shields.io/github/v/release/gitseas/sable-next?label=Latest%20Release&style=for-the-badge)](https://github.com/gitseas/sable-next/releases/latest)
[![Download APK](https://img.shields.io/badge/Download_APK-6B7280?style=for-the-badge&logo=android&logoColor=white)](https://github.com/gitseas/sable-next/releases/latest)

---

# Getting Started with Development

Clone the repository:

```bash
git clone https://github.com/gitseas/sable-next.git
cd sable-next
```

[Mise](https://mise.jdx.dev) manages Node, pnpm, and Rust. The WASM build also needs `clang` and `llvm-ar` on your `PATH`. After [installing mise](https://mise.jdx.dev/installing-mise.html), run:

```bash
mise install
mise run setup    # pnpm install + git hooks
mise run dev      # SvelteKit on http://localhost:3000
```

`mise run dev` builds the development WASM bundle first. While editing Rust in another terminal, run `mise run wasm:watch`; Vite reloads after each regenerated bundle. Production builds generate the optimised WASM bundle automatically.

```bash
mise exec -- pnpm test:e2e
```

builds WASM in `src/generated/wasm-e2e/`, so you can leave the dev server running.

Run `mise tasks` for the full list.

## Building without mise

Put Node, pnpm, Rust (with the `wasm32-unknown-unknown` target), `wasm-bindgen-cli` (the version in `Cargo.lock`), `clang`, `llvm-ar`, and binaryen on your `PATH`, then run:

```bash
pnpm install
pnpm build
```

---

## Apps

- **Desktop** (Windows, macOS, Linux): Electron — see [`electron/README.md`](electron/README.md)
- **Android**: Tauri — see [`src-tauri/README.md`](src-tauri/README.md)

Build commands:

```bash
mise run electron             # Build web assets and start desktop app
mise run electron:package     # Package desktop app for this platform
mise run tauri:setup          # Shared Rust/system dependencies, including Linux packages
mise run tauri:icons          # Regenerate native icons after changing the logo SVG
mise run tauri:setup:android  # Android: SDK packages + NDK
```

---

## Contributing

See [`CONTRIBUTING.md`](CONTRIBUTING.md).

## License

AGPL-3.0-or-later, with an additional permission for App Store executables under MPL 2.0 (See [`LICENSE`](LICENSE)).