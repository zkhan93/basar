"""The shell's side of the frame socket (protocol/README.md §2).

Shared by the conformance harness and tools/play-scene.py, so both send
frames exactly the way a real shell must: a 32-byte header, RGB24, and a
one-frame mailbox in front of the socket so the shell never blocks on the
core (AD-4). Stdlib only.
"""

from __future__ import annotations

import socket
import struct
import threading

HEADER = struct.Struct("<4sIQHHIII")  # magic, seq, captured_ns, w, h, stride, bytes, flags
MAGIC = b"BSR1"
assert HEADER.size == 32


class Mailbox:
    """The shell's one-frame mailbox (§2.2): a new frame replaces an unsent one.

    A sender thread writes whole frames, blocking; `put` never blocks. A frame
    replaced before the sender took it is a drop, and the next `seq` sent
    shows the gap — exactly what a real shell does when the core is slow.
    """

    def __init__(self, conn: socket.socket):
        self.conn = conn
        self.cv = threading.Condition()
        self.pending: bytes | None = None
        self.closed = False
        self.sent: list[tuple[int, int]] = []  # (seq, captured_ns) written in full
        self.dropped = 0
        self.error: str | None = None
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    def put(self, seq: int, captured_ns: int, frame: bytes) -> None:
        with self.cv:
            if self.pending is not None:
                self.dropped += 1
            self.pending = (seq, captured_ns, frame)
            self.cv.notify()

    def close(self) -> None:
        with self.cv:
            self.closed = True
            self.cv.notify()
        self.thread.join(timeout=10)

    def _run(self) -> None:
        while True:
            with self.cv:
                while self.pending is None and not self.closed:
                    self.cv.wait()
                if self.pending is None:
                    return
                seq, captured_ns, frame = self.pending
                self.pending = None
            try:
                self.conn.sendall(frame)
            except OSError as e:
                self.error = f"frame socket: {e}"
                return
            self.sent.append((seq, captured_ns))


def frame_bytes(
    seq: int, captured_ns: int, width: int, height: int, pixels: bytes, corrupt: str | None
) -> bytes:
    magic, w, flags = MAGIC, width, 0
    if corrupt == "magic":
        magic = b"XXXX"
    elif corrupt == "resolution":
        w = width - 2  # a different resolution, same payload length
    elif corrupt == "flags":
        flags = 1
    stride = width * 3
    return HEADER.pack(magic, seq, captured_ns, w, height, stride, len(pixels), flags) + pixels
