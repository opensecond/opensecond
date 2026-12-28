import js from "@eslint/js";
import comments from "@eslint-community/eslint-plugin-eslint-comments/configs";
import prettierConfig from "eslint-config-prettier/flat";
import { defineConfig } from "eslint/config";
import tseslint from "typescript-eslint";

const RESTRICTED_MESSAGE =
  "Code in packages/ext-cloud-vm must stay pure, zero-I/O, and framework-neutral (only @opensecond/client-kernel and @opensecond/api-types).";

export default defineConfig([
  { ignores: ["node_modules/**", "dist/**"] },
  js.configs.recommended,
  tseslint.configs.recommendedTypeChecked,
  {
    languageOptions: { parserOptions: { projectService: true, tsconfigRootDir: import.meta.dirname } },
    rules: {
      "@typescript-eslint/no-explicit-any": "error",
      "@typescript-eslint/ban-ts-comment": ["error", { "ts-expect-error": "allow-with-description", minimumDescriptionLength: 10 }],
      "@typescript-eslint/no-floating-promises": ["error", { ignoreVoid: false }],
      "@typescript-eslint/no-misused-promises": "error",
      "no-console": "error",
    },
  },
  {
    files: ["src/**/*.ts"],
    ignores: ["src/**/*.test.ts"],
    rules: {
      "no-restricted-imports": [
        "error",
        {
          paths: [
            "fs",
            "path",
            "net",
            "tls",
            "http",
            "https",
            "crypto",
            "stream",
            "zlib",
            "buffer",
            "child_process",
            "os",
            "url",
            "util",
            "events",
            "worker_threads",
            "dns",
            "dgram",
            "timers",
            "process",
            "react",
            "react-dom",
            "react-native",
            "expo",
            "electron",
            "@opensecond/client-sync",
            "@opensecond/client-sync-node",
            "@opensecond/client-live",
            "@opensecond/client-api",
          ].map((name) => ({
            name,
            message: RESTRICTED_MESSAGE,
          })),
          patterns: [
            {
              group: [
                "node:*",
                "react*",
                "react/*",
                "react-dom/*",
                "react-native/*",
                "expo*",
                "expo/*",
                "electron*",
                "electron/*",
                "apps/*",
                "**/apps/**",
                "@opensecond/client-sync*",
                "@opensecond/client-sync/*",
                "@opensecond/client-sync-node/*",
                "@opensecond/client-live*",
                "@opensecond/client-live/*",
                "@opensecond/client-api*",
                "@opensecond/client-api/*",
                "@opensecond/ext-*",
                "@opensecond/ext-*/*",
              ],
              message: RESTRICTED_MESSAGE,
            },
          ],
        },
      ],
      "no-restricted-globals": [
        "error",
        {
          name: "Buffer",
          message: "Use Uint8Array instead of Buffer for React Native Hermes and browser compatibility.",
        },
        {
          name: "window",
          message: "DOM globals are forbidden in packages/ext-cloud-vm.",
        },
        {
          name: "document",
          message: "DOM globals are forbidden in packages/ext-cloud-vm.",
        },
        {
          name: "localStorage",
          message: "Use injected HostStorage instead of localStorage in packages/ext-cloud-vm.",
        },
        {
          name: "sessionStorage",
          message: "Use injected HostStorage instead of sessionStorage in packages/ext-cloud-vm.",
        },
        {
          name: "navigator",
          message: "DOM globals are forbidden in packages/ext-cloud-vm.",
        },
        {
          name: "HTMLElement",
          message: "DOM globals are forbidden in packages/ext-cloud-vm.",
        },
      ],
    },
  },
  { files: ["**/*.js"], extends: [tseslint.configs.disableTypeChecked] },
  comments.recommended,
  { rules: { "@eslint-community/eslint-comments/require-description": ["error", { ignore: [] }] } },
  prettierConfig,
]);
