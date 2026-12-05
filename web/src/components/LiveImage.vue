<script setup>
// The node's MJPEG stream: every browser's <img> plays it, no JavaScript
// decoding. Pixels come only from this node (AD-2).
import { ref, watch, onBeforeUnmount } from "vue";
import { state } from "../store.js";

defineProps({ small: Boolean });
const img = ref(null);
const src = ref(`/stream?t=${Date.now()}`);

function again() {
  src.value = `/stream?t=${Date.now()}`;
}
// The feed came back after a node restart: the old stream is dead.
watch(() => state.reconnects, again);
// If the stream drops, try again after a pause.
function failed() {
  setTimeout(again, 1000);
}
// An <img> taken out of the page can keep its connection open; emptying it
// closes the stream, so the node stops encoding for a page no one has open.
onBeforeUnmount(() => {
  if (img.value) img.value.src = "";
});
</script>

<template>
  <div class="live" :class="{ small }">
    <img ref="img" :src="src" alt="the newest frame, with detections" @error="failed" />
  </div>
</template>
