<script setup>
// Gestures: what is registered, record a new one, remove one, try them —
// as tools/gestures.py does in a terminal, over the same files.
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { state, live } from "../store.js";
import { get, post, remove } from "../api.js";
import JobPanel from "../components/JobPanel.vue";
import LiveImage from "../components/LiveImage.vue";

const KINDS = ["command", "wake", "ignore", "swipe"];
const CHOICES = [
  { id: "command", title: "Command pose", help: "A held hand pose that counts once the wake gesture armed it." },
  { id: "wake", title: "Wake pose", help: "Hold it ~1 s to arm, then a command within 4 s. One at a time: the old wake pose becomes a command." },
  { id: "ignore", title: "Ignore pose", help: "Never a gesture: a fist, a relaxed hand — poses nearer it than the wake pose are left alone." },
  { id: "swipe-shown", title: "Swipe, shown", help: "Show the movement twice and it learns which way that is — for when you sit side-on to the camera." },
  { id: "swipe-named", title: "Swipe, by direction", help: "Named as if you faced the camera: right is your right. Nothing to record." },
];

const gestures = ref([]);
const threshold = ref(0.35);
const elsewhere = ref(null); // a recording the terminal holds
const loadError = ref("");
const name = ref("");
const choice = ref("command");
const takes = ref(3);
const direction = ref("right");
const error = ref("");
const said = ref("");
const busy = computed(() => state.job?.state === "running");
const noWake = computed(() => gestures.value.length && !gestures.value.some((g) => g.role === "wake"));

async function refresh() {
  try {
    const data = await get("/api/gestures");
    gestures.value = data.gestures;
    threshold.value = data.threshold;
    elsewhere.value = data.recording;
    loadError.value = "";
  } catch (e) {
    loadError.value = e.message;
  }
}
watch(() => state.registry.gestures, refresh);
onMounted(refresh);

async function record() {
  error.value = said.value = "";
  const body = { name: name.value.trim() };
  if (choice.value === "swipe-named") Object.assign(body, { kind: "swipe", direction: direction.value });
  else if (choice.value === "swipe-shown") body.kind = "swipe";
  else Object.assign(body, { kind: "pose", role: choice.value, takes: takes.value });
  try {
    const out = await post("/api/gestures", body);
    if (out.done) {
      said.value = out.done.text;
      refresh();
    } else if (out.job) {
      state.job = out.job; // before the feed says so, so the panel shows at once
    }
  } catch (e) {
    error.value = e.message;
  }
}

async function drop(g) {
  if (!confirm(`Remove the gesture “${g.name}”? The gestures node forgets it within a second.`)) return;
  try {
    await remove(`/api/gestures/${encodeURIComponent(g.name)}`);
  } catch (e) {
    loadError.value = e.message;
  }
  refresh();
}

// Try them: each hand's nearest gesture, and what the node decides.
const trying = ref(false);
const hands = ref({});
const decisions = ref([]);
let stop = null;
function toggleTry() {
  if (stop) {
    stop();
    stop = null;
    trying.value = false;
    hands.value = {};
    return;
  }
  trying.value = true;
  stop = live("/api/gestures/live", (m) => {
    if (m.kind === "hand") hands.value[m.track] = { ...m, at: Date.now() };
    else if (m.kind === "gone") delete hands.value[m.track];
    else if (m.kind === "event") {
      decisions.value.unshift({ ...m.event, at: Date.now() });
      decisions.value.length = Math.min(decisions.value.length, 8);
    }
  });
}
// A hand not seen for a second has gone, whether or not `disappeared` came.
const shown = ref([]);
const timer = setInterval(() => {
  shown.value = Object.values(hands.value).filter((h) => Date.now() - h.at < 1000);
}, 200);
onBeforeUnmount(() => {
  clearInterval(timer);
  if (stop) stop();
});

function decision(e) {
  if (e.type === "gesture_armed") return `● armed by ${e.person ? e.person + "'s " : ""}${e.side} hand ${e.track} (${e.wake})`;
  if (e.type === "gesture") return `★ ${e.name} — ${e.side} hand ${e.track}` + (e.kind === "swipe" ? `, ${e.travel} palms` : `, held ${e.held_s} s`);
  if (e.type === "gesture_disarmed") return `○ disarmed (${e.reason})`;
  return `node has: wake ${e.wake ?? "none"}, commands ${(e.commands || []).join(", ") || "none"}`;
}
</script>

