<p align="center">
  <img src="docs/assets/images/logo.svg" alt="ZapFast Plus logo" width="96" height="96">
</p>

<h1 align="center">ZapFast Plus</h1>

<p align="center">Personal fork of <a href="https://github.com/crmne/zapfast">ZapFast</a> (v0.21.3) with GB-inspired privacy, productivity, media, status, and interface options.</p>

<p align="center">
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Built_with-Rust-e01616" alt="Built with Rust"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-111114" alt="MIT license"></a>
</p>

<p align="center">
  <a href="https://discord.gg/8MnXbuKWaq">
    <img src="https://img.shields.io/badge/Join_Discord-Community_(EN_%7C_PT_%7C_ES)-5865F2?style=for-the-badge&logo=discord&logoColor=white" alt="Join Discord Community" height="44">
  </a>
  <a href="https://ko-fi.com/apolinario">
    <img src="https://img.shields.io/badge/Support_on_Ko--fi-Donate-FF5E5B?style=for-the-badge&logo=ko-fi&logoColor=white" alt="Support on Ko-fi" height="44">
  </a>
</p>

<p align="center">
  Support, release notes, and community discussions on the <a href="https://discord.gg/8MnXbuKWaq"><strong>ZapFast &amp; InstaFast Plus Discord Server</strong></a>. If you enjoy this project and want to help keep it going, consider <a href="https://ko-fi.com/apolinario"><strong>donating on Ko-fi</strong></a>.
</p>

## Install on Arch Linux

```sh
yay -S zapfast-plus-bin
```

Prebuilt release for `x86_64` and `aarch64`. Also on the AUR as
`zapfast-plus` (builds the release tag from source) and `zapfast-plus-git`
(development branch). Without an AUR helper:

```sh
git clone https://aur.archlinux.org/zapfast-plus-bin.git && cd zapfast-plus-bin && makepkg -si
```

