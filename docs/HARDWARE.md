# Hardware

Step 0 of the build order (ARCHITECTURE.md §6): what Basar runs on, measured.

## Now: IMX708 wide on pi-bot (2026-11-30)

An Arducam IMX708 wide module — Camera Module 3 Wide compatible: Sony
IMX708, 4608×2592, autofocus (dw9807 voice-coil motor), ~102° horizontal
field of view. It replaced the Camera Module v1 below, and **the swap changed
only `cameras/pi-bot-imx708-wide.json` and the camera's settings in
`dataflows/pi-bot*.yml`** — no code, as AD-1 and AD-6 promised.

| | |
| --- | --- |
| Detected as | `imx708_wide`, by `camera_auto_detect=1`. The seller's note (set it to 0 and add `dtoverlay=imx708`) forces the same driver by hand; not needed here, so `config.txt` is unchanged |
| Modes | 1536×864, 2304×1296, 4608×2592, all 30 fps, all 16:9 full field |
| Basar uses | 640×360 at 15 fps — 16:9, so the whole width; 640×480 would crop the sides |
| Capture settings | `--autofocus-mode continuous`. Until 2026-12-03 also `--rotation 180`, while the module sat upside down on the desk; the user remounted it the right way up and the flip was removed |
| Intrinsics | fx = fy = 259 px from the datasheet FOV — **not measured**, and a wide lens has strong barrel distortion that protocol 2 ignores: bearings are good near the centre, worse at the edges until step 6 calibrates it |
| Running | camera 15 fps, motion on every frame, ~10–17 ms read to event (a smaller frame than before) |
| Cost with faces and objects (2026-12-01) | someone moving at the desk, nobody on the web view: faces 34%, objects 37%, dora 38%, camera node 31%, `libcamera-vid` 16%, web view 18%, motion 11% — all of Basar ~1.9 of 4 cores and ~530 MB; Raneen 72%. A browser on the web view adds ~20–30%. Settings in `dataflows/pi-bot.yml`; why in AD-13 |
| **Cost since AD-15 (2026-12-03): the Pi runs only the camera** | measured with `top` over 4 s, someone at the desk. **pi-bot:** `libcamera-vid` encoding MJPEG q80 24%, dora's daemon 6%, the camera node 2% — Basar ~0.32 of a core, was ~2.45; CPU idle 15% → 67%, load 5.8 → 1.2, memory used 795 → 477 MB; Raneen 64%. **Network:** 22 KB a frame, 4 Mbit/s up over Wi-Fi. **Laptop** (16 cores): faces 29%, objects 18%, dora 9%, decode 5%, motion 2%, web view 2% — ~0.65 of one core, with faces at 5 and objects at 2 looks a second at full resolution. **Latency** (wall clocks NTP-synced): capture → decoded on the laptop 22 ms, → motion 25 ms, → faces/objects 35–55 ms |
| **Hand range (2026-12-03)** | `tools/hand-range.py`, open palm, 640×360: found in ~70% of frames to ~1.3 m (hand 26–81 px wide), 18% at ~1.7 m (~20 px). Distances from the face's size with fx = 259 — the user confirmed they did not pace the distances asked, so these, not the asked 1–4 m, are right. **Usable to ~1.3 m** |
| Cost, web view in the service (2026-11-30) | nobody watching: web view 11% of one core and 139 MB, all of Basar ~83% and 267 MB; a browser open: web view ~30%, Basar ~105%. Raneen 66–68% throughout. The web view is the one Python node and the biggest memory cost — remove it from `pi-bot.yml` if the Pi needs the room |

## Before: Camera Module v1 on pi-bot (2026-11-29)

A stand-in until a **Camera Module 3** replaced it. Nothing in the core may
depend on which one it is (AD-1, AD-6): the swap changes the camera node's capture
settings and `cameras/*.json`, nothing else.

| | |
| --- | --- |
| Host | pi-bot: Raspberry Pi 4 Model B rev 1.4, 2 GB RAM (1.4 GB available), Raspberry Pi OS (Debian bookworm), aarch64 |
| Camera | Raspberry Pi Camera Module v1, OmniVision **OV5647**, 2592×1944, fixed focus, CSI ribbon (`unicam`, `/dev/video0`) |
| Detected by | `camera_auto_detect=1`; `libcamera-hello --list-cameras` |
| Sensor modes | 640×480 @ 58.9 fps (2×2 binned, full field) · 1296×972 @ 43.3 · 1920×1080 @ 30.6 (cropped, narrower field) · 2592×1944 @ 15.6 |
| Field of view | 53.5° × 41.4° (datasheet), so ~52.8° at 640×480 — see `cameras/pi-bot-ov5647.json` |
| Software present | libcamera apps (`libcamera-still`, `-vid`, …), `v4l2-ctl`, `ffmpeg`. **Not** present: `picamera2` (the Python binding the Pi camera node will likely use) |
| Shares the Pi with | Raneen: `raneen-core` + the 4-channel mic feeder + the LED ring |

A test still at 1296×972 came out upright, sharp and well exposed indoors —
no rotation or flip needed in the camera node as mounted on the desk.

### CPU, measured

Whole-Pi busy time over 10 s windows, with Raneen running as it always does:

| | busy, of 4 cores | ≈ one core |
| --- | --- | --- |
| Raneen alone | 16% | 66% |
| Raneen + capture 640×480 @ 15 fps, YUV420 to `/dev/null` (`libcamera-vid`) | 19% | 78% |

**Capture itself costs ~12% of one core** at 640×480 / 15 fps (the ISP does
the debayering). That leaves roughly **three cores** for Basar's core: room
for a cheap motion analyser on every frame and a small person detector at a
few frames per second — which step 4 measures rather than assumes.

Measured 2026-11-30, Basar deployed as `basar.service` beside Raneen
(640×480, 15 fps): camera node 30% of one core (mostly YUV→RGB), its
`libcamera-vid` 16%, dora 15%, motion 8.5%, bridge 1% — about 70% of one of
four cores, 132 MB; Raneen 65% as before; 53 °C. The YUV→RGB loop is the
first thing to make cheaper if the CPU is needed for faces. Moving the
frames costs little: through dora's shared memory, a 640×480 frame took a
median of 2 ms to send on pi-bot (2026-11-30, AD-11).

### Notes

- The kernel log shows `BUG: scheduling while atomic: arecord` with
  `I2S SYNC error` when Raneen's mic capture starts. That is the ReSpeaker's
  AC108 driver (Seeed's out-of-tree `seeed-voicecard`), not the camera, and
  it has not affected capture. Worth knowing if the camera ever misbehaves
  while the mic restarts.
- 2 GB of RAM, ~1.4 GB free: a detector model and its runtime must fit in a
  few hundred MB next to Raneen.

## Later: Camera Module 3

Sony IMX708, 11.9 MP, autofocus, 66° (standard) or 102° (wide) horizontal
field. When it arrives: a new `cameras/*.json`, re-run the CPU measurement,
and re-check orientation. The core and every consumer stay as they are.
