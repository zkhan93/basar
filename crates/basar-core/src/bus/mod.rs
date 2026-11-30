//! The two buses: frames in, events out.
//!
//! - [`frame_bus`] — the newest frame wins (AD-4). One writer (ingest), any
//!   number of readers, each with its own cursor, each free to fall behind
//!   and skip.
//! - [`event_bus`] — every event to every sink (stdout, ZeroMQ), in order,
//!   one thread per sink so a slow sink never holds up the rest.

pub mod event_bus;
pub mod frame_bus;
