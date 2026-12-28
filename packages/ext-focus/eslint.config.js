import js from "@eslint/js";
import comments from "@eslint-community/eslint-plugin-eslint-comments/configs";
import prettierConfig from "eslint-config-prettier/flat";
import { defineConfig } from "eslint/config";
import tseslint from "typescript-eslint";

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
            "os",
            "stream",
            "url",
            "util",
            "zlib",
            "buffer",
            "child_process",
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
            message: "Code in packages/ext-focus must stay pure, zero-I/O, framework-neutral, and isolated from other extensions.",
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
              ],
              message: "Code in packages/ext-focus must stay pure, zero-I/O, framework-neutral, and isolated from other extensions.",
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
          message: "Do not reference DOM globals inside packages/ext-focus.",
        },
        {
          name: "document",
          message: "Do not reference DOM globals inside packages/ext-focus.",
        },
        {
          name: "localStorage",
          message: "Do not reference DOM globals inside packages/ext-focus.",
        },
        {
          name: "sessionStorage",
          message: "Do not reference DOM globals inside packages/ext-focus.",
        },
        {
          name: "navigator",
          message: "Do not reference DOM globals inside packages/ext-focus.",
        },
        {
          name: "HTMLElement",
          message: "Do not reference DOM globals inside packages/ext-focus.",
        },
      ],
    },
  },
  { files: ["**/*.js"], extends: [tseslint.configs.disableTypeChecked] },
  comments.recommended,
  { rules: { "@eslint-community/eslint-comments/require-description": ["error", { ignore: [] }] } },
  prettierConfig,
]);
