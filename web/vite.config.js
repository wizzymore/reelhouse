import { defineConfig, lazyPlugins } from "vite-plus";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";

// In the browser the UI talks to the server on the same origin. During
// development, Vite proxies /api to a locally running server.
const server = process.env.REELHOUSE_DEV_SERVER ?? "http://localhost:7480";

export default defineConfig({
  plugins: lazyPlugins(() => [tailwindcss(), svelte()]),
  server: {
    port: 5480,
    strictPort: true,
    proxy: { "/api": { target: server, changeOrigin: true } },
  },
  build: { target: "es2022" },
});
