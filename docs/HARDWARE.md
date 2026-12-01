# Hardware

Step 0 of the build order (ARCHITECTURE.md §6): what Basar runs on, measured.

## Now: Camera Module v1 on pi-bot (2026-11-29)

A stand-in until a **Camera Module 3** replaces it. Nothing in the core may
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
