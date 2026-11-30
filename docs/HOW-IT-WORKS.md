# How Basar works

A guided tour, with pictures. [ARCHITECTURE.md](ARCHITECTURE.md) is the
reference and [DECISIONS.md](DECISIONS.md) the reasons; this is the one to
read first.

**Status (2026-11-30):** the frame path works end to end — a shell (for now
a scene player) streams frames, the Rust core receives, checks and counts
them, and reports `ready` / `health` / `bye` on stdout and ZeroMQ. The first
analyser, motion, sees what changed and says in which direction (§8). Parts
not built yet are marked *(planned)*.

---

## 1. The big picture

Basar is one part of a robot. It sees; Raneen hears; something else will
decide what to do. They are separate programs that only meet on the network.

```mermaid
flowchart LR
    subgraph eyes["Basar — sight (this repo)"]
        CAM[["camera"]] --> VSHELL["camera shell<br/><i>owns the device</i>"]
        VSHELL -- "frames<br/>(local socket)" --> VCORE["basar-core<br/><i>pixels → facts</i>"]
    end
    subgraph ears["Raneen — hearing"]
        MIC[["4 mics"]] --> ASHELL["mic shell"]
        ASHELL -- "audio" --> ACORE["raneen-core<br/><i>sound → facts</i>"]
    end
    VCORE -- "“person at 40°”" --> BUS(("ZeroMQ<br/>network"))
    ACORE -- "“alexa, from 38°”" --> BUS
    BUS --> BRAIN["the robot's brain<br/><i>(planned)</i>"]
    BUS --> LEDS["LED ring"]
    BUS --> WATCH["basar-watch<br/><i>you, reading along</i>"]
```

Each core says **what is true**, never what to do about it. "Someone is at
40°" is Basar's job; turning to face them is the brain's. That is what lets
the pieces be built, tested and swapped one at a time.

---

## 2. Three layers, and who owns what

```mermaid
flowchart TB
    subgraph SHELL["SHELL — owns the camera"]
        direction LR
        S1["opens the device<br/>(libcamera on the Pi, AVFoundation on a Mac, a video file in tests)"]
        S2["sets exposure, rotation;<br/>converts to RGB"]
        S3["stamps each frame with<br/><b>when it was captured</b>"]
    end
    subgraph CORE["CORE — owns turning pixels into facts"]
        direction LR
        C1["checks every frame<br/>against camera.json"]
        C2["analysers find things<br/>(motion; people — planned)"]
        C3["turns pixels into bearings<br/>in the robot's frame"]
    end
    subgraph CONSUMERS["CONSUMERS — own what the facts are for"]
        U1["robot brain · LEDs · a screen · a recorder · basar-watch"]
    end
    SHELL -- "RGB frames + capture time" --> CORE
    CORE -- "events (JSON)" --> CONSUMERS
```

The rule that matters most: **the core never opens a camera** (AD-1). It only
reads frames from a socket. That one rule is why the same core runs on a Pi,
a Mac, or a test harness, and why swapping the old Camera Module v1 for a
Camera Module 3 changes only the shell and one JSON file.

---

## 3. One session, start to finish

What happens when the shell starts the core — protocol/README.md §1, as a
sequence:

```mermaid
sequenceDiagram
    autonumber
    participant S as Shell
    participant C as basar-core
    participant W as Consumers (stdout, ZeroMQ)

    S->>S: listen on frames.sock
    S->>C: start: basar-core serve --frame-socket … --camera camera.json
    C->>C: read camera.json<br/>(bad file → error, exit 2)
    C->>S: connect to frames.sock
    C->>W: ready {resolution, analysers}
    Note over S: no frame is sent before ready,<br/>so frame 0 is never lost
    loop every frame, at the camera's pace
        S->>C: header (32 bytes) + RGB pixels
        C->>C: check it, count it, publish to the frame bus
    end
    loop every 2 s
        C->>W: health {frames received, drops, latency}
    end
    S->>C: close stdin (shell is done or died)
    C->>W: health (final)
    C->>W: bye
    C->>C: exit 0
```

If anything is wrong with a frame — wrong size, garbled header — the core
writes an `error` and exits 1 at once. Vision that *almost* works is the
failure this protocol is built to prevent (AD-3).

---

## 4. Inside the core

Every box is one module in `crates/basar-core/src/`, and each knows only
what its arrows show. `serve.rs` is the only file that knows them all.

