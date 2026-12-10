// Dev-only: copies the xterm.js files nook serves from vendor-src/node_modules into ui/vendor/.
// Run after changing versions in vendor-src/package.json:  cd vendor-src && npm install --ignore-scripts && node ../scripts/sync-vendor.mjs
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const mods = join(root, "vendor-src", "node_modules", "@xterm");
const out = join(root, "ui", "vendor");
mkdirSync(out, { recursive: true });

const files = [
  ["xterm/lib/xterm.mjs", "xterm.mjs"],
  ["xterm/css/xterm.css", "xterm.css"],
  ["addon-fit/lib/addon-fit.mjs", "addon-fit.mjs"],
  ["addon-webgl/lib/addon-webgl.mjs", "addon-webgl.mjs"],
  ["addon-unicode11/lib/addon-unicode11.mjs", "addon-unicode11.mjs"],
  ["addon-web-links/lib/addon-web-links.mjs", "addon-web-links.mjs"],
  ["addon-search/lib/addon-search.mjs", "addon-search.mjs"],
];
const versions = [];
for (const [src, dst] of files) {
  copyFileSync(join(mods, src), join(out, dst));
  const pkg = JSON.parse(readFileSync(join(mods, src.split("/")[0], "package.json"), "utf8"));
  versions.push(`${pkg.name} ${pkg.version} (${pkg.license}) -> ${dst}`);
}
// The addons come from the same repository and carry the same MIT notice.
copyFileSync(join(mods, "xterm", "LICENSE"), join(out, "LICENSE-xterm.txt"));
writeFileSync(join(out, "VERSIONS.txt"), versions.join("\n") + "\n");
console.log(versions.join("\n"));
