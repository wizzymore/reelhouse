import { defineConfig } from "vite-plus";

// Workspace-wide Vite+ settings for `vp check` / `vp fmt` / `vp lint`.
// The web app's own build/dev config lives in web/vite.config.js.

// Generated from Rust by ts-rs (`cargo test -p api-types`); don't format or lint.
const generated = ["web/src/api/gen/**"];

export default defineConfig({
  fmt: {
    ignorePatterns: generated,
  },
  lint: {
    ignorePatterns: generated,
    jsPlugins: [{ name: "vite-plus", specifier: "vite-plus/oxlint-plugin" }],
    rules: { "vite-plus/prefer-vite-plus-imports": "error" },
    options: { typeAware: true, typeCheck: true },
  },
});
