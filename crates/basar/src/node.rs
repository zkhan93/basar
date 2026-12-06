//! Where Basar meets dora: the one module that knows dora's types.
//!
//! Everything else in the library is pure and tested without a dataflow;
//! this turns dora's metadata and Arrow arrays into Basar's types and back.

use dora_node_api::{
    dora_core::config::DataId, get_integer_param, get_string_param, DoraArray, DoraNode,
    MetadataParameters, Parameter,
};

use crate::event::{Event, Source};
use crate::frame::Header;

/// The frame's metadata (protocol/README.md §2) as a [`Header`], or which
/// key is missing.
pub fn header(params: &MetadataParameters) -> Result<Header, String> {
    let int = |key: &str| {
        get_integer_param(params, key)
            .ok_or_else(|| format!("frame metadata lacks integer `{key}`"))
    };
    Ok(Header {
        encoding: get_string_param(params, "encoding")
            .ok_or("frame metadata lacks string `encoding`")?
            .to_string(),
        width: int("width")?,
        height: int("height")?,
        seq: int("seq")?,
        captured_ns: int("captured_ns")?,
    })
}

/// The frame's bytes, borrowed from dora's buffer — no copy.
pub fn pixels(data: &DoraArray) -> Result<&[u8], String> {
    <&[u8]>::try_from(data).map_err(|e| format!("frame data is not a UInt8 array: {e}"))
}

/// Sends an RGB24 frame on a `frame` output, with the metadata the contract
/// requires (protocol/README.md §2).
pub fn send_frame(
    node: &mut DoraNode,
    output: &DataId,
    frame: &crate::frame::Frame,
) -> Result<(), String> {
    let meta = (frame.width, frame.height, frame.seq, frame.captured_ns);
    send_encoded(
        node,
        output,
        crate::frame::ENCODING,
        meta,
        frame.pixels.to_vec(),
    )
}

/// Sends frame bytes in any encoding (`rgb8`, or `jpeg` between machines,
/// §2.3) with the contract's metadata: `(width, height, seq, captured_ns)`.
pub fn send_encoded(
    node: &mut DoraNode,
    output: &DataId,
    encoding: &str,
    (width, height, seq, captured_ns): (u16, u16, u64, u64),
    bytes: Vec<u8>,
) -> Result<(), String> {
    let mut params = MetadataParameters::default();
    params.insert("encoding".into(), Parameter::String(encoding.into()));
    params.insert("width".into(), Parameter::Integer(width as i64));
    params.insert("height".into(), Parameter::Integer(height as i64));
    params.insert("seq".into(), Parameter::Integer(seq as i64));
    params.insert("captured_ns".into(), Parameter::Integer(captured_ns as i64));
    node.send_output(output.clone(), params, bytes)
        .map_err(|e| format!("could not send a frame: {e}"))
}

/// A small image on an output of its own — a face crop — with the track and
/// frame it belongs to, so a reader can match it to the event about it.
pub fn send_image(
    node: &mut DoraNode,
    output: &str,
    (width, height, track, captured_ns): (u16, u16, u64, u64),
    rgb: Vec<u8>,
) -> Result<(), String> {
    let mut params = MetadataParameters::default();
    params.insert(
        "encoding".into(),
        Parameter::String(crate::frame::ENCODING.into()),
    );
    params.insert("width".into(), Parameter::Integer(width as i64));
    params.insert("height".into(), Parameter::Integer(height as i64));
    params.insert("track".into(), Parameter::Integer(track as i64));
    params.insert("captured_ns".into(), Parameter::Integer(captured_ns as i64));
    node.send_output(DataId::from(output.to_owned()), params, rgb)
        .map_err(|e| format!("could not send an image: {e}"))
}

/// A node's `event` output: encodes with the envelope and sends one JSON
/// object per message (§3).
pub struct Events {
    pub node: DoraNode,
    output: DataId,
    pub source: Source,
}

impl Events {
    pub fn new(node: DoraNode, output: &str) -> Events {
        let source = Source {
            node: node.id().to_string(),
            camera: String::new(),
        };
        Events {
            node,
            output: DataId::from(output.to_owned()),
            source,
        }
    }

    /// Publishes; a failed send is logged, never fatal — losing one event
    /// must not stop the analyser.
    pub fn publish(&mut self, event: &Event) {
        let json = event.encode(&self.source);
        if let Err(e) =
            self.node
                .send_output(self.output.clone(), MetadataParameters::default(), json)
        {
            eprintln!("{}: could not publish an event: {e}", self.source.node);
        }
    }
}
