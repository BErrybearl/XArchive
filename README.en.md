# XArchive

[![CI](https://github.com/BErrybearl/XArchive/actions/workflows/ci.yml/badge.svg)](https://github.com/BErrybearl/XArchive/actions/workflows/ci.yml)

[简体中文](README.md)

XArchive is a personal archive tool for X. It ships as a single portable Windows executable built in Rust, with a local WebUI that runs in your default browser. No WebView2 or Node.js is required. The interface is currently in Simplified Chinese.

## Features

- Run full archives or incremental updates for individual accounts, queue work across accounts, or update the entire archive with one click. Filter by content, quality and UTC date, track progress and retry failures.
- New indexes in SQLite schema v7 and server-side pagination for the gallery, failure list and run history keep the interface responsive for large accounts and long-running jobs. Browse images, videos, GIFs and posts in the gallery, view original images in a lightbox and stream videos.
- Run history and UI preferences such as theme, page size and the last selected account are stored in the local data directory. They survive clearing the browser cache.
- Paste your `auth_token` and `ct0` manually to sign in. Windows DPAPI encrypts the saved credentials. Removing automatic browser-based cookie extraction reduces the risk of antivirus false positives.
- Import legacy archives, verify and manage account data, and export full or incremental copies. Browse media directly in folders grouped by account and month or by account and media type.

## Install and use

On Windows 10 or 11, put `XArchive.exe` in a writable folder or extract the optional release ZIP, then double-click the EXE. You can also start it from the command line.

```text
XArchive.exe serve [--port 8765] [--no-open] [--data <directory>]
```

The service listens only on `127.0.0.1`, looks for an available port starting at `8765` by default, and opens your default browser. Starting it again with the same data directory reuses the running instance. Open-source licenses are available in the About panel.

Initialize the data directory, sign in, then add an account and start a full archive. The [user guide (Simplified Chinese)](使用说明.md) covers archiving, exports, backups and updates. See the [changelog (Simplified Chinese)](CHANGELOG.md) for version changes. To update, replace the EXE.

## Build from source

Use Windows and the stable Rust MSVC toolchain (Rust 1.90+), with Cargo on `PATH`. Cargo embeds the WebUI directly, with no separate frontend build.

```powershell
cargo build --release --manifest-path src-tauri/Cargo.toml --locked
```

The portable executable is `src-tauri/target/release/xarchive.exe` with the default Cargo target directory. See [CONTRIBUTING.md](CONTRIBUTING.md) for checks and packaging commands.

## Data and privacy

Archives, settings and encrypted sign-in data stay on your computer. XArchive sends authenticated requests to X when you archive content and downloads media from their source servers. Protect your data directory and backups. Moving to another computer or Windows user generally requires signing in again.

## Disclaimer

XArchive is an unofficial project and is not affiliated with, endorsed by or sponsored by X Corp. It uses internal interfaces of the X website, which can change without notice. Its use may violate X's Terms of Service and may cause account restrictions or suspension. You assume these risks.

This project is intended for personal backup and archiving only. Respect content copyright and access restrictions. Do not use it for redistribution or large-scale scraping. Deleted or inaccessible content cannot be guaranteed to be archived. The software is provided without warranty. See the license for details.

## Acknowledgments and license

Thanks to [CandyACE/x-downloader](https://github.com/CandyACE/x-downloader), licensed under MIT, for the original downloader and the basis for the legacy implementation. Its MIT notice and dependency notices are retained in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Copyright (c) 2026 BErrybearl. XArchive's own code is licensed under the [MITNC-1.0 License](LICENSE). Third-party components retain their respective licenses.
