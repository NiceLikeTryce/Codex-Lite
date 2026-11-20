# Codex Lite

**A lightweight native Windows client for Codex.** A small Rust and Win32 interface runs on the official Codex app server and uses your existing ChatGPT sign-in and local chats.

## About 20 MB vs. 1,800 MB

On the owner's Windows setup, the rough reference was **20 MB for the Codex Lite interface versus 1,800 MB for the full ChatGPT desktop session**. The Lite figure is for the interface alone. The official app server, optional WebView, and active work have their own memory costs. RAM use varies with the session and measurement method.

A separate process-tree spot check measured about **175 MB for Lite and its child processes versus 2,529 MB for ChatGPT desktop and its child processes** using summed Windows working sets. Both were running on the same machine.

Codex Lite keeps a minimalist layout while covering most day-to-day Codex work. It supports chat and diffs, model and reasoning selection, pinned and searchable chats, workspace selection, scheduled tasks, usage, and remote controls. Personalize themes, backgrounds, keyboard shortcuts, text size, and window behavior from Settings.

## Install and update

1. Install the official Codex app or CLI and sign in to ChatGPT.
2. Download `Codex-Lite-windows-x64.exe` from [Releases](https://github.com/NiceLikeTryce/Codex-Lite/releases) and put it in `C:\CodexLite`. Make sure your Windows account can write to that folder.
3. Install [GitHub CLI](https://cli.github.com/) and run `gh auth login` with an account that can read this repository.

Open **Settings → General** to check for updates. **Update available** appears below the button when a newer stable tagged release is ready. Select **Install update**, then **Restart App** to reopen Lite in the same position and size. The updater verifies the release asset's SHA-256 before replacing the executable and keeps the previous executable as a `.bak` file. Checks happen from Settings, with no scheduled updates.

Use **Settings → Connections → Allow remote access** in the main window. This saves Remote access for the signed-in account so paired devices can reconnect after Lite restarts. **Paired devices** lets you select a device in Lite, change its local display name, or remove its access.

In **Settings → General**, **Default workspace** starts at `C:\CodexLite\Workspace` on a fresh install. **App data folder** starts at `C:\CodexLite` and controls Lite preferences, sketches, its account analytics browser profile, and default file-dialog locations. After changing the app data folder, restart Lite to use the selected folder’s profile. Both folder selections carry forward through in-app updates. The official Codex profile provides shared chats, sign-in, and global instructions.

## Build from source

Use Windows x64, the Rust MSVC toolchain, and the Windows SDK. Open a Visual Studio Developer Command Prompt or a shell where `rc.exe` is available and run `cargo build --release --locked`.

To publish a release, bump the Cargo version and Windows version metadata, then tag the release `vMAJOR.MINOR.PATCH` and attach the Windows x64 executable as `Codex-Lite-windows-x64.exe`.
