# Roblox Archive Dashboard

Native Rust dashboard for the Roblox Archive dashboard API.

## Build locally
Install Rust from https://rustup.rs/, then run `cargo run --release` or `cargo build --release`.

## GitHub auto-updates
The Windows app checks the latest release in `nf4z/rustApp` on startup and every five minutes. It downloads the EXE and SHA256SUMS.txt, verifies the SHA-256 digest, stages the update, then uses a hidden PowerShell helper to replace and restart the executable. The helper retains a backup and restores it if replacement fails.

GitHub Actions builds and publishes a Windows release on every push to main. Releases are versioned `0.1.<run_number>`. The repository must remain public so installed clients can read and download release assets without credentials. The workflow uses the repository-scoped `contents: write` permission.

The first working installation must be a build containing the updater. Older copies of the app cannot gain updater functionality until replaced once.


Release automation is enabled through GitHub Actions. The latest build is published as a GitHub Release when a commit lands on main.

## Larp local relay

The app starts a loopback-only protocol-v2 relay on the first available port in `17676-17700`. Larp automatically probes `/v1/health` across that range, validates the advertised port, then posts heartbeats to `/v1/heartbeat`. The app displays the selected port and accepts remote `apply-config` commands through the existing local bridge. No port needs to be configured manually.

