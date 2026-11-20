# Codex Lite

**A lightweight Windows client for Codex.** Use your existing ChatGPT sign-in and chats through the official Codex app server.

In one test, while idle, **Codex Lite’s interface used about 20 MB of RAM**, and the full ChatGPT desktop session used about **1,800 MB while idle**. The Lite figure excludes the app server and optional web views.

Includes chat and diffs, model and reasoning controls, scheduled tasks, usage, and remote access. Customize themes, fonts, shortcuts, and window behavior.

## Install and update

1. Install the official Codex app or CLI and sign in.
2. Download the Windows x64 executable and run it from `C:\CodexLite`. [Releases](https://github.com/NiceLikeTryce/Codex-Lite/releases)
3. For in-app updates, install GitHub CLI and run `gh auth login` with an account that can access this repo. [GitHub CLI](https://cli.github.com/)

Check for updates manually in **Settings → General**. You can also change the workspace and app data folders there.

## Build from source

On Windows x64, use Rust MSVC and the Windows SDK. Run `cargo build --release --locked` from a Visual Studio Developer Command Prompt.
