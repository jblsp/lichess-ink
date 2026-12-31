import { defineConfig } from "vite";
import { authOrigin } from "../auth/origin.ts";

const value = authOrigin(process.env.LICHESS_INK_AUTH_ORIGIN);

export default defineConfig({
  base: "./",
  define: { __AUTH_ORIGIN__: JSON.stringify(value) },
  build: {
    outDir: "../target/pages",
    emptyOutDir: true,
    rolldownOptions: { input: ["index.html", "auth/index.html"] },
  },
});