```mermaid
flowchart LR
    SOCK[/"frames.sock"/] --> INGEST
    STDIN[/"stdin<br/>commands"/] --> CMDS

    subgraph core["basar-core"]
        INGEST["<b>ingest</b> thread<br/>ingest.rs + frame.rs<br/><i>read · validate</i>"]
        FB[("<b>frame bus</b><br/>frame_bus.rs<br/><i>newest frame only</i>")]
        A1["<b>motion</b> thread<br/>motion.rs<br/><i>what changed, where</i>"]
        A2["person detector<br/><i>(step 4)</i>"]
        CMDS["<b>command</b> thread<br/>serve.rs"]
        LOOP["<b>session loop</b><br/>serve.rs<br/><i>health every 2 s</i>"]
        STATS[("health.rs<br/>counters")]
        EB[["<b>event bus</b><br/>event_bus.rs"]]
        CAMJ[("camera.rs<br/><i>camera.json,<br/>pixel → bearing</i>")]

        INGEST -- "publish" --> FB
        INGEST -. "count" .-> STATS
        FB -- "own cursor" --> A1
        FB -- "own cursor" --> A2
        A1 -. "bearing" .-> CAMJ
        A2 -. "bearing" .-> CAMJ
        A1 -- "motion" --> EB
        A2 -- "appeared / moved" --> EB
        CMDS -- "ping / quit" --> LOOP
        STATS -.-> LOOP
        LOOP -- "ready · health · bye" --> EB
    end

    EB -- "thread 1" --> OUT[/"stdout"/]
    EB -- "thread 2" --> ZMQ[/"ZeroMQ :5560"/]
```

Threads, and why each exists:

| Thread | Does | Why it is separate |
| --- | --- | --- |
| ingest | reads the socket, validates, counts, publishes | never does anything slow, so the shell is never kept waiting |
| each analyser (motion; more from step 4) | takes the newest frame, finds things, publishes events | a slow detector must not slow a fast one, or the ingest |
| command | reads stdin | a blocking read must not stop the health timer |
| session loop | health every 2 s; acts on commands and failures | one place decides how the session ends |
| one per sink | writes events to stdout / ZeroMQ | a stalled reader of one must not hold up the other |

No async runtime — plain threads and channels, as in Raneen.

---

## 5. The newest frame wins

The single biggest difference from Raneen. Audio must never lose a sample —
a lost word is lost. But a robot that queues camera frames behind a slow
detector reacts to where things *were*. So Basar drops, on purpose, in two
places (AD-4):

```mermaid
flowchart LR
    CAMERA["camera<br/>15 frames/s"] --> MB
    subgraph shell["shell"]
        MB{{"mailbox<br/>1 slot"}}
    end
    MB -- "socket" --> INGEST["ingest"]
    subgraph core["core"]
        INGEST --> SLOT{{"frame bus<br/>1 slot"}}
        SLOT -- "every frame" --> MOTION["motion<br/>(fast)"]
        SLOT -- "whenever free" --> DET["detector<br/>(slow)"]
    end
```

- **In the shell**, a new frame replaces one still waiting to be sent. The
  camera is never held up by the core. The gap in frame numbers tells the
  core how many were dropped (`health.seq_gaps`).
- **In the core**, each analyser asks for "the newest frame I haven't seen".
  A fast one gets every frame; a slow one skips to the latest and is told
  how many it skipped.

Measured with the stand-in core and an analyser slowed to 0.3 s a frame: it
analysed 11 of 45 frames, and its delay stayed at ~0.36 s instead of growing
— that is the point.

A slow detector over time (each `■` is a frame the camera delivered):

```
camera     f1  f2  f3  f4  f5  f6  f7
           ■   ■   ■   ■   ■   ■   ■      every 66 ms
detector   [analyse f1   ][analyse f4   ][analyse f7 …
                          ▲ f2, f3 skipped ▲ f5, f6 skipped
```

It is always working on the newest frame there was when it became free, so
what it reports is at most one analysis old — never a growing backlog.

---

## 6. Time

Every frame carries **when the sensor captured it** (`captured_ns`, a
monotonic clock), stamped by the shell (AD-5). Every fact about a frame
carries that same time — not when the core got around to it.

Why it matters: later, the brain will join Basar's "person at 40°" with
Raneen's "voice from 38°". That join only works if both say *when*, in the
same clock, about the world rather than about the computer.

`health.latency_ms` is the difference between capture and the moment a fact
was published — how stale the robot's picture is.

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

The maths, step by step, is protocol/README.md §5.2. `protocol/bearing.py`
and `camera.rs` implement it separately, and both are tested against the
same cases.

> Raneen's mic ring measures azimuth the other way round (clockwise). That
> gets mapped once, in Raneen's geometry file, when both are on the robot.

---

## 8. Finding motion

