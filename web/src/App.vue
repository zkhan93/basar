<script setup>
import { onMounted } from "vue";
import { state, connect } from "./store.js";

onMounted(connect);
</script>

<template>
  <header class="top">
    <h1>Basar</h1>
    <nav>
      <RouterLink to="/">Live</RouterLink>
      <RouterLink to="/gestures">Gestures</RouterLink>
      <RouterLink to="/people">People</RouterLink>
      <RouterLink to="/health">Health</RouterLink>
    </nav>
    <span class="conn" :title="state.connected ? 'connected to the node' : 'reconnecting'">
      <span class="dot" :class="{ on: state.connected }"></span>
      <span class="meta">{{ state.connected ? "live" : "reconnecting…" }}</span>
    </span>
    <RouterLink
      v-if="state.job && state.job.state === 'running'"
      class="recording"
      :to="state.job.what === 'enrol' ? '/people' : '/gestures'"
    >
      ● recording {{ state.job.name }}
    </RouterLink>
  </header>
  <main>
    <RouterView />
  </main>
</template>
