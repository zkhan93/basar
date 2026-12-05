<script setup>
// Each node's health, as it reports it every 2 s (protocol §3: `health`).
import { computed, onBeforeUnmount, ref } from "vue";
import { state } from "../store.js";
import { ago } from "../format.js";

const now = ref(Date.now());
const timer = setInterval(() => (now.value = Date.now()), 1000);
onBeforeUnmount(() => clearInterval(timer));

const rows = computed(() =>
  Object.entries(state.health)
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([node, h]) => ({ node, ...h, quiet: now.value - h.at > 6000 })),
);
</script>

<template>
  <h2><span>Nodes</span><span class="meta">{{ rows.length }} reporting · every 2 s</span></h2>
  <div class="panel scroll">
    <table v-if="rows.length">
      <thead>
        <tr>
          <th>Node</th><th>Rate</th><th>Received</th><th>Skipped</th><th>Analysed</th>
          <th>Latency p50 / max</th><th>Tracks</th><th>Last report</th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="r in rows" :key="r.node" :class="{ bad: r.quiet }">
          <td><strong>{{ r.node }}</strong></td>
          <td class="num">{{ r.fps === null ? "—" : `${r.fps.toFixed(1)} fps` }}</td>
          <td class="num">{{ r.event.frames_received }}</td>
          <td class="num">{{ r.event.frames_skipped }}</td>
          <td class="num">{{ r.event.frames_analysed ?? "—" }}</td>
          <td class="num">
            {{ r.event.latency_ms ? `${r.event.latency_ms.p50.toFixed(0)} / ${r.event.latency_ms.max.toFixed(0)} ms` : "—" }}
          </td>
          <td class="num">{{ Array.isArray(r.event.tracks) ? r.event.tracks.length : "—" }}</td>
          <td class="meta" :class="{ bad: r.quiet }">{{ ago(now - r.at) }}</td>
        </tr>
      </tbody>
    </table>
    <p v-else class="hint">No health reports yet — is the dataflow running? (<code>tools/up.sh --check</code>)</p>
  </div>
  <p class="hint">
    Latency is capture → event, over the last period. Skipped frames are the newest-frame-wins rule
    at work (AD-4): a slow node skips, it never queues. A node silent for more than 6 s is shown red.
  </p>
</template>
