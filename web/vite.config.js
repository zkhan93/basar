// Built to static files that nodes/webwatch.py serves (tools/build-web.sh):
// no server of its own in production. `npm run dev` serves the source with
// hot reload and passes everything else to the running node, so the page
// can be worked on against the real camera.
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";

const node = process.env.BASAR_WEB || "http://127.0.0.1:8095";

export default defineConfig({
  plugins: [vue()],
  server: {
    host: true,
    proxy: Object.fromEntries(["/api", "/events", "/stream", "/thumb"].map((p) => [p, node])),
  },
  build: { outDir: "dist", emptyOutDir: true },
});
