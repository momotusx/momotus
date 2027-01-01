<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/readme/shelf-light.png">
    <img src="docs/readme/shelf-dark.png" alt="Momotus, a hand-drawn motmot" width="100%">
  </picture>
</p>

<h1 align="center">Momotus</h1>

<p align="center">
  A media app for Stremio addons, on your phone, your TV and your computer.<br>
  Your library and where you left off follow you, end-to-end encrypted.<br>
  Free and open source: no ads, no account, no paid tier.
</p>

<p align="center">
  <a href="https://github.com/momotusx/momotus/releases">Releases</a> ·
  <a href="#features">Features</a> ·
  <a href="#build-from-source">Build from source</a>
</p>

<div align="center">
<table>
  <tr>
    <td align="center" width="200"><a href="https://github.com/momotusx/momotus/releases"><picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/tile-android-light.svg"><img src="docs/readme/tile-android-dark.svg" alt="" width="44"></picture></a><br><b>Android</b><br><sub><a href="https://github.com/momotusx/momotus/releases">64-bit APK</a></sub></td>
    <td align="center" width="200"><a href="https://github.com/momotusx/momotus/releases"><picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/tile-androidtv-light.svg"><img src="docs/readme/tile-androidtv-dark.svg" alt="" width="44"></picture></a><br><b>Android TV</b><br><sub><a href="https://github.com/momotusx/momotus/releases">TV and Fire TV APK</a></sub></td>
    <td align="center" width="200"><a href="#build-from-source"><picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/tile-mac-light.svg"><img src="docs/readme/tile-mac-dark.svg" alt="" width="44"></picture></a><br><b>Mac</b><br><sub><a href="#build-from-source">Build with Xcode</a></sub></td>
  </tr>
  <tr>
    <td align="center" width="200"><a href="#build-from-source"><picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/tile-ios-light.svg"><img src="docs/readme/tile-ios-dark.svg" alt="" width="44"></picture></a><br><b>iPhone and iPad</b><br><sub><a href="#build-from-source">Build with Xcode</a></sub></td>
    <td align="center" width="200"><a href="#build-from-source"><picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/tile-tvos-light.svg"><img src="docs/readme/tile-tvos-dark.svg" alt="" width="44"></picture></a><br><b>Apple TV</b><br><sub><a href="#build-from-source">Build with Xcode</a></sub></td>
    <td align="center" width="200"><a href="https://github.com/momotusx/momotus/releases"><picture><source media="(prefers-color-scheme: light)" srcset="docs/readme/tile-pc-light.svg"><img src="docs/readme/tile-pc-dark.svg" alt="" width="44"></picture></a><br><b>PC</b><br><sub><a href="https://github.com/momotusx/momotus/releases">Windows installer</a> or <a href="#build-from-source">in a browser</a></sub></td>
  </tr>
</table>
</div>

## Why Momotus

- **Free, all of it.** No subscription, no ads, no in-app purchase and no donation ask. Profiles and offline downloads come free, not as a paid extra.
- **A torrent plays in seconds.** On an iPhone 13 Pro, a public-domain film was ready in 5.8 s and showed its first frame at 6.2 s. [Measurement](bench/local-network/prompt.jsonl)
- **Light on an old TV stick.** On a 2018 Fire TV Stick 4K, cold starts took 0.791 to 1.751 s, Home used 127 MB of memory and playback 160.6 MB (debug build). [Measurement](bench/m6/journey-android.jsonl)
- **Smooth in a browser.** Home scrolls at 60 fps in Chromium, in the desktop and TV layouts: p99 frame time 16.8 ms. [Measurement](bench/web/scroll.jsonl)

## Compared

| | Momotus | Stremio | Nuvio |
|---|---|---|---|
| Price | **Free, nothing paid** | Free, with a paid Supporter plan | Free, with a paid Supporter plan (cosmetic extras) |
| Stremio addons | Yes | Yes | Yes |
| Installable plugins | Yes, Nuvio plugin repositories | No (addons run no local code) | Yes, sideloaded builds |
| Android phone | Yes | Yes | Yes |
| Android TV and Fire TV | Yes | Yes | Yes |
| iPhone and iPad | From source | Sideload, AltStore PAL in the EU, Brazil and Japan | Sideload |
| Apple TV | From source | Sideload | No |
| LG TV | Sideload, Developer Mode (not yet tested on a TV) | Yes, 2020 and later models | Sideload, with its own installer |
| Mac | From source | Yes | Alpha |
| Web browser | From source | Yes | No |
| End-to-end encrypted sync | **Yes** | No | No |
| Torrent engine built in | Yes | Yes | Yes, off by default |
| Profiles | Yes | Yes, with the paid Supporter plan | Yes |
| Offline downloads | Yes, on phones and computers | Yes, with the paid Supporter plan | Yes, on mobile |
| Dual subtitles | Yes | Not found | Not found |
| TV sign-in by QR code | Yes | Yes | Yes |
| Account needed | No | No (guest mode) | No (anonymous sign-in) |
| Licence | AGPL-3.0-or-later | Web app GPL-2.0, core MIT | GPL-3.0 |

<sub>Checked on 8 November 2026 against each project's own site, docs and source code. [Sources](docs/readme/comparison-sources.md)</sub>

## Features

