import { createApp } from "vue";
import { createRouter, createWebHistory } from "vue-router";
import App from "./App.vue";
import LiveView from "./views/LiveView.vue";
import "./style.css";

// Real paths, not #/…: the node answers any path it does not know with the
// app (webwatch.py `static_file`), so a reload or a shared link works.
// Pages other than Live load when first opened: the phone that only
// watches never downloads the rest.
const router = createRouter({
  history: createWebHistory(),
  routes: [
    { path: "/", component: LiveView, meta: { title: "Live" } },
    { path: "/gestures", component: () => import("./views/GesturesView.vue"), meta: { title: "Gestures" } },
    { path: "/people", component: () => import("./views/PeopleView.vue"), meta: { title: "People" } },
    { path: "/health", component: () => import("./views/HealthView.vue"), meta: { title: "Health" } },
    { path: "/:rest(.*)", redirect: "/" },
  ],
});
router.afterEach((to) => {
  document.title = `Basar — ${to.meta.title}`;
});

createApp(App).use(router).mount("#app");
