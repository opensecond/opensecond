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
          patterns: [
            {
              group: [
                "node:*",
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
                "react",
                "react/*",
                "react-dom",
                "react-dom/*",
                "react-native",
                "react-native/*",
                "expo",
                "expo/*",
                "expo-*",
                "electron",
                "electron/*",
                "@opensecond/*",
              ],
              message: "Code in packages/design-tokens must stay pure Layer 0 JS with zero runtime, platform, or workspace imports.",
            },
          ],
        },
      ],
      "no-restricted-globals": [
        "error",
        {
          name: "Buffer",
          message: "Do not use Buffer in Layer 0 design tokens.",
        },
        {
          name: "window",
          message: "Do not reference DOM globals in Layer 0 design tokens.",
        },
        {
          name: "document",
          message: "Do not reference DOM globals in Layer 0 design tokens.",
        },
        {
          name: "navigator",
          message: "Do not reference DOM globals in Layer 0 design tokens.",
        },
        {
          name: "localStorage",
          message: "Do not reference DOM globals in Layer 0 design tokens.",
        },
        {
          name: "sessionStorage",
          message: "Do not reference DOM globals in Layer 0 design tokens.",
        },
      ],
    },
  },
  { files: ["**/*.js"], extends: [tseslint.configs.disableTypeChecked] },
  comments.recommended,
  { rules: { "@eslint-community/eslint-comments/require-description": ["error", { ignore: [] }] } },
  prettierConfig,
]);
