<script setup>
import { ref } from "vue";
import { state } from "../store.js";
import { clock, detail, tagOf } from "../format.js";
import LiveImage from "../components/LiveImage.vue";

const zoomed = ref(null);
</script>

<template>
  <section>
    <LiveImage />
    <div class="caption">
      Newest frame. Blue: faces, named once recognised; green: objects; pink: hands with their 21
      points — each followed until it disappears, with its track number and, while moving, its
      speed. Red: motion nothing known explains. Thin yellow: raw motion regions.
    </div>
  </section>
  <section>
    <h2><span>History</span><span class="meta">{{ state.history.length }} kept</span></h2>
    <ul class="history">
      <li v-for="entry in state.history" :key="entry.id" :class="{ fresh: entry.fresh }">
        <img
          v-if="entry.thumb"
          class="thumb"
          :src="`/thumb/${entry.id}.jpg`"
          :alt="entry.event.type"
          loading="lazy"
          @click="zoomed = `/thumb/${entry.id}.jpg`"
        />
        <div v-else class="thumb">no frame</div>
        <div>
          <div class="what">
            <span class="tag" :class="tagOf(entry.event)">{{
              entry.event.type === "unexplained_motion" ? "unexplained" : entry.event.type
            }}</span>{{ entry.note }}
          </div>
          <div class="meta">{{ detail(entry.event) }}</div>
          <div class="meta">
            {{ clock(entry.event.ts || Date.now() / 1000) }} · {{ entry.event.node }}
            <template v-if="entry.offset_ms">
              · nearest frame, {{ entry.offset_ms > 0 ? "+" : "" }}{{ entry.offset_ms }} ms
            </template>
          </div>
        </div>
      </li>
    </ul>
  </section>
  <div v-if="zoomed" class="zoom" @click="zoomed = null"><img :src="zoomed" alt="" /></div>
</template>
