<script setup>
// The recording in progress: the same steps, in the same words, the
// terminal shows (tools/registry.py) — the live line big, the rest as a log.
import { computed, ref } from "vue";
import { state } from "../store.js";
import { post } from "../api.js";

const props = defineProps({ kinds: { type: Array, required: true } });
const error = ref("");
const job = computed(() => (state.job && props.kinds.includes(state.job.what) ? state.job : null));
const live = computed(() => job.value?.live);
// Green while it sees you (a hand, a face), red while it does not.
const seen = computed(() => {
  const l = live.value;
  if (!l) return "";
  if (l.hand === true || l.stage === "recording" || l.stage === "move") return "yes";
  if (l.hand === false) return "no";
  return "";
});

function cls(line) {
  if (line.startsWith("warning") || line.startsWith("only") || line.startsWith("not a swipe")) return "warn";
  if (line.startsWith("✓") || line.startsWith("Registered") || line.startsWith("Replaced")) return "ok";
  return "";
}

async function cancel() {
  try {
    await post("/api/job/cancel");
  } catch (e) {
    error.value = e.message;
  }
}
</script>

<template>
  <div v-if="job" class="panel job">
    <div class="form">
      <strong>{{ job.what === "enrol" ? "Enrolling" : "Recording" }} {{ job.name }}</strong>
      <span class="state" :class="job.state">{{ job.state }}</span>
      <button v-if="job.state === 'running'" class="danger" @click="cancel">Cancel</button>
    </div>
    <div v-if="job.state === 'running'" class="now" :class="seen">{{ live ? live.text : "…" }}</div>
    <ol>
      <li v-for="(line, i) in job.lines" :key="i" :class="cls(line)">{{ line }}</li>
    </ol>
    <p v-if="error" class="error">{{ error }}</p>
  </div>
</template>
