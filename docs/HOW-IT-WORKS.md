# How Basar works

A guided tour, with pictures. [ARCHITECTURE.md](ARCHITECTURE.md) is the
reference and [DECISIONS.md](DECISIONS.md) the reasons; this is the one to
read first.

**Status (2026-12-03):** Basar is a [dora-rs](https://github.com/dora-rs/dora)
dataflow (AD-11) over two machines: the camera on pi-bot, everything else
on the laptop (AD-15, §12). The camera node
reads the Pi's camera (AD-12) — or, in tests, films a synthetic scene;
the motion analyser sees what changed and says in which direction (§8); a
bridge puts its events on ZeroMQ for anyone to hear. Parts not built yet are
marked *(planned)*.

---

## 1. The big picture

Basar is one part of a robot. It sees; Raneen hears; something else will
decide what to do. They are separate programs that only meet on the network.

```mermaid
flowchart LR
    subgraph eyes["Basar — sight (this repo, a dora dataflow)"]
        CAM[["camera"]] --> VCAM["camera node<br/><i>owns the device</i>"]
        VCAM -- "frames" --> VAN["analyser nodes<br/><i>pixels → facts</i>"]
        VAN -- "events" --> VBR["bridge node"]
    end
    subgraph ears["Raneen — hearing"]
        MIC[["4 mics"]] --> ASHELL["mic shell"]
        ASHELL -- "audio" --> ACORE["raneen-core<br/><i>sound → facts</i>"]
    end
    VBR -- "“person at 40°”" --> BUS(("ZeroMQ<br/>network"))
    ACORE -- "“alexa, from 38°”" --> BUS
    BUS --> BRAIN["the robot's brain<br/><i>(planned)</i>"]
    BUS --> LEDS["LED ring"]
    BUS --> WATCH["basar-watch<br/><i>you, reading along</i>"]
```

Each part says **what is true**, never what to do about it. "Someone is at
40°" is Basar's job; turning to face them is the brain's. That is what lets
the pieces be built, tested and swapped one at a time.

---

## 2. Nodes, and who owns what

Basar is a set of small programs — **nodes** — that dora starts and wires
together from one YAML file. Each node owns one thing:

```mermaid
flowchart TB
    subgraph CAMERA["CAMERA NODE — owns the camera"]
        direction LR
        S1["opens the device<br/>(libcamera on the Pi — planned;<br/>a synthetic scene in tests)"]
        S2["converts to RGB"]
        S3["stamps each frame with<br/><b>when it was captured</b>"]
    end
    subgraph ANALYSERS["ANALYSER NODES — own turning pixels into facts"]
        direction LR
        C1["check every frame<br/>against camera.json"]
        C2["find things: motion today;<br/>faces, objects — planned"]
        C3["turn pixels into bearings<br/>in the robot's frame"]
    end
    subgraph BRIDGE["BRIDGE NODE — owns getting facts out"]
        B1["the same JSON, on ZeroMQ"]
    end
    subgraph CONSUMERS["CONSUMERS — own what the facts are for"]
        U1["robot brain · LEDs · a screen · a recorder · basar-watch"]
    end
    CAMERA -- "frame: RGB + capture time" --> ANALYSERS
    ANALYSERS -- "event: JSON" --> BRIDGE
    BRIDGE --> CONSUMERS
```

The rule that matters most: **only the camera node opens a camera** (AD-1).
That one rule is why the analysers run the same on a Pi, a laptop, or in a
test, and why swapping the old Camera Module v1 for a Camera Module 3
changes only the camera node and one JSON file.

### What dora does, and what Basar does

| dora does | Basar does |
| --- | --- |
| starts each node as its own process, from `dataflows/*.yml` | the nodes: what a frame means, what changed, where it is |
| moves frames between nodes through shared memory, without copying | says what a frame must be (`protocol/README.md` §2) and refuses anything else |
| keeps only the newest frame for a busy reader (`queue_size: 1`) | counts the frames it skipped, from gaps in `seq` |
| restarts a node that crashed, if its YAML says so | publishes `error` and exits, so dora can see the crash |
| can run a node on another machine | decides which models belong on the laptop |

---

## 3. One run, start to finish

What happens on `dora run dataflows/play.yml`:

```mermaid
sequenceDiagram
    autonumber
    participant D as dora
    participant C as camera node
    participant M as basar-motion
    participant B as bridge
    participant W as basar-watch (ZeroMQ)

    D->>C: start
    D->>M: start (--camera camera.json)
    D->>B: start (--endpoint tcp://…:5560)
    M->>M: read camera.json<br/>(bad file → error, exit 2)
    Note over D: every node connects, and<br/>dora starts the dataflow<br/>only when all are ready
    M->>B: ready
    B->>W: ready
    loop every tick of the timer (66 ms = 15 fps)
        C->>M: frame (RGB + seq + captured_ns)
        M->>M: check it, compare with the last one
        M->>B: motion (if something changed)
        B->>W: motion
    end
    loop every 2 s
        M->>B: health {frames received, skipped, latency}
    end
    Note over D: Ctrl-C, or the camera node ends
    D->>M: stop
    M->>B: health (final), then bye
    M->>M: exit 0
```

If anything is wrong with a frame — the wrong size, BGR instead of RGB, a
missing capture time — the analyser publishes an `error` and exits 1 at
once. Vision that *almost* works is the failure this is built to prevent
(AD-3).

---

## 4. Inside a node

Every Rust node is a binary in `crates/basar/src/bin/` built on one library.
Each library module is one idea, and only `node.rs` knows about dora:

```mermaid
flowchart LR
    IN[/"frame input<br/>(from dora)"/] --> NODE

    subgraph motion["basar-motion — one loop"]
        NODE["<b>node.rs</b><br/><i>dora metadata → Header,<br/>Arrow → bytes</i>"]
        FRAME["<b>frame.rs</b><br/><i>check against<br/>camera.json</i>"]
        MOT["<b>motion.rs</b><br/><i>what changed, where</i>"]
        CAMJ[("<b>camera.rs</b><br/><i>pixel → bearing</i>")]
        STATS[("<b>health.rs</b><br/><i>received, skipped,<br/>latency</i>")]
        EV["<b>event.rs</b><br/><i>JSON + envelope</i>"]

        NODE --> FRAME --> MOT
        MOT -. "bearing" .-> CAMJ
        FRAME -. "count" .-> STATS
        MOT -- "motion" --> EV
        STATS -- "every 2 s" --> EV
    end

    EV --> OUT[/"event output<br/>(to dora)"/]
```

There are no threads to manage: a node is a plain loop — take a frame,
check it, analyse it, publish — and dora does the waiting, the dropping and
the delivering. The hand-built core this replaced had five kinds of thread
(AD-11 lists them); they are all dora's job now.

---

## 5. The newest frame wins

The single biggest difference from Raneen. Audio must never lose a sample —
a lost word is lost. But a robot that queues camera frames behind a slow
detector reacts to where things *were*. So Basar drops, on purpose (AD-4).

In a dataflow it is one line per input:

```yaml
  - id: motion
    inputs:
      frame: {source: camera/frame, queue_size: 1}   # keep only the newest
```

```mermaid
flowchart LR
    CAMERA["camera node<br/>15 frames/s"] -- "frame" --> Q1{{"queue: 1 slot"}}
    CAMERA -- "frame" --> Q2{{"queue: 1 slot"}}
    Q1 --> MOTION["motion<br/>(fast: every frame)"]
    Q2 --> DET["face detector<br/>(slow — planned)"]
```

Each reader has its own one-slot queue. A new frame replaces one the reader
has not taken yet, so the camera never waits, a fast reader gets every
frame, and a slow one always gets the newest. The reader sees the gap in
`seq` and counts it (`health.frames_skipped`).

A slow detector over time (each `■` is a frame the camera sent):

```
camera     f1  f2  f3  f4  f5  f6  f7
           ■   ■   ■   ■   ■   ■   ■      every 66 ms
detector   [analyse f1   ][analyse f4   ][analyse f7 …
                          ▲ f2, f3 skipped ▲ f5, f6 skipped
```

It is always working on the newest frame there was when it became free, so
what it reports is at most one analysis old — never a growing backlog.

Proven, not assumed: the suite's `newest-wins` case runs an analyser slowed
to 0.3 s a frame. It got 10 of 45 frames, skipped 32, and every event it
published was about a frame that was really sent, with the right bearing.
On pi-bot, an analyser at 0.5 s a frame skipped 304 of 360 while motion took
every one, and the camera's send stayed at 2 ms. `protocol/tests/
test_dataflows.py` checks that every dataflow in the repo keeps this rule.

---

## 6. Time

Every frame carries **when the sensor captured it** (`captured_ns`, the wall
clock, which NTP keeps the same on the Pi and the server), stamped by the
camera node (AD-5). Every fact about a
frame carries that same time — not when the analyser got around to it, and
not dora's own message timestamp.

Why it matters: later, the brain will join Basar's "person at 40°" with
Raneen's "voice from 38°". That join only works if both say *when*, in the
same clock, about the world rather than about the computer.

`health.latency_ms` is the difference between capture and the moment a fact
was published — how stale the robot's picture is. Through dora it is about
7 ms on the laptop.

---

## 7. From a pixel to a bearing

Each camera is described by a JSON file (AD-6): how wide it sees, and how it
is mounted. That is how a pixel becomes a direction the robot understands.

```mermaid
flowchart LR
    PX["pixel (u, v)<br/>in the image"] --> RAY["ray from the camera<br/><i>fx, fy, cx, cy</i>"]
    RAY --> MOUNT["turned by the mount<br/><i>yaw, pitch, roll</i>"]
    MOUNT --> BEAR["azimuth, elevation<br/>in the robot's frame"]
```

Seen from above, robot facing up the page (REP-103, AD-9):

```
                 0° (forward, x)
                      ▲
                      │
      +90° (left, y) ◀─┼─▶ −90° (right)
                      │
                 ±180° (behind)
```

- **Azimuth** is positive to the **left**, counter-clockwise seen from above.
- **Elevation** is positive **up**.
- A camera mounted 30° to the left (`yaw_deg: 30`) reports something in the
  middle of its image at azimuth 30°. Positive `pitch_deg` tilts it **down**.

The maths, step by step, is protocol/README.md §5.2. `protocol/bearing.py`,
`camera.rs` and the Python double implement it separately, and all are
tested against the same cases.

> Raneen's mic ring measures azimuth the other way round (clockwise). That
> gets mapped once, in Raneen's geometry file, when both are on the robot.

---

## 8. Finding motion

The first analyser, `basar-motion`, has no model and no idea *what* moved —
only *that* something changed, and in which direction. It is cheap enough
for every frame on a Pi, and it proves the whole chain: pixels in, a bearing
in the robot's frame out.

```mermaid
flowchart LR
    F["newest frame<br/>640×480"] --> G["sample a grid<br/><i>every 8th pixel:<br/>80×60 = 4,800</i>"]
    G --> C{"compare with the<br/>last frame <i>it</i> saw<br/><i>any channel moved<br/>more than 40?</i>"}
    C -- "fewer than 3<br/>changed" --> N["nothing<br/><i>(noise)</i>"]
    C -- "3 or more" --> B["box around every<br/>changed sample"]
    B --> BR["bearing of the<br/>box's centre<br/><i>camera.rs, §7</i>"]
    BR --> E["<b>motion</b><br/>box · azimuth ·<br/>elevation · amount"]
```

Three choices worth knowing:

- **Every colour channel, not brightness.** A red square on a grey wall can
  have the same brightness, and a brightness-only detector would miss it.
  The `crossing` test scene is built that way on purpose.
- **"Previous" is the previous frame *it saw*.** When it falls behind, dora
  drops frames for it, so it compares across a bigger gap. The box gets
  bigger; it is never about an old frame.
- **The box covers where it was *and* where it is.** Differencing sees both
  the place a thing left and the place it arrived, so the centre sits
  between them, half a step behind. For a direction to turn towards, that
  is close enough. Following a thing over time is the detectors' job.
- **Separate things are separate regions.** Changed samples that touch are
  one region; two people moving apart are two (AD-14). The event's top-level
  box is their union; `regions` lists each.

Raw motion says *that* something changed, not *what*. It is the cheap signal
that tells the face and object models when to look; what the robot hears
about movement comes from the tracks, and from §10's unexplained motion.

---

## 9. Faces and objects

Two model nodes, chosen by measuring on the Pi (AD-13). Their dependencies
are edges in the dataflow — `motion/event` into both — never calls in code:

```mermaid
flowchart LR
    CAM["camera"] -- "frame (newest)" --> MOT["motion<br/><i>every frame</i>"]
    CAM -- "frame (newest)" --> FACE["<b>faces</b><br/>YuNet → track → SFace<br/><i>≤ 3/s</i>"]
    CAM -- "frame (newest)" --> OBJ["<b>objects</b><br/>NanoDet-Plus → track<br/><i>≤ 1/s</i>"]
    MOT -- "motion: when to look" --> FACE
    MOT -- "motion: when to look" --> OBJ
    FACE -- "appeared · moved · disappeared<br/>fingerprint" --> BR["bridge, web view"]
    OBJ -- "appeared · moved · disappeared" --> BR
    BR --> BRAIN["robot core<br/><i>remembers people (planned)</i>"]
```

- **Detect, then follow.** A detector says "a face here, in this frame". The
  tracker turns that into *face 3 appeared at 20° left*, *moved*, *gone*: a
  thing is announced only after 3 sightings (no one-frame ghosts), re-reported
  when it turns 2° or every 2 s, and lost after 1.5 s unseen (AD-7).
- **Fingerprints, not names.** The faces node computes a 128-number
  fingerprint when a face appears and every 5 s after. Two fingerprints of the
  same person are close (cosine similarity above ~0.36). Who that person *is*
  is the robot core's to remember, not Basar's.
- **Look only when it matters.** Each model costs 0.25–0.6 s a frame on a
  Pi 4 core, so both look only after motion, once a second while following
  something, and every 5 s regardless — at most 3 (faces) and 1 (objects)
  times a second, at low priority, so Raneen's audio always wins.
- **Moving, with a speed.** A track's `moved` is sent only when it really
  moved (2° or more), with its velocity: *person 1 going left at 12°/s*.
  Something still says nothing between `appeared` and `disappeared`.
- **Two nodes, not one or three.** No common detector finds faces (COCO has
  *person*, not *face*), so faces and objects are separate models. Face ID
  lives with face detection because it needs that frame's landmarks; a
  separate node would add a process and a hand-off for nothing. A person and
  their face are not duplicates — someone seen from behind has no face.

---

## 10. Motion with a name, and motion without one

`basar-attention` joins the motion regions with the tracks the faces and
objects nodes are following (AD-14):

```mermaid
flowchart LR
    MOT["motion<br/><i>regions</i>"] --> ATT["<b>attention</b>"]
    FACE["faces<br/><i>tracks</i>"] --> ATT
    OBJ["objects<br/><i>tracks</i>"] --> ATT
    ATT -- "region over a known track" --> IGN["already said:<br/><i>that track's moved,<br/>with its speed</i>"]
    ATT -- "region over nothing known" --> UNX["<b>unexplained_motion</b><br/><i>bearing, and the edge of<br/>the view it touches</i>"]
    UNX --> ROBOT["the robot core<br/><i>turn to look (planned)</i>"]
```

- Motion over person 1 is person 1 moving — reported on their track.
- Motion over nothing known — at the edge of the view, too small or too quick
  to recognise — is *unexplained*: the thing a robot should turn towards. Once
  it is in view, faces or objects name it and it becomes a track.
- At most once a second per place, so a fluttering curtain is one line a
  second, not fifteen.
- With a body, the robot's own turning will make every pixel move; a "the
  body is moving" input will quiet motion then (planned).

---

## 11. How it is tested without a camera

```mermaid
flowchart LR
    SCENE["scene.json<br/><i>a square moving<br/>along a known path</i>"] --> CAMN["nodes/scene.py<br/><b>the camera node</b>"]
    CAMN -- "frame" --> AN["analyser under test<br/>Rust or Python"]
    CAMN -- "what was drawn,<br/>per captured_ns" --> TRUTH[("truth.jsonl")]
    AN -- "event" --> REC["recorder.py"]
    REC --> EVS[("events.jsonl")]
    TRUTH --> HARNESS["conform.py"]
    EVS --> HARNESS
    HARNESS --> RESULT{{"PASS / FAIL"}}
```

For each case, `conform.py` writes a small dataflow — the scene as the
camera, the analyser under test, a recorder — runs it with `dora run`, and
compares what the analyser said with what was really drawn, frame by frame.
A synthetic scene knows exactly where everything is in every frame; no
recording can do that.

```bash
./protocol/run-suite.sh                                           # the Python double
./protocol/run-suite.sh crates/basar/target/release/basar-motion   # the Rust analyser
```

| Group | Cases | Proves |
| --- | --- | --- |
| contract | still, still-drops, bad-encoding, bad-resolution, bad-length, bad-metadata | the lifecycle; frames counted and skipped honestly; every broken frame refused |
| motion | crossing, rising-left, crossing-mounted, crossing-drops, double-speed | bearings against the truth, with a mounted camera, with drops, at speed |
| dataflow | newest-wins | dora keeps only the newest frame for a slow analyser |

Both analysers pass all 12; the worst bearing is 1.2° off. The Python double
(`protocol/doubles/motion.py`) is a second, separate implementation, so the
harness is never only tested against itself.

---

## 12. On the robot: eyes on pi-bot, brain on the server

Since 2026-12-03 (AD-15) one dataflow runs over two machines. pi-bot, beside
Raneen, runs only the camera; the laptop runs everything that thinks. When
the laptop is off, the robot is blind — by choice: the models that matter
cannot run on a Pi.

```mermaid
flowchart LR
    subgraph pi["pi-bot — the senses"]
        PD["basar-daemon.service<br/>dora daemon --machine-id pi-bot"]
        CAMN["basar-camera-libcamera<br/><i>libcamera-vid MJPEG, passed through</i>"]
        RAN["raneen-core :5555"]
    end
    subgraph laptop["laptop — the brain (user services)"]
        CO["basar-coordinator"]
        LD["basar-daemon<br/>--machine-id laptop"]
        DF["basar-dataflow<br/>dora start robot.yml"]
        DEC["basar-decode<br/><i>JPEG → RGB24</i>"]
        AN["motion · faces · objects · attention"]
        OUT["bridge :5560 · web view :8095"]
    end
    PD -. "registers" .-> CO
    CAMN -- "frame (JPEG, ~22 KB) over Wi-Fi" --> DEC
    DEC -- "frame (RGB24)" --> AN --> OUT
```

```bash
tools/build-nodes.sh && tools/install-server.sh          # the laptop: build, install the services
tools/build-nodes.sh --pi && tools/deploy-pi.sh          # pi-bot: the camera and its daemon
journalctl --user -u basar-dataflow -f                   # the dataflow's log, on the laptop
ssh pi-bot journalctl -u basar-daemon -f                 # the Pi's side
.venv/bin/python tools/basar-watch.py                    # its events (tcp://127.0.0.1:5560)
```

**To see what it sees, open http://192.168.1.103:8095** (the laptop). It
listens on the home network with no login (AD-2, amended). The laptop's
services run while you are logged in; `loginctl enable-linger` makes them
run from boot.

`tools/deploy-pi.sh --standalone` (after `tools/build-nodes.sh --pi --all`)
puts everything back on the Pi as `basar.service` with `pi-bot.yml` — the
old layout, kept as a fallback.

---

## 13. Watching it

```bash
tools/setup.sh                            # once: .venv with dora's Python side
tools/build-nodes.sh                      # build the Rust nodes (Docker; or cargo build --release)
dora run dataflows/play.yml               # scene → motion → bridge, and the web watcher
```

### In a browser: what it sees

Open **http://127.0.0.1:8095**. The web watcher is a node in the dataflow
like any analyser — it takes the camera's frames and the analysers' events
straight from dora — and serves one page:

```mermaid
flowchart LR
    CAM["camera"] -- "frame (newest)" --> WW["webwatch node"]
    MOT["motion"] -- "event" --> WW
    WW -- "/stream: live JPEGs,<br/>fresh boxes drawn on" --> PAGE["browser"]
    WW -- "/events: history<br/>and health, as they happen" --> PAGE
    WW -- "/thumb/…: the frame<br/>each event was about" --> PAGE
```

- **Live view** — the newest frame, ~10 a second, with every detection from
  the last 0.3 s boxed and labelled with its bearing.
- **History** — the last 60 events worth keeping, newest first, each with a
  thumbnail of the frame it names (by `captured_ns`). Motion is summarised as
  in `basar-watch` — started, moved 15°, stopped — or `--motion all`. When
  the watcher skipped the exact frame (its input keeps only the newest, too),
  it shows the nearest one and says how far off it is.
- **Health** — each node's frame rate, frames skipped and latency, at the top.

It is the one node that sends pixels anywhere. In `play.yml` it binds to
localhost; on pi-bot it runs with the service on every interface — no login,
so anyone on the home network can look (AD-2, amended).

### In a terminal: the events as text

```bash
.venv/bin/python tools/basar-watch.py     # listens to the ZeroMQ bridge
```

```
watching tcp://127.0.0.1:5560 — Ctrl-C to stop

20:47:26.4  ready      motion  ·  camera test-640x480  640x480
20:47:26.4  motion      22° right     level   box 81–92% × 43–57%  changed 0.5%   ← started
20:47:27.4  motion       6° right     level   box 55–66% × 43–57%  changed 0.5%   moved from 22° right
20:47:28.4  health     motion  ·  31 frames  ·  skipped 0  ·  latency 7 ms (max 8)
20:47:28.4  motion        9° left     level   box 30–41% × 43–57%  changed 0.5%   moved from 6° right
20:47:29.4  motion      22° right     level   box 81–92% × 43–57%  changed 0.5%   moved from 9° left
20:47:30.4  health     motion  ·  15.0 fps  ·  skipped 0  ·  latency 6 ms (max 7)
```

That is the `crossing` scene on a loop: the square enters on the right,
crosses to the left, and the loop puts it back on the right. Motion is
summarised by default — a line when it starts, when it has moved by 15° or
more, and when it stops (`stopped, last seen …` after 1 s of nothing);
`--motion all` prints every event. Each node reports its own health:
`skipped` above 0 means dora dropped frames because that node was busy.

**If `ready` is missed:** ZeroMQ drops whatever a publisher sends before a
subscriber has finished connecting, so a watcher started late misses
`ready`. It says so and names the node and camera from the next event.

---

## 14. Where to find things

| You want to… | Look at |
| --- | --- |
| know what a frame and an event are, exactly | `protocol/README.md` |
| know why a boundary is where it is | `docs/DECISIONS.md` (AD-11 for dora) |
| change which nodes run and how they are wired | `dataflows/*.yml` |
| change how frames are checked | `crates/basar/src/frame.rs` |
| change pixel → bearing | `camera.rs` **and** `protocol/bearing.py`, together |
| change how motion is found | `crates/basar/src/motion.rs` (the double's copy is `protocol/doubles/motion.py`) |
| change face / object detection | `crates/basar/src/models.rs`, `bin/basar-faces.rs`, `bin/basar-objects.rs`, `bin/analyser.rs` (the shared loop) |
| change how things are followed | `crates/basar/src/track.rs`; when model nodes look: `gate.rs` |
| change which motion is unexplained | `crates/basar/src/attention.rs`, `bin/basar-attention.rs` |
| add an analyser | a new node — `crates/basar/src/bin/` or `nodes/` — and its edges in a dataflow |
| test an analyser | `protocol/run-suite.sh <analyser>` |
| see what a running dataflow sees, manage gestures and people | http://127.0.0.1:8095 — `nodes/webwatch.py` + `webapi.py`, page from `web/` (`tools/build-web.sh`) |
| read what a running dataflow says | `tools/basar-watch.py` |
| know what hardware it runs on | `docs/HARDWARE.md`, `cameras/*.json` |
| change how the Pi's camera is read | `crates/basar/src/bin/basar-camera-libcamera.rs`, `yuv.rs` (AD-12) |
| run it on the robot (AD-15) | `dataflows/robot.yml`; laptop: `tools/install-server.sh`, `systemd/laptop/`; pi-bot: `tools/build-nodes.sh --pi`, `tools/deploy-pi.sh`, `systemd/basar-daemon.service` |
| hands and their 21 points | `crates/basar/src/hands.rs`, `bin/basar-hands.rs` (PLAN.md phase B) |
| frames between machines | `basar-camera-libcamera --encoding jpeg`, `bin/basar-decode.rs`, `jpeg.rs` (protocol §2.3) |
| everything on the Pi again | `tools/deploy-pi.sh --standalone`, `dataflows/pi-bot.yml`, `systemd/basar.service` |
