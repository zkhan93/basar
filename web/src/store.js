// One connection to the node's /events feed, shared by every page: the
// history, each node's health, the recording in progress, and a counter
// that ticks when the gestures or people node reports its folder changed —
// so a list refreshes after a change made from the terminal too.
import { reactive } from "vue";

const MAX_HISTORY = 200; // the node keeps its own limit; this only bounds the page

export const state = reactive({
  connected: false,
  history: [],
  health: {}, // node → { event, fps }
  job: null,
  registry: { gestures: 0, people: 0 },
  // Bumped when the feed comes back: the node restarted, and a broken MJPEG
  // stream does not fire onerror — the <img> just keeps its last frame.
  reconnects: 0,
});

function health(e) {
  const node = e.node || "?";
  const prev = state.health[node];
  let fps = prev?.fps ?? null;
  if (prev && e.ts - prev.event.ts >= 1 && e.frames_received >= prev.event.frames_received) {
    fps = (e.frames_received - prev.event.frames_received) / (e.ts - prev.event.ts);
  }
  state.health[node] = { event: e, fps, at: Date.now() };
}

function entry(item) {
  state.history.unshift(item);
  if (state.history.length > MAX_HISTORY) state.history.length = MAX_HISTORY;
  const kind = item.event?.type;
  if (kind === "gestures" || kind === "people") state.registry[kind] += 1;
}

let source = null;

export function connect() {
  if (source) return;
  let dropped = false;
  source = new EventSource("/events");
  source.onopen = () => {
    state.connected = true;
    if (dropped) state.reconnects += 1;
    dropped = false;
  };
  source.onerror = () => {
    state.connected = false;
    dropped = true;
  };
  source.onmessage = (m) => {
    const msg = JSON.parse(m.data);
    if (msg.kind === "hello") {
      state.history = [];
      msg.history.forEach(entry);
      msg.health.forEach(health);
      state.job = msg.job;
    } else if (msg.kind === "entry") {
      entry({ ...msg.entry, fresh: true });
    } else if (msg.kind === "health") {
      health(msg.event);
    } else if (msg.kind === "job") {
      const ended = state.job?.state === "running" && msg.job?.state !== "running";
      state.job = msg.job;
      if (ended) {
        state.registry.gestures += 1;
        state.registry.people += 1;
      }
    }
  };
}

/** A live view's own feed (/api/…/live), closed when the page leaves. */
export function live(path, onMessage) {
  const s = new EventSource(path);
  s.onmessage = (m) => onMessage(JSON.parse(m.data));
  return () => s.close();
}