Other platforms can use the [releases page](https://github.com/lucasapolinarioo/zapfast-plus/releases) or [build from source](#build-and-install-on-linux).

## About this fork

ZapFast Plus is an unofficial personal fork of [crmne/zapfast](https://github.com/crmne/zapfast) maintained by [Lucas Apolinário](https://github.com/lucasapolinarioo) (upstream ZapFast by [Carmine Paolino](https://paolino.me)), written in Rust with [egui](https://www.egui.rs), [fastframe](https://fastframe.dev), and [whatsapp-rust](https://github.com/oxidezap/whatsapp-rust). It is not affiliated with ZapFast upstream, WhatsApp, or Meta.

Original copyright, license terms, and third-party notices remain in [LICENSE](LICENSE) and [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). The auto-updater in `src/updates.rs` points to `lucasapolinarioo/zapfast-plus` so upstream ZapFast releases do not overwrite fork builds.

## What this fork adds

All extra controls live under the GB sections in Settings and in chat/message context menus.

### Privacy and discretion
- Ghost mode master switch (freezes online presence, hides second tick, hides typing indicator, and blocks read, played, and status receipts)
- Freeze last seen / online presence
- Hide second tick (keeps delivery receipts in passive `inactive` mode and blocks read and played receipts from ZapFast Plus; if the primary phone is online, WhatsApp on the phone still sends its own delivery receipt)
- Send read receipts only after replying in a chat
- Anti-delete messages (keeps local copy when a sender revokes a message and marks the bubble)
- Anti-delete status (retains captured status updates locally even if revoked)
- View-Once preservation: automatically decrypts and caches incoming view-once photos, videos, and voice notes locally when media keys arrive, with unlimited replay, one-click Save as, suppressed played receipts, and an optional click-to-reveal mask. Preserved View-Once files are stored unencrypted at rest in the local media cache (under the user's app data directory) and indexed in the local SQLite archive; users can permanently remove them by deleting the message locally, clearing the media cache in **Settings > Storage**, or removing the local data/cache folder.
- Opt-in Android pairing mode for View-Once compatibility (desktop-only): ZapFast Plus is a desktop application for Linux, Windows, and macOS only (there is no native Android app). This option changes the desktop companion's session registration profile (`ClientProfile::android("13")` / `smb_android("13")` and `PlatformType::ANDROID_PHONE`) so WhatsApp delivers live View-Once media keys to the desktop client (requires unlinking and scanning the QR code again).
- Anonymous status viewing (suppresses status read receipts)
- Screen privacy blur mode (`Ctrl+Shift+B`) for the chat list, with an optional toggle to blur open message bubbles until hovered
- Per-contact and per-group custom privacy overrides (hide blue ticks, hide second tick, hide typing/recording, hide status views, preserve view-once, and per-group Ghost mode)
- Per-contact call blocker (reject or silence calls from specific contacts) plus optional unknown-caller blocking
- Always-online mode (periodic `available` presence heartbeat while connected, respecting Ghost mode and DND)
- Internal Do Not Disturb (DND) mode (pauses the WhatsApp connection cleanly and silences notifications while keeping local chats readable offline, with a quick toggle on the rail)
- Notification protection (separate toggles to hide sender name, message preview, and caller identity across messages, calls, reminders, and status alerts)
- App Lock and Locked Chats support Password, PIN (4–8 digits), and 3x3 Pattern lock (salted PBKDF2-HMAC-SHA256 with domain separation, numeric keypad, and interactive pattern grid with collinear midpoint insertion)
- Additional inactivity auto-lock intervals (1, 5, 15, 30, and 60 minutes)

### Messaging and productivity
- Scheduled messages (dispatched automatically while the app is open)
- Keyword and time-window auto-replies (with a 5-minute cooldown per chat)
- Quick message to an unsaved phone number
- Multi-chat broadcast dialog
- Quick reply `/shortcut` templates (space-triggered inline expansion or on send)
- Inline message translation inside the bubble (selectable target language)
- Confirmation dialogs before sending stickers, sending voice notes, or starting calls
- Option to hide call buttons from the chat header
- Enhanced voice and video call device switching: switch microphone, speaker, and webcam live during calls or before accepting, save preferred call devices in **Settings → Calls**, responsive compact **Devices** panel for main and pop-out windows, and Windows DirectShow virtual camera support (e.g. NVIDIA Broadcast, OBS Virtual Camera, Streamlabs, VTubeStudio)
- Built-in cross-platform **Screen Sharing** during voice and video calls (with an interactive monitor & application window thumbnail preview picker on Windows, display capture on macOS/Linux, automatic 1:1 voice-to-video upgrade, non-mirrored local preview, and automatic camera restoration when stopping)
- Message reminders (15 minutes, 1 hour, or tomorrow) with desktop notifications and in-app banners
- Forward without the forwarded tag (globally or per dispatch) and forward audio as freshly recorded voice notes (re-encoded to clean Opus PTT without forwarded metadata)
- Voice changer for voice notes with 8 built-in FFmpeg presets (Robot, Deep, Chipmunk, Echo, Slow, Fast, Underwater, Helium) selectable in the recording strip and previewable before sending
- Selective message cleanup (filter archived messages by chat, media type, and age with starred/pinned exclusions, impact preview, and optional cached media removal)
- Integrated HTTP/HTTPS link browser/reader in pure Rust with history navigation, address bar, clickable links, inline images, and open-externally control
- Advanced group management (member search and role filters, Creator badge, copy list and CSV export, one-click `@all` and `@admins` mentions, bulk admin actions, join request approval/rejection, and inline invite QR code preview)
- Local backup and restore via SQLCipher-safe `.zfbackup` archives and encrypted device-to-device history transfer via `.zftransfer` bundles (idempotent merge and media path remapping without ever copying `session.db`)

### Media, audio, stickers, and status
- Built-in status viewer with anonymous viewing, one-click media download, HD photo/1080p video status publishing, automatic 30s/60s FFmpeg splitting for long status videos, and new status notifications with per-contact watch lists
- Native in-app full-window video viewer for videos, GIFs, video attachments, and captured status videos (with automatic background FFmpeg compatibility transcoding for HEVC/H.265, VP9, AV1, `.mov`, `.mkv`, and `.webm` using GPU `-hwaccel auto` with CPU fallback)
- Bulk export of downloaded media from the open conversation (automatically queues missing items for download)
- Custom voice playback speeds (`1x`, `1.25x`, `1.5x`, `1.75x`, `2x`, `2.5x`)
- Full WhatsApp audio sticker support (`audio_sticker_message` and `StickerMessage.audio`), including automatic startup backfill of older archived `Unsupported: message` rows, continuous default animation in chats, opening the sticker modal on sticker click, and playing/pausing audio when clicking the audio badge
- All animated stickers (regular animated WebP, Lottie, and audio stickers) play continuously by default in conversations and auto-play in the sticker picker and pack previews without requiring hover
- Built-in Video / Audio Sticker Maker accessible from the bottom-left navigation rail and sticker picker: supports static images (PNG, JPG, WebP), animated images (GIF, animated WebP), and video clips (MP4, WebM, MOV, MKV) with interactive square cropping, real-time Start frame scrubbing, 30 FPS live preview with audio, optional audio extraction (`.audio.ogg` Opus sidecar), custom sticker pack names, strict `<= 500 KB` mobile compliance, managed FFmpeg resolution, GPU hardware decoding (`-hwaccel auto` with CPU fallback), binary search over quality tiers, and parallel audio extraction; audio sticker favorites stay local with audio and offer an optional "Save with audio on phone" send-to-self action
- Larger videos, large files up to 2 GB, and batch sending up to 90 photos simultaneously with disk-streaming encryption/upload, smart video transcoding or document routing, bounded background thumbnails, 4-permit upload concurrency, and collapsed batch upload strips
- Per-chat media visibility controls (click-to-reveal masking in chat and gallery, private cache routing, and media export protection)
- Advanced download manager (per-media-type auto-download rules, configurable MB ceiling, concurrency limits, per-chat download policies, pause/resume queue, and per-item cancellation)
- Full automatic sticker synchronization on login / QR scan (favorites via `RegularLow` AppState snapshot replay plus recent and chat stickers), along with a manual "Sincronizar figurinhas" button in the sticker menu to force a fresh resync at any time
- Save stickers directly as PNG or original WebP from the context menu
- High-quality JPEG (quality 98) when converting PNG, WebP, or clipboard images (original JPEGs are already sent without recompression)

### Interface, updates, and branding
- Default AMOLED Crimson theme with pure black backgrounds (`#000000`), white text and inactive sidebar icons, crimson active controls and accents, and a full-colour black-and-red taskbar/tray icon
- Runtime emoji style switcher (System, Noto, Monochrome, Twemoji, OpenMoji, Apple, Facebook, and custom local PNG/SVG folders) with live preview and cache management
- Automatic update modal with a blurred fullscreen backdrop whenever a new GitHub release is published: detects the user's OS and Linux distribution/package format (Windows MSI/ZIP, macOS Universal DMG, Linux AppImage, `.deb`, `.rpm`, Flatpak, or local binary), verifies SHA-256 checksums, downloads and installs the new release in one click, and restarts while preserving the user's login, chats, stickers, and settings
- Optional GB-style top filter tabs (Chats, Unread, Groups, Favorites) with unread counters
- Unlimited local pinned chats (persisted locally beyond WhatsApp's 3-pin sync limit)
- Contact online alert notifications
- Bubble corner radius slider, message font scale multiplier, and monospace message toggle
- Per-chat custom wallpaper overrides (color or local image)
- Custom ZapFast Plus icon (black circular background, red message outline, red `+` mark) and updated About branding crediting **Lucas Apolinário** alongside **Carmine Paolino**
- Full localization across 12 languages including complete Brazilian Portuguese (`pt-BR`) translations for all ZapFast Plus modules

## Community

Join the official **[ZapFast Plus Discord Server](https://discord.gg/8MnXbuKWaq)** to get help, report bugs, follow release changelogs, and chat with other users and contributors in English, Portuguese, or Spanish.

## Build and install on Linux

Requirements: Rust toolchain (edition 2024, `rust-version = 1.98`), `cmake`, and standard Linux audio/window development libraries (`libasound2-dev` / `alsa-lib`, Wayland/X11, `pkg-config`).

```sh
cargo build --release --locked
./packaging/install-user.sh
```

`packaging/install-user.sh` installs the binary to `~/.local/bin/zapfast`, the icon to `~/.local/share/icons/hicolor/scalable/apps/zapfast.svg`, and the launcher entry (`ZapFast Plus`) to `~/.local/share/applications/zapfast.desktop`.

### Arch Linux (AUR)

Packages: `zapfast-plus-bin` (prebuilt release, recommended), `zapfast-plus`
(builds the release tag from source) and `zapfast-plus-git` (development
branch).

All three install the `zapfast` binary and share its state folder, so remove
`zapfast`, `zapfast-bin` or `zapfast-git` first. The recipes live in
[`packaging/arch-plus/`](packaging/arch-plus/), with update and publish steps in
its [README](packaging/arch-plus/README.md).

To preview the interface without linking an account:

```sh
cargo run --features demo -- --demo
```

## Contributors

- **[Lucas Apolinário](https://github.com/lucasapolinarioo)**: ZapFast Plus maintainer
<!-- FORK-CONTRIBUTORS:START -->
- **[9M2PJU](https://github.com/9M2PJU)**: Arch Linux AUR packaging (`zapfast-plus`, `zapfast-plus-bin`, `zapfast-plus-git`, [PR #1](https://github.com/lucasapolinarioo/zapfast-plus/pull/1))
- **[roubilibo](https://github.com/roubilibo)**: [PR #4](https://github.com/lucasapolinarioo/zapfast-plus/pull/4), [PR #10](https://github.com/lucasapolinarioo/zapfast-plus/pull/10)
- **[JF-C0des](https://github.com/JF-C0des)**: [PR #5](https://github.com/lucasapolinarioo/zapfast-plus/pull/5)
<!-- FORK-CONTRIBUTORS:END -->
- **[Carmine Paolino](https://paolino.me)** and all upstream [crmne/zapfast](https://github.com/crmne/zapfast) contributors

## Disclaimer and license

Using an unofficial WhatsApp client may violate WhatsApp's terms of service and carries account suspension risk. Use at your own risk. WhatsApp is a trademark of WhatsApp LLC.

Licensed under the [MIT License](LICENSE). Notification sounds in `assets/sounds/` come from [Pidgin](https://pidgin.im) under the GPL-2.0 (see [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)).

## Fork Contributors

<!-- FORK-CONTRIBUTORS-WIDGET:START -->
<a href="https://github.com/lucasapolinarioo/zapfast-plus/pulls?q=is:pr%20is:merged%20author:lucasapolinarioo" title="@lucasapolinarioo"><img src=".github/contributors/lucasapolinarioo.svg" width="64" height="64" alt="@lucasapolinarioo" /></a>
<a href="https://github.com/lucasapolinarioo/zapfast-plus/pulls?q=is:pr%20is:merged%20author:9M2PJU" title="@9M2PJU"><img src=".github/contributors/9M2PJU.svg" width="64" height="64" alt="@9M2PJU" /></a>
<a href="https://github.com/lucasapolinarioo/zapfast-plus/pulls?q=is:pr%20is:merged%20author:roubilibo" title="@roubilibo"><img src=".github/contributors/roubilibo.svg" width="64" height="64" alt="@roubilibo" /></a>
<a href="https://github.com/lucasapolinarioo/zapfast-plus/pulls?q=is:pr%20is:merged%20author:JF-C0des" title="@JF-C0des"><img src=".github/contributors/JF-C0des.svg" width="64" height="64" alt="@JF-C0des" /></a>
<!-- FORK-CONTRIBUTORS-WIDGET:END -->
