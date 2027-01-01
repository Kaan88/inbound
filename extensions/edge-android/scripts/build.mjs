// Builds the test extension into dist. No packages: Node (22.13 or later) removes the types itself. The capture rules come
// from the desktop extension's sources as they are; its own build and files are not touched.
import { copyFile, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { stripTypeScriptTypes } from "node:module";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const repo = path.resolve(root, "..", "..");
const dist = path.join(root, "dist");

const IMPORT = /(\bfrom\s+")(\.{1,2}\/[^"]+)(")/g;
const withoutType = (specifier) => specifier.replace(/\.ts$/, "");

/** Every module the entry points reach, written side by side as plain JavaScript. */
async function modules(entries) {
  const sources = new Map();
  const queue = entries.map((name) => path.join(root, "src", `${name}.ts`));
  while (queue.length > 0) {
    const file = queue.pop();
    const name = path.basename(file, ".ts");
    const known = sources.get(name);
    if (known?.file === file) continue;
    if (known) throw new Error(`${file} and ${known.file} would both be ${name}.js`);
    const code = stripTypeScriptTypes(await readFile(file, "utf8"))
      // Node leaves "import type" lines out; what is left is loaded by the browser.
      .replace(IMPORT, (_, before, specifier, after) => {
        queue.push(path.resolve(path.dirname(file), `${withoutType(specifier)}.ts`));
        return `${before}./${path.basename(withoutType(specifier))}.js${after}`;
      });
    sources.set(name, { file, code });
  }
  return sources;
}

await rm(dist, { recursive: true, force: true });
await mkdir(path.join(dist, "icons"), { recursive: true });
for (const [name, { code }] of await modules(["background", "handoff", "popup"])) {
  await writeFile(path.join(dist, `${name}.js`), code.replace(/[ \t]+$/gm, ""));
}
for (const file of ["manifest.json", "handoff.html", "popup.html", "mobile.css"]) {
  await copyFile(path.join(root, file), path.join(dist, file));
}
await copyFile(path.join(repo, "webui", "src", "tokens.css"), path.join(dist, "tokens.css"));
for (const size of [16, 32, 48, 128]) {
  await copyFile(path.join(repo, "extensions", "chrome", "icons", `icon${size}.png`), path.join(dist, "icons", `icon${size}.png`));
}
console.log(`Built ${JSON.parse(await readFile(path.join(dist, "manifest.json"), "utf8")).version} -> ${dist}`);
