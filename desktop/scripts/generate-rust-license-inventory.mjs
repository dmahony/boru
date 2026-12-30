import { execFileSync } from "node:child_process";
import { writeFile } from "node:fs/promises";

const repoRoot = new URL("../../", import.meta.url);
const report = JSON.parse(
  execFileSync("cargo-deny", ["list", "--format", "json"], {
    cwd: repoRoot,
    encoding: "utf8",
  }),
);
const licenses = report.licenses.map(([license, entries]) => [
  license,
  entries.map((value) => {
    const match = value.match(/^(\S+) (\S+) (.+)$/);
    if (!match) throw new Error(`Unexpected cargo-deny entry: ${value}`);
    const [, name, version, source] = match;
    return {
      name,
      version,
      source: source.startsWith("path+")
        ? "workspace path dependency"
        : "crates.io registry",
    };
  }),
]);

const inventory = {
  generatedBy: "cargo-deny list --format json",
  scope:
    "workspace Cargo dependency graph across target platforms and features, including development dependencies",
  licenses,
  unlicensed: report.unlicensed,
};
const output = new URL(
  "../src-tauri/licenses/RUST-WORKSPACE-DEPENDENCIES.json",
  import.meta.url,
);
await writeFile(output, `${JSON.stringify(inventory, null, 2)}\n`);
console.log(
  `Wrote Rust workspace dependency inventory across ${licenses.length} license groups; unlicensed entries: ${report.unlicensed.length}.`,
);
