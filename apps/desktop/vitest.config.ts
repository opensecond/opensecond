import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";

export default defineConfig({
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  test: {
    environment: "jsdom",
    // Above the 5s findBy/waitFor limit in testSetup.ts, with room for tests that wait more than once.
    testTimeout: 15_000,
    setupFiles: ["./src/testSetup.ts"],
    include: ["src/**/*.test.{ts,tsx}", "electron/**/*.test.ts"],
    // Prebuilt ESM @opensecond/ext-* packages import @opensecond/client-kernel (raw .ts source with extensionless imports).
    server: { deps: { inline: [/@opensecond[+/]ext-/] } },
  },
});
