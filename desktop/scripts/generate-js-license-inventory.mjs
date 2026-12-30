import { execFileSync } from "node:child_process";
import { writeFile } from "node:fs/promises";

const desktopRoot = new URL("../", import.meta.url);
const report = JSON.parse(
  execFileSync("pnpm", ["licenses", "list", "--json", "--long", "--prod"], {
    cwd: desktopRoot,
    encoding: "utf8",
  }),
);
const packages = Object.entries(report)
  .flatMap(([groupLicense, entries]) =>
    entries.map((entry) => ({
      name: entry.name,
      versions: entry.versions,
      license: entry.license ?? groupLicense,
      author: entry.author ?? null,
      homepage: entry.homepage ?? null,
    })),
  )
  .sort(
    (left, right) =>
      left.name.localeCompare(right.name) ||
      left.versions.join(",").localeCompare(right.versions.join(",")),
  );

const inventory = {
  generatedBy: "pnpm licenses list --json --long --prod",
  scope:
    "desktop/package.json dependencies and optionalDependencies (production); excludes devDependencies",
  packages,
};
const output = new URL(
  "../src-tauri/licenses/JAVASCRIPT-PRODUCTION-DEPENDENCIES.json",
  import.meta.url,
);
await writeFile(output, `${JSON.stringify(inventory, null, 2)}\n`);
console.log(
  `Wrote production JavaScript dependency inventory for ${packages.length} package entries.`,
);
