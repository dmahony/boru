import { readdir, writeFile } from "node:fs/promises";
import { join } from "node:path";

const assetsDir = new URL("../public/twemoji/svg/", import.meta.url);
const output = new URL("../src/twemoji-assets.ts", import.meta.url);
const names = (await readdir(assetsDir))
  .filter((name) => name.endsWith(".svg"))
  .map((name) => name.slice(0, -4))
  .sort();

await writeFile(
  output,
  `// Generated from public/twemoji/svg; run pnpm generate:twemoji.\nexport const twemojiAssetKeys = new Set([\n${names.map((name) => `  ${JSON.stringify(name)},`).join("\n")}\n]);\n`,
);
console.log(`Generated ${names.length} Twemoji asset keys.`);
