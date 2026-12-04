import { defineConfig } from "vite";
import solid from "vite-plugin-solid";

// In development the page talks to a locally running relay (cargo run -p remote-relay).
export default defineConfig({
  plugins: [solid()],
  server: { proxy: { "/api": "http://127.0.0.1:8080", "/sig": { target: "ws://127.0.0.1:8080", ws: true } } },
  build: { target: "es2022" },
});
