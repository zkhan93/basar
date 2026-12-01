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
//! | [`camera`] | the camera, as data: `camera.json`, and pixel → bearing (AD-6, AD-9) |
//! | [`frame`] | what a frame must be, checked against the camera (AD-3) |
//! | [`motion`] | the motion analyser: frame differencing → `motion` with a bearing |
//! | [`event`] | the events and their envelope, as JSON (AD-8) |
//! | [`health`] | the counters behind the `health` event |
//! | [`node`] | dora's side: metadata → [`frame::Header`], publishing events |
//! | [`yuv`] | I420 → RGB24, for camera nodes (AD-3: convert once, at the camera) |
//!
//! The binaries in `src/bin/` are the nodes; each is a plain loop (AD-11).

pub mod camera;
pub mod event;
pub mod frame;
pub mod health;
pub mod motion;
pub mod node;
pub mod yuv;