The first analyser, `motion.rs`, has no model and no idea *what* moved — only
*that* something changed, and in which direction. It is cheap enough for
every frame on a Pi, and it proves the whole chain: pixels in, a bearing in
the robot's frame out.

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
- **"Previous" is the previous frame *it saw*.** Motion reads the frame bus
  like any analyser, so when it falls behind it compares across a bigger
  gap. The box gets bigger; it is never about an old frame.
- **The box covers where it was *and* where it is.** Differencing sees both
  the place a thing left and the place it arrived, so the centre sits
  between them, half a step behind. For a direction to turn towards, that
  is close enough. Tracking a thing over time is the detector's job (step 4).

Each analysed frame counts in `health.frames_analysed.motion`, and each
`motion` event adds to `latency_ms`, from capture to publish.

---

## 9. How it is tested without a camera

```mermaid
flowchart LR
    SCENE["scene.json<br/><i>a square moving<br/>along a known path</i>"] --> RENDER["scene.py<br/>renders frames"]
    RENDER --> HARNESS["conform.py<br/><b>plays the shell</b>"]
    HARNESS -- "frames" --> CORE["any core<br/>Rust or Python"]
    CORE -- "events" --> HARNESS
    SCENE --> TRUTH["true bearing of<br/>every object,<br/>every frame"]
    TRUTH --> HARNESS
    HARNESS --> RESULT{{"PASS / FAIL"}}
```

A synthetic scene knows exactly where everything is in every frame, so a
reported bearing can be checked against the truth *for the frame it names*.
No recording can do that.

- `./protocol/run-suite.sh` — every case, against the Python stand-in core.
- `./protocol/run-suite.sh --only contract "<core command>"` — lifecycle,
  frame accounting and broken streams. The Rust core passes these today.
- `--only motion` — bearings, checked frame by frame against the truth.
  The Rust core passes all 10 cases; its worst bearing is 1.2° off.

The Python stand-in (`protocol/doubles/fake-core.py`) is a second, separate
implementation, so the harness is never only tested against itself. It did
motion first, which is how the motion cases were proven before the Rust core
had an analyser.

---

## 10. Watching it

```bash
tools/build-core.sh                      # build the Rust core (Docker; or cargo build --release)
python3 tools/play-scene.py              # terminal 1: a stand-in shell, looping a scene
python3 tools/basar-watch.py             # terminal 2: what the core reports
```

```
watching tcp://127.0.0.1:5560 — Ctrl-C to stop

12:57:35.5  (joined late: `ready` was missed — this is camera test-640x480)
12:57:35.5  motion      17° right     level   box 74–85% × 43–57%  changed 0.5%   ← started
12:57:35.8  health     236 frames in  ·  motion 236 total  ·  drops: shell 0  ·  latency 1 ms (max 2)
12:57:36.5  motion       2° right     level   box 48–57% × 43–57%  changed 0.3%   moved from 17° right
12:57:37.5  motion       14° left     level   box 21–32% × 43–57%  changed 0.3%   moved from 2° right
12:57:37.8  health     15.0 fps in  ·  motion 15.0/s  ·  drops: shell 0  ·  latency 1 ms (max 1)
12:57:38.2  motion      22° right     level   box 81–92% × 43–57%  changed 0.5%   moved from 14° left
```

That is the `crossing` scene on a loop: the square enters on the right,
crosses to the left, and the loop puts it back on the right. Motion is
summarised by default — a line when it starts, when it has moved by 15° or
more, and when it stops (`stopped, last seen …` after 1 s of nothing);
`--motion all` prints every event. `motion 15.0/s` means the analyser keeps
up with every frame; when it cannot, that number falls below `fps in`.

**Why `ready` is often missed:** ZeroMQ drops whatever a publisher sends
before a subscriber has finished connecting, and the core sends `ready` the
instant it starts. The watcher says so and names the camera from the next
event. (Raneen handles the same thing by repeating its format message every
30 s.)

---

## 11. Where to find things

| You want to… | Look at |
| --- | --- |
| know what's on the wire, exactly | `protocol/README.md` |
| know why a boundary is where it is | `docs/DECISIONS.md` |
| change how frames are read or checked | `crates/basar-core/src/frame.rs` |
| change what happens in a session | `crates/basar-core/src/serve.rs` |
| change pixel → bearing | `camera.rs` **and** `protocol/bearing.py`, together |
| add an analyser | a new module like `motion.rs`: a frame-bus cursor in, events out; one spawn in `serve.rs` |
| change how motion is found | `crates/basar-core/src/motion.rs` (the double's copy is `protocol/doubles/fake-core.py`) |
| test a core | `protocol/run-suite.sh` |
| see what a running core says | `tools/basar-watch.py` |
| know what hardware it runs on | `docs/HARDWARE.md`, `cameras/*.json` |
