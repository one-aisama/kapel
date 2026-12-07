// The default security rules of Kapel for js and ts files; none of them needs type information.
import tseslint from "typescript-eslint";

const rules = {
  "no-eval": "error",
  "no-implied-eval": "error",
  "no-new-func": "error",
  "no-script-url": "error",
};

// The rules on global names see only the names declared here.
const globals = Object.fromEntries(
  ["Function", "eval", "execScript", "global", "globalThis", "self", "setInterval", "setTimeout", "window"].map(
    (name) => [name, "readonly"],
  ),
);

export default [
  { files: ["**/*.{js,mjs,cjs,jsx}"], languageOptions: { globals, parserOptions: { ecmaFeatures: { jsx: true } } }, rules },
  { files: ["**/*.{ts,mts,cts,tsx}"], languageOptions: { globals, parser: tseslint.parser }, rules },
];
