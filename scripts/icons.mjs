// Run with npm run icons. Keep the macOS menu template tile-free and monochrome.
import { execFileSync } from "node:child_process";
import {
  copyFileSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { fileURLToPath } from "node:url";
import { tmpdir } from "node:os";
import { join } from "node:path";

const cli = fileURLToPath(import.meta.resolve("@tauri-apps/cli/tauri.js"));
const source = "src/mark.svg";
const output = "src-tauri/icons";
const temp = mkdtempSync(join(tmpdir(), "spellcraft-icons-"));
const render = (file, ...args) =>
  execFileSync(process.execPath, [cli, "icon", file, "-o", temp, ...args]);

try {
  const glyph = readFileSync(source, "utf8").match(
    /<g id="glyph">[\s\S]*?<\/g>/,
  )?.[0];
  if (!glyph) throw new Error("Missing tray glyph in " + source);
  const tray = join(temp, "tray.svg");
  writeFileSync(
    tray,
    `<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="17 18 92 92">
    ${glyph.replace(/fill="[^"]+"/g, 'fill="black"')}
  </svg>`,
  );
  render(source);
  render(tray, "-p", "44");
  for (const file of ["icon.icns", "icon.ico", "icon.png", "32x32.png"]) {
    copyFileSync(join(temp, file), join(output, file));
  }
  copyFileSync(join(temp, "44x44.png"), join(output, "tray.png"));
} finally {
  rmSync(temp, { recursive: true, force: true });
}
