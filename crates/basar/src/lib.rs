//! Basar's Rust nodes for dora-rs — frames in, facts out.
//!
//! The vision part of the robot (docs/ARCHITECTURE.md). A camera node sends
//! frames; analyser nodes turn them into events; a bridge node puts the
//! events on ZeroMQ. The contract is protocol/README.md; where this code and
//! that file disagree, this code is wrong.
//!
//! Each module is one idea, and only [`node`] knows about dora:
//!
//! | module | idea |
//! | --- | --- |
//! | [`attention`] | motion joined with tracks: the moving regions nothing known explains |
//! | [`camera`] | the camera, as data: `camera.json`, and pixel → bearing (AD-6, AD-9) |
//! | [`frame`] | what a frame must be, checked against the camera (AD-3) |
//! | [`jpeg`] | JPEG frames between machines: split from the camera's stream, decoded on the server (AD-15) |
//! | [`motion`] | the motion analyser: frame differencing → `motion` with a bearing |
//! | [`event`] | the events and their envelope, as JSON (AD-8) |
//! | [`health`] | the counters behind the `health` event |
//! | [`node`] | dora's side: metadata → [`frame::Header`], publishing events |
//! | [`yuv`] | I420 → RGB24, for camera nodes (AD-3: convert once, at the camera) |
//! | [`track`] | detections in single frames → tracks that appear, move and disappear (AD-7) |
//! | [`gate`] | when a model node should look: after motion, while tracking, every 5 s |
//! | [`gesture`] | held hand poses matched to recorded ones, behind a wake pose |
//! | [`people`] | the registered people, and which of them a face fingerprint is (AD-16) |
//! | [`folder`] | a folder of registered things, read again when it changes |
//! | [`imgops`] | resize, and the warp that straightens a face |
//! | [`models`] | YuNet, SFace and NanoDet-Plus on ONNX Runtime (AD-13) |
//! | [`hands`] | MediaPipe palm detection + 21 hand landmarks, and the turned hand region |
//! | [`report`] | tracker changes → `appeared` / `moved` / `disappeared` events |
//!
//! The binaries in `src/bin/` are the nodes; each is a plain loop (AD-11).

pub mod attention;
pub mod camera;
pub mod event;
pub mod folder;
pub mod frame;
pub mod gate;
pub mod gesture;
pub mod hands;
pub mod health;
pub mod imgops;
pub mod jpeg;
pub mod models;
pub mod motion;
pub mod node;
pub mod people;
pub mod report;
pub mod track;
pub mod yuv;
