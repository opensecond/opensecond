import js from "@eslint/js";
import comments from "@eslint-community/eslint-plugin-eslint-comments/configs";
import prettierConfig from "eslint-config-prettier/flat";
import reactHooks from "eslint-plugin-react-hooks";
import { defineConfig } from "eslint/config";
import tseslint from "typescript-eslint";

/*
 * Token and scale locks. Colours come from theme tokens (`var(--eh-*)`), never raw hex, and text
 * sizes come from the type roles (`text-page-title` … `text-micro`), never `text-[Npx]`. The
 * theme folder (where the tokens live) and tests are free to use literal values.
 */
const HEX = "#(?:[0-9a-fA-F]{3,4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})";
const HEX_LOCKS = [
  {
    selector: `Literal[value=/^${HEX}$/]`,
    message: "Raw hex colour: use a theme token (var(--eh-*)) or add it to src/design-system/theme/.",
  },
  {
    selector: `Literal[value=/\\[${HEX}\\]/]`,
    message: "Arbitrary hex colour utility: use a theme token (var(--eh-*)).",
  },
  {
    selector: `TemplateElement[value.raw=/\\[${HEX}\\]/]`,
    message: "Arbitrary hex colour utility: use a theme token (var(--eh-*)).",
  },
];
const TYPE_SCALE_LOCKS = [
  {
    selector: "Literal[value=/text-\\[\\d+(?:\\.\\d+)?px\\]/]",
    message:
      "Arbitrary font size: use a type role (text-display, -hero, -title, -card-title, -screen-title, -lead, -page-title, -section-title, -chat, -body-lg, -body, -list, -caption, -micro, -greeting, -header, -row, -tab, -meta, -kbd).",
  },
  {
    selector: "TemplateElement[value.raw=/text-\\[\\d+(?:\\.\\d+)?px\\]/]",
    message:
      "Arbitrary font size: use a type role (text-display, -hero, -title, -card-title, -screen-title, -lead, -page-title, -section-title, -chat, -body-lg, -body, -list, -caption, -micro, -greeting, -header, -row, -tab, -meta, -kbd).",
  },
];
const LOCKED_FILES = ["src/design-system/primitives/**/*.{ts,tsx}", "src/features/**/*.{ts,tsx}"];
const UNLOCKED_FILES = ["**/*.test.{ts,tsx}", "src/design-system/theme/**"];
/** A few provider-sign-in screens still carry pixel sizes; they move to type roles with the shell pass. */
const TYPE_SCALE_PENDING = [
  "src/features/onboarding/*SubscriptionCard.tsx",
  "src/features/onboarding/OnboardingFlow.tsx",
  "src/features/settings/SettingsCredentialsAndAgentsPanes.tsx",
  "src/features/settings/SettingsPrivacyUpdatesShortcutsPanes.tsx",
];

export default defineConfig([
  { ignores: ["node_modules/**", "dist/**", "coverage/**", "release/**"] },
  js.configs.recommended,
  tseslint.configs.recommendedTypeChecked,
  {
    languageOptions: {
      parserOptions: {
        projectService: true,
        tsconfigRootDir: import.meta.dirname,
      },
    },
    plugins: {
      "react-hooks": reactHooks,
    },
    rules: {
      "@typescript-eslint/no-explicit-any": "error",
      "@typescript-eslint/ban-ts-comment": ["error", { "ts-expect-error": "allow-with-description", minimumDescriptionLength: 10 }],
      "@typescript-eslint/no-floating-promises": ["error", { ignoreVoid: false }],
      "@typescript-eslint/no-misused-promises": "error",
      "no-console": "error",
      "react-hooks/rules-of-hooks": "error",
      "react-hooks/exhaustive-deps": "error",
    },
  },
  {
    files: ["**/*.js", "**/*.mjs", "**/*.cjs"],
    extends: [tseslint.configs.disableTypeChecked],
    languageOptions: {
      globals: {
        Buffer: "readonly",
        MouseEvent: "readonly",
        NodeFilter: "readonly",
        URL: "readonly",
        __dirname: "readonly",
        clearTimeout: "readonly",
        console: "readonly",
        document: "readonly",
        exports: "readonly",
        fetch: "readonly",
        module: "readonly",
        process: "readonly",
        require: "readonly",
        setTimeout: "readonly",
        window: "readonly",
      },
    },
    rules: { "no-console": "off" },
  },
  {
    files: ["**/*.cjs"],
    rules: { "@typescript-eslint/no-require-imports": "off" },
  },
  {
    files: LOCKED_FILES,
    ignores: UNLOCKED_FILES,
    rules: { "no-restricted-syntax": ["error", ...HEX_LOCKS, ...TYPE_SCALE_LOCKS] },
  },
  {
    files: TYPE_SCALE_PENDING,
    rules: { "no-restricted-syntax": ["error", ...HEX_LOCKS] },
  },
  comments.recommended,
  { rules: { "@eslint-community/eslint-comments/require-description": ["error", { ignore: [] }] } },
  prettierConfig,
]);