| | |
|---|---|
| **Addons** | Works with Stremio addons. Add one by its link; Home, Discover and Search fill from the addons you have. |
| **Sync** | Your library, progress and addons follow you to every device, end-to-end encrypted. Add a device by scanning the code it shows. |
| **Player** | Picks a version that plays and moves on when one stalls. Subtitles with search, timing and the languages you use. |
| **Torrents** | A built-in engine plays torrent sources inside the app, with no separate streaming server, on phones and on Fire TV alike. |
| **Plugins** | Add Nuvio plugin repositories, or browse addons and plugins in one place. |
| **Profiles** | A profile per person, with an optional PIN, kids profiles, and an Incognito profile that keeps nothing. |
| **Downloads** | Save a film or a season to watch offline, subtitles included, on phones and computers. |
| **Skip** | Skip intro, recap and credits. The next episode starts on its own, and you can cancel it. |
| **Debrid** | Real-Debrid, AllDebrid, TorBox and Premiumize. |
| **Trakt** | Sign in with a code, even on a TV. What you watch is scrobbled as you watch it. |
| **Import** | Bring your library over from a Stremio account. |

## Install

**Android, Android TV and Fire TV.** Download the APK from the newest release on the [Releases](https://github.com/momotusx/momotus/releases) page, open it on the device and allow installs from that source. `momotus-android-arm64-phone.apk` is for phones, tablets and 64-bit TVs; `momotus-android-armv7-firetv.apk` is for 32-bit devices such as Fire TV sticks.

**Windows.** Download `momotus-windows-x64-<version>-setup.exe` from the newest release on the [Releases](https://github.com/momotusx/momotus/releases) page and run it; it needs no administrator. The installer is not signed, so Windows may warn first: choose More info, then Run anyway. New versions install themselves when you close the app.

**LG TV (webOS).** Download `momotus-webos-<version>.ipk` from the newest release on the [Releases](https://github.com/momotusx/momotus/releases) page. Turn on Developer Mode on the TV with LG's Developer Mode app (it needs an LG developer account), then install the IPK with the [webOS Dev Manager](https://github.com/webosbrew/dev-manager-desktop) app, or with LG's command line tools: `ares-setup-device` once, then `ares-install momotus-webos-<version>.ipk`. webOS 6 (2021 models) and newer are expected to work; it has not been tested on a TV yet. Developer Mode lapses after 1000 hours unless renewed in its app, and the TV then removes the app.

**Mac.** Build it with Xcode (below). It needs macOS 15 or later.

## Build from source

You need [Rust](https://rustup.rs) and [Bun](https://bun.sh).

```sh
git clone https://github.com/momotusx/momotus && cd momotus
```

**In a browser, on any computer.** The web app talks to the core over a local socket.

```sh
(cd apps/web && bun install && bun run build)
MQ_STATIC=apps/web/dist cargo run --release -p mq-bridge --features torrent
```

Then open http://127.0.0.1:7777.

**A TMDB token for the app builds.** The Apple and Android builds need a free [TMDB](https://www.themoviedb.org/settings/api) API read access token. Put it in `.env.tmdb.local` at the repository root (the file is ignored by git):

```sh
echo 'MARQUEE_TMDB_READ_TOKEN=<your token>' > .env.tmdb.local
```

**iPhone, iPad, Apple TV and Mac.** Needs Xcode and [XcodeGen](https://github.com/yonaskolb/XcodeGen).

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-tvos
cargo install --path apps/android/tools/uniffi-bindgen --locked
apps/apple/scripts/build-core.sh --tvos
xcodegen generate --spec apps/apple/project.yml
open apps/apple/Marquee.xcodeproj
```

Pick the iOS, tvOS or macOS scheme and your signing team.

**Android.** On a Mac, with JDK 21, the Android SDK and NDK 27.1.12297006.

```sh
rustup target add aarch64-linux-android armv7-linux-androideabi
cargo install cargo-ndk
cargo install --path apps/android/tools/uniffi-bindgen --locked
apps/android/scripts/build-core.sh
apps/android/scripts/gw.sh :app:assembleRelease
```

The APKs land in `apps/android/app/build/outputs/apk/release/`.

**Your own sync relay.** Devices sign up with the invite code. Behind a TLS proxy, add `--trust-proxy`.

```sh
cargo run --release -p mq-sync-server -- --db relay.db --listen 0.0.0.0:8787 --invite <code>
```

If you run a modified relay for other people, the licence requires you to offer them its source code.

## Licence

AGPL-3.0-or-later, see [LICENSE](LICENSE). Momotus is not affiliated with Stremio or Nuvio.

Momotus hosts, provides and indexes no content. What it plays comes from the addons you choose to add; you are responsible for using them within the law where you live.

Code under `vendor/` and `apps/apple/Vendor/` keeps its own licence (Apache-2.0, LGPL-3.0); see the LICENSE and NOTICE files there.

Additional permissions under section 7 of the GNU AGPL version 3:

- If you modify Momotus, or any covered work, by linking or combining it with the Google Play services and Google Identity Services client libraries for Android (or a modified version of those libraries), containing parts covered by the terms of their own licence, the licensors of Momotus grant you additional permission to convey the resulting work.
- You may convey Momotus, or a work based on it, through an application store whose terms add restrictions on the recipient's use of the software, such as Apple's App Store or Google Play, provided its Corresponding Source stays available as the licence requires.

Bug reports are welcome in Issues. Code contributions are not accepted yet.
