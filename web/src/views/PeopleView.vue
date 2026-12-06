<script setup>
// People: who is registered, enrol someone, remove them, see who is in view —
// as tools/people.py does in a terminal, over the same files. Names, counts
// and each sample's face: the fingerprints never leave the people folder
// (AD-16). A sample's face is the very image its fingerprint was taken from,
// so a bad one (a blink, someone else) can be seen and removed, and more
// added (the user, 2026-12-05).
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

async function enrol(add = false, who = name.value.trim()) {
  error.value = "";
  try {
    const out = await post("/api/people", { name: who, seconds: seconds.value, add });
    state.job = out.job;
  } catch (e) {
    error.value = e.message;
  }
}

// One person's samples, each with its face.
const open = ref(null);
const samples = ref([]);
async function show(p) {
  if (open.value === p.name) {
    open.value = null;
    return;
  }
  open.value = p.name;
  await loadSamples();
}
async function loadSamples() {
  if (!open.value) return;
  try {
    samples.value = (await get(`/api/people/${encodeURIComponent(open.value)}/samples`)).samples;
  } catch (e) {
    samples.value = [];
    loadError.value = e.message;
  }
}
watch(() => state.registry.people, loadSamples);
// An enrolment that just finished may have added to the open person.
watch(() => state.job?.state, (s) => s && s !== "running" && loadSamples());

async function dropSample(i) {
  try {
    const out = await remove(`/api/people/${encodeURIComponent(open.value)}/samples/${i}`);
    if (!out.left) open.value = null;
  } catch (e) {
    loadError.value = e.message;
  }
  await refresh();
  await loadSamples();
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
            <tr><th>Name</th><th>Samples</th><th class="wide">Enrolled</th><th></th></tr>
          </thead>
          <tbody>
            <template v-for="p in people" :key="p.name">
              <tr>
                <td><strong>{{ p.name }}</strong></td>
                <td class="num">
                  {{ p.fingerprints }}
                  <span v-if="p.crops < p.fingerprints" class="meta">({{ p.crops }} with a face)</span>
                </td>
                <td class="meta wide">{{ p.enrolled || "?" }}</td>
                <td class="actions">
                  <button @click="show(p)">{{ open === p.name ? "Hide" : "Samples" }}</button>
                  <button :disabled="busy || !!elsewhere" @click="enrol(true, p.name)">Add more</button>
                  <button class="danger" :disabled="busy" @click="drop(p)">Remove</button>
                </td>
              </tr>
              <tr v-if="open === p.name">
                <td colspan="4">
                  <div class="samples">
                    <figure v-for="sm in samples" :key="sm.index">
                      <img v-if="sm.crop" :src="sm.crop" :alt="`sample ${sm.index}`" />
                      <div v-else class="noface">no face saved</div>
                      <button class="danger small" :disabled="busy" title="Remove this sample" @click="dropSample(sm.index)">✕</button>
                    </figure>
                  </div>
                  <p class="hint">
                    The face each fingerprint was taken from. Remove any that is not
                    {{ p.name }}, or blurred; “Add more” records {{ seconds }} s more and keeps these —
                    from where the camera will see them, the way they sit.
                  </p>
                </td>
              </tr>
            </template>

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

<style scoped>
.actions { white-space: nowrap; }
.actions button + button { margin-left: 4px; }
.samples { display: flex; flex-wrap: wrap; gap: 6px; }
.samples figure { position: relative; margin: 0; }
.samples img, .samples .noface {
  width: 84px; height: 84px; border-radius: 6px; object-fit: cover; display: block;
}
.samples .noface {
  display: flex; align-items: center; justify-content: center; text-align: center;
  font-size: 11px; opacity: 0.6; border: 1px dashed currentColor;
}
.samples button.small {
  position: absolute; top: 2px; right: 2px; padding: 0 5px; line-height: 18px; font-size: 11px;
}
</style>