<template>
  <div class="split">
    <section>
      <h2><span>Registered gestures</span><span class="meta">{{ gestures.length }}</span></h2>
      <div class="panel scroll">
        <table v-if="gestures.length">
          <thead>
            <tr><th>Name</th><th>Role</th><th>Kind</th><th class="wide">Recorded</th><th></th></tr>
          </thead>
          <tbody>
            <tr v-for="g in gestures" :key="g.name">
              <td><strong>{{ g.name }}</strong></td>
              <td><span class="tag" :class="g.role">{{ g.role }}</span></td>
              <td class="num">{{ g.kind === "swipe" ? `swipe ${g.direction}` : `pose · ${g.samples} samples` }}</td>
              <td class="meta wide">{{ g.recorded || "?" }}</td>
              <td><button class="danger" :disabled="busy" @click="drop(g)">Remove</button></td>
            </tr>
          </tbody>
        </table>
        <p v-else class="hint">No gestures yet: record a wake pose first, then some commands.</p>
      </div>
      <p v-if="noWake" class="error">No wake gesture: commands will never be recognised.</p>
      <p v-if="loadError" class="error">{{ loadError }}</p>
      <p class="hint">
        The same files as <code>tools/gestures.py</code>; the gestures node reads them again within a
        second. Gestures count only from registered people's right hands.
      </p>

      <h2><span>Register a gesture</span></h2>
      <div class="panel">
        <div class="form">
          <label>Name <input v-model="name" type="text" placeholder="thumbs_up" pattern="[a-z0-9][a-z0-9_\-]{0,31}" /></label>
          <label v-if="!choice.startsWith('swipe')">Takes <input v-model.number="takes" type="number" min="1" max="10" /></label>
          <label v-if="choice === 'swipe-named'">Direction
            <select v-model="direction"><option v-for="d in ['left', 'right', 'up', 'down']" :key="d">{{ d }}</option></select>
          </label>
        </div>
        <div class="choices">
          <label v-for="c in CHOICES" :key="c.id" class="choice" :class="{ on: choice === c.id }">
            <span><input v-model="choice" type="radio" :value="c.id" />{{ c.title }}</span>
            <small>{{ c.help }}</small>
          </label>
        </div>
        <div class="form">
          <button class="primary" :disabled="busy || !name.trim() || !!elsewhere" @click="record">
            {{ choice === "swipe-named" ? "Register" : "Start recording" }}
          </button>
          <span v-if="elsewhere" class="meta">a terminal is recording {{ elsewhere }}</span>
          <span v-else-if="!choice.startsWith('swipe')" class="meta">
            each take waits for your hand, counts down 3 s, then records 1.5 s — vary it a little between takes
          </span>
        </div>
        <p v-if="error" class="error">{{ error }}</p>
        <p v-if="said" class="good">{{ said }}</p>
      </div>
      <JobPanel :kinds="KINDS" style="margin-top: 10px" />
    </section>

    <section>
      <h2><span>Camera</span></h2>
      <LiveImage small />
      <h2>
        <span>Try them</span>
        <button @click="toggleTry">{{ trying ? "Stop" : "Start" }}</button>
      </h2>
      <p class="hint">Each hand's nearest gesture and how near; under {{ threshold }} it matches.</p>
      <template v-if="trying">
        <ul class="rows">
          <li v-for="h in shown" :key="h.track" :class="{ match: h.match && h.role !== 'ignore' }">
            {{ h.side }} hand {{ h.track }} · nearest <strong>{{ h.nearest ?? "—" }}</strong>
            <span v-if="h.role" class="tag" :class="h.role" style="margin-left: 6px">{{ h.role }}</span>
            <span v-if="h.distance !== null">{{ h.distance.toFixed(2) }}</span>
            · <span :class="{ good: h.match && h.role !== 'ignore' }">
              {{ !h.match ? "no match" : h.role === "ignore" ? "ignored" : "MATCH" }}
            </span>
            <div v-if="h.distance !== null" class="bar">
              <span :class="{ near: h.match }" :style="{ width: `${Math.max(4, 100 - (h.distance / (threshold * 3)) * 100)}%` }"></span>
            </div>
          </li>
          <li v-if="!shown.length" class="meta">no hand</li>
        </ul>
        <h2><span>What the node decides</span></h2>
        <ul class="rows">
          <li v-for="(d, i) in decisions" :key="i" :class="{ match: d.type === 'gesture' }">{{ decision(d) }}</li>
          <li v-if="!decisions.length" class="meta">nothing yet</li>
        </ul>
      </template>
    </section>
  </div>
</template>
