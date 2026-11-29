# Codex Lite

**A lightweight Windows client for Codex.** Use your existing ChatGPT sign-in and chats through the official Codex app server.

In testing while idle, **Codex Lite’s interface used about 20 MB of RAM**, and the full ChatGPT desktop testing used about **1,800 MB while idle**. The Lite figure excludes the app server and optional web views.

Includes model and reasoning controls, scheduled tasks, usage, and remote access. Customize themes, fonts, shortcuts, and window behavior.

## Browser

Open **+ → Browser** for a web preview beside the chat. Enter a website or local development URL and press Enter. Use **Quote** to add selected page text to your draft.

In chats created with this version, **Share tab** lets Codex inspect, screenshot, click, fill, scroll, and navigate within the current site. **Stop sharing** revokes access. Closing the panel releases its WebView2 controller, and switching chats closes the panel.

## Antigravity mode

Enable Antigravity under **Settings → Connections**, sign in under **Settings → Account**, then open an Antigravity chat. **Settings > Usage** links to Gemini usage limits and Google AI credits. For Antigravity model quotas, use **Settings > Models** in the official app or type `/usage` in the official interactive CLI. To sign out, type `/logout` in the official CLI.

Antigravity chats support image attachments, context usage, file-change previews, and local renaming and archiving. Codex account services, project sharing, remote hosting, and scheduled tasks use the Codex window.

## Screenshots

| Pinned and Other expanded | Pinned and Other collapsed |
| --- | --- |
| ![Three pinned chats, three other chats, and a sample coding conversation](assets/screenshots/groups-expanded.png) | ![Pinned and Other collapsed while the conversation stays open](assets/screenshots/groups-collapsed.png) |
| **Chat list collapsed** | **Settings → Models** |
| ![The conversation and composer centered with the sidebar closed](assets/screenshots/sidebar-collapsed.png) | ![Model defaults and visibility switches in Settings](assets/screenshots/settings-models.png) |

## Install and update

1. Install the official Codex app or CLI and sign in.
2. Download the Windows x64 executable and run it from `C:\CodexLite`. [Releases](https://github.com/NiceLikeTryce/Codex-Lite/releases)
3. For in-app updates, install GitHub CLI and run `gh auth login` with an account that can access this repo. [GitHub CLI](https://cli.github.com/)

Check for updates manually in **Settings → General**. You can also change the workspace and app data folders there.

## Build from source

On Windows x64, use Rust MSVC and the Windows SDK. Run `cargo build --release --locked` from a Visual Studio Developer Command Prompt.
