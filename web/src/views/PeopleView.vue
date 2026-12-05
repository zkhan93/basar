<script setup>
// People: who is registered, enrol someone, remove them, see who is in view —
// as tools/people.py does in a terminal, over the same files. Names and
// counts only: the fingerprints never leave the people folder (AD-16).
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { state, live } from "../store.js";
import { get, post, remove } from "../api.js";
import JobPanel from "../components/JobPanel.vue";
import LiveImage from "../components/LiveImage.vue";

const people = ref([]);
const threshold = ref(0.45);
const elsewhere = ref(null);
const loadError = ref("");
const name = ref("");
const seconds = ref(30);
const error = ref("");
const busy = computed(() => state.job?.state === "running");

async function refresh() {
  try {
    const data = await get("/api/people");
    people.value = data.people;
    threshold.value = data.threshold;
    elsewhere.value = data.recording;
    loadError.value = "";
  } catch (e) {
    loadError.value = e.message;
  }
}
watch(() => state.registry.people, refresh);
onMounted(refresh);

async function enrol() {
  error.value = "";
  try {
    const out = await post("/api/people", { name: name.value.trim(), seconds: seconds.value });
    state.job = out.job;
  } catch (e) {
    error.value = e.message;
  }
}

async function drop(p) {
  if (!confirm(`Remove “${p.name}”? The people node forgets them within a second.`)) return;
  try {
    await remove(`/api/people/${encodeURIComponent(p.name)}`);
  } catch (e) {
    loadError.value = e.message;
  }
  refresh();
}

// Who is in view: the people node's answer, and how like each person.
const watching = ref(false);
const faces = ref({});
let stop = null;
function toggle() {
  if (stop) {
    stop();
    stop = null;
    watching.value = false;
    faces.value = {};
    return;
  }
  watching.value = true;
  stop = live("/api/people/live", (m) => {
    if (m.kind === "face") faces.value[m.track] = { ...faces.value[m.track], ...m, at: Date.now() };
    else if (m.kind === "identified" && faces.value[m.track]) faces.value[m.track].person = m.person;
    else if (m.kind === "gone") delete faces.value[m.track];
  });
}
onBeforeUnmount(() => stop && stop());

function who(f) {
  if (!("person" in f)) return "…";
  return f.person ?? "no one registered";
}
</script>

<template>
  <div class="split">
    <section>
      <h2><span>Registered people</span><span class="meta">{{ people.length }}</span></h2>
      <div class="panel scroll">
        <table v-if="people.length">
          <thead>
            <tr><th>Name</th><th>Fingerprints</th><th class="wide">Enrolled</th><th></th></tr>
          </thead>
          <tbody>
            <tr v-for="p in people" :key="p.name">
              <td><strong>{{ p.name }}</strong></td>
              <td class="num">{{ p.fingerprints }}</td>
              <td class="meta wide">{{ p.enrolled || "?" }}</td>
              <td><button class="danger" :disabled="busy" @click="drop(p)">Remove</button></td>
            </tr>
          </tbody>
        </table>
        <p v-else class="hint">No one registered — anyone's gestures count.</p>
      </div>
      <p v-if="loadError" class="error">{{ loadError }}</p>
      <p class="hint">
        The same files as <code>tools/people.py</code>, kept on this laptop and out of git. Once
        anyone is registered, gestures count only from registered people.
      </p>

      <h2><span>Enrol someone</span></h2>
      <div class="panel">
        <p class="hint" style="margin-top: 0">
          Sit where you will be when you use it. Look at the camera, turn your head a little, look
          at your desk — the way it will see you. It follows the biggest face in view.
        </p>
        <div class="form">
          <label>Name <input v-model="name" type="text" placeholder="zeeshan" /></label>
          <label>Seconds <input v-model.number="seconds" type="number" min="5" max="120" /></label>
          <button class="primary" :disabled="busy || !name.trim() || !!elsewhere" @click="enrol">Start enrolling</button>
          <span v-if="elsewhere" class="meta">a terminal is enrolling {{ elsewhere }}</span>
        </div>
        <p v-if="error" class="error">{{ error }}</p>
      </div>
      <JobPanel :kinds="['enrol']" style="margin-top: 10px" />
    </section>

    <section>
      <h2><span>Camera</span></h2>
      <LiveImage small />
      <h2>
        <span>Who is in view</span>
        <button @click="toggle">{{ watching ? "Stop" : "Start" }}</button>
      </h2>
      <p class="hint">
        Each face as the faces node fingerprints it (about once a second): who the people node says
        it is, and how similar it is to each registered person — {{ threshold }} or more is them.
      </p>
      <ul v-if="watching" class="rows">
        <li v-for="f in Object.values(faces)" :key="f.track" :class="{ match: f.person }">
          face {{ f.track }} ({{ Math.round(f.face_px) }} px):
          <strong :class="{ good: f.person }">{{ who(f) }}</strong>
          <div v-for="[n, s] in f.similar" :key="n" class="meta">
            {{ n }} {{ s.toFixed(2) }}
            <div class="bar"><span :class="{ near: s >= threshold }" :style="{ width: `${Math.max(2, s * 100)}%` }"></span></div>
          </div>
          <div v-if="!f.similar.length" class="meta">nobody registered</div>
        </li>
        <li v-if="!Object.keys(faces).length" class="meta">no face yet</li>
      </ul>
    </section>
  </div>
</template>
