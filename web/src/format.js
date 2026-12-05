// How events read to a person: the words the old watcher page used.

export function side(az) {
  if (Math.abs(az) < 0.5) return "ahead";
  return `${Math.abs(az).toFixed(0)}° ${az > 0 ? "left" : "right"}`;
}

export function height(el) {
  if (Math.abs(el) < 0.5) return "level";
  return `${Math.abs(el).toFixed(0)}° ${el > 0 ? "up" : "down"}`;
}

export function clock(ts) {
  const d = new Date(ts * 1000);
  return d.toLocaleTimeString([], { hour12: false }) + "." + Math.floor(d.getMilliseconds() / 100);
}

export function ago(ms) {
  const s = Math.max(0, Math.round(ms / 1000));
  return s < 60 ? `${s} s ago` : `${Math.round(s / 60)} min ago`;
}

/** The colour tag of an event: what kind of thing it is about. */
export function tagOf(e) {
  if (e.type === "gesture") return "gesture";
  if (e.type === "gesture_armed") return "armed";
  if (e.type === "unexplained_motion") return "unknown";
  if (e.type === "motion" || e.type === "error") return e.type;
  if (e.label === "face") return "face";
  if (e.label === "hand") return "hand";
  return e.label ? "object" : "other";
}

export function detail(e) {
  const who = e.person ? `${e.person}'s ` : "";
  switch (e.type) {
    case "error":
      return e.message || "";
    case "ready":
      return `camera ${e.camera} · ${(e.resolution || []).join("×")}`;
    case "unexplained_motion":
      return (
        `something unrecognised moved · ${side(e.azimuth)} · ${height(e.elevation ?? 0)}` +
        (e.edge ? ` · at the ${e.edge} edge of the view` : "")
      );
    case "gesture":
      return (
        `${e.name} · ${who}${e.side} hand ${e.track} · ` +
        (e.kind === "swipe" ? `swiped ${e.travel} palms in ${e.held_s} s` : `held ${e.held_s} s`) +
        ` · ${side(e.azimuth)}`
      );
    case "gesture_armed":
      return `by ${who}${e.side} hand ${e.track} (${e.wake}) · a command within ${e.armed_s} s`;
    case "gesture_disarmed":
      return `hand ${e.track} · ${e.reason}`;
    case "gestures":
      return `wake ${e.wake ?? "none"} · commands ${(e.commands || []).join(", ") || "none"}`;
    case "identified":
      return `face ${e.track} · ${e.person ?? "not registered"} · similarity ${e.similarity}`;
    case "people":
      return `registered: ${(e.names || []).join(", ") || "no one"}`;
  }
  if (e.track !== undefined) {
    const what = `${e.label} ${e.track}`;
    return e.type === "disappeared"
      ? `${what} · last ${side(e.azimuth)} · seen ${(e.seen_s ?? 0).toFixed(1)} s`
      : `${what} · ${side(e.azimuth)} · ${height(e.elevation ?? 0)} · ${Math.round((e.confidence ?? 0) * 100)}%`;
  }
  let text = e.azimuth !== undefined ? `${side(e.azimuth)} · ${height(e.elevation ?? 0)}` : "";
  if (e.amount !== undefined) text += ` · changed ${(e.amount * 100).toFixed(1)}%`;
  return text;
}
