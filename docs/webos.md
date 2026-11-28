# Nightjar on LG webOS TVs

[Nightjar docs](index.md) › [Get started](index.md#get-started) · [Building](building.md) · [Code map](code-map.md)

Nightjar runs as a native app on LG TVs with webOS 5 or later, including webOS 24, 25 and 26 (for example an LG C5). It streams from PCs running Sunshine or another Moonlight host. You install it in the TV's Developer Mode as an `.ipk`.

## What it does

- **Finds PCs** on your network, or adds one by IP address with the remote's number keys.
- **Pairs** with a PIN that you type into the host's web page. For Sunshine that is `https://<pc>:47990`, then **PIN**.
- **Lists the PC's games** with their covers, and starts or resumes them. It asks before closing a game that is already running.
- **Streams** H.264 or HEVC up to 4K at 120 fps, with HDR10 and stereo or 5.1 sound.
  - The TV's own hardware decoder plays the stream through LG's NDL DirectMedia. This is the same path moonlight-tv uses.
- **Takes input** from game controllers (up to 16, with rumble), USB keyboards, and the Magic Remote's pointer as a mouse.
- **Stream menu:** press **BACK** on the remote, or **Start + Back + LB + RB** on a controller.
  - It offers Back to game, Disconnect (the game keeps running), Quit game, Show statistics, and Send Esc.
- **The TV's own settings:** the remote's settings key opens them at any time, also over a running game. On webOS 26 this also leaves a controller's View button to webOS, which may open LG's Gaming Portal.

The webOS app is smaller than the Android and desktop apps. It has seven settings: Resolution, Frame rate, Bitrate, Video codec, HDR, Surround sound and Statistics. It does not offer the host extensions those apps turn on.

## Install with webOS Dev Manager

1. **Turn on Developer Mode on the TV:**
   1. Install the **Developer Mode** app from the LG Content Store.
   2. Sign in with an LG developer account.
   3. Turn on **Dev Mode Status** and let the TV restart.
   4. Turn on **Key Server**.
2. **Add the TV to Dev Manager:**
   1. Install [webOS Dev Manager](https://github.com/webosbrew/dev-manager-desktop/releases) on your computer.
   2. Add the TV with its IP address and the passphrase the Developer Mode app shows.
   3. On webOS 26, use Dev Manager **1.99.20 or later**. Older versions cannot install on webOS 11.x, which is the version webOS 26 reports.
3. **Install Nightjar:** in Dev Manager open **Apps**, choose **Install**, and pick `com.butterpollo.nightjar_<version>_arm.ipk`.
4. Start **Nightjar** from the TV's home screen.

Developer Mode expires after 50 hours unless you extend it in the Developer Mode app. Dev Manager can extend it for you.

## Build the .ipk

On Linux or macOS, with [rustup](https://rustup.rs) and [zig](https://ziglang.org) installed:

```bash
protocol/build-webos.sh
```

- **Output:** `protocol/target/webos/com.butterpollo.nightjar_<version>_arm.ipk`. The version is the Android app's `versionName`.
- **No LG SDK needed:** zig cross-compiles and links for the TV's 32-bit ARM userland. The app opens NDL DirectMedia and libopus from the TV at run time.
- **SDL comes with the app:** the first build downloads webosbrew's [SDL-webOS](https://github.com/webosbrew/SDL-webOS) 2.30.12, the build moonlight-tv ships. The download is checked against a fixed SHA-256 and packaged in `lib/backports/`. LG's own SDL 2.0.14 does not deliver the remote's arrow keys to the app.
- **`NIGHTJAR_WEBOS_SDL=/path/libSDL2-2.0.so.0`** ships another SDL build instead. **`NIGHTJAR_WEBOS_SDL=system`** ships none and uses the TV's SDL.
- **`NIGHTJAR_WEBOS_OPUS=/path/libopus.so.0`** bundles your own libopus instead of using the TV's copy.

## Troubleshooting

Nightjar writes `nightjar.log` (and `nightjar.log.1` from the run before) to its data folder. It keeps its pairing data and settings there too. **Settings** shows the folder's path at the bottom of the screen.

- **Usual location:** `/media/developer/temp/nightjar/`. Open it in Dev Manager's **Files**. This folder is kept across restarts and reinstalls.
- **Fallback:** if the TV doesn't let the app write there, the log goes to the next writable folder. The log's first lines list the folders it couldn't use.
- **What the log shows:** the first input events (to diagnose remote keys), each stream's start, and any decoder errors. Covers are cached in its `covers/` folder.

- **The app closes right after it starts (webOS 24 and later):** a firmware update can leave Developer Mode's jail without its settings. Turn Developer Mode off, restart the TV and turn it on again.
- **It worked before a webOS update and now hangs:** reinstall the `.ipk`.
- **No PCs appear:** add the PC by its address. Discovery needs mDNS, which some networks block.
- **"No video arrived from the PC":** the PC's firewall must let the stream's UDP ports 47998–48010 through.
- **The picture stutters or blocks up:** turn on **Statistics**, then lower Bitrate or Resolution. A wired connection helps most at 4K and 120 fps.
- **Surround sound shows "Stereo only on this TV":** the TV's NDL output does not report multichannel PCM, so Nightjar asks the PC for stereo.
