// Release signing stays on the maintainer's Mac and Windows signing PC.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const read = (file) => readFileSync(file, "utf8");
const json = (file) => JSON.parse(read(file));
const version = json("package.json").version;
assert.match(version, /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/);
const tag = `v${version}`;
const dir = join("release", tag);
const dmg = `Spellcraft_${version}_arm64.dmg`;
const exe = `Spellcraft_${version}_x64-setup.exe`;
// What Check for Updates reads (see FEED in src-tauri/src/updates.rs) and installs.
const feed = "latest.json";
const update = `Spellcraft_${version}_arm64.app.tar.gz`;
const assets = [dmg, exe, "SHA256SUMS", update, feed];
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const run = (cmd, ...args) =>
  execFileSync(cmd, args, { encoding: "utf8" }).trim();

function releaseNotes() {
  const lock = json("package-lock.json");
  for (const value of [
    lock.version,
    lock.packages[""].version,
    json("src-tauri/tauri.conf.json").version,
  ]) {
    assert.equal(value, version, "Check npm and Tauri versions");
  }
  for (const crate of ["core", "src-tauri"]) {
    const manifest = read(`${crate}/Cargo.toml`);
    assert.equal(
      manifest.match(/^version = "([^"]+)"/m)?.[1],
      version,
      `Check ${crate}/Cargo.toml`,
    );
  }

  const [, pending, current, ...older] = read("CHANGELOG.md").split(/^## /m);
  assert.equal(
    pending?.split("\n")[0],
    "[Unreleased]",
    "Expected Unreleased first",
  );
  const [heading, ...body] = (current ?? "").split("\n");
  const [label, date, ...extra] = heading.split(" - ");
  assert.equal(extra.length, 0, "Use ## [X.Y.Z] - YYYY-MM-DD");
  assert.equal(
    label,
    `[${version}]`,
    "Latest changelog entry must match package.json",
  );
  assert.match(date ?? "", /^\d{4}-\d{2}-\d{2}$/);
  assert.equal(new Date(date).toISOString().slice(0, 10), date);
  assert(!older.some((entry) => entry.startsWith(label)), "Duplicate version");
  const notes = body.join("\n").trim();
  assert.match(notes, /^- \S/m, "Add release notes to CHANGELOG.md");
  return `${notes}

### Downloads

- macOS (Apple silicon) — \`${dmg}\`
- Windows (x64) — \`${exe}\`

Compare the SHA-256 of your download with \`SHA256SUMS\` before opening it. Use \`shasum -a 256\` on macOS or \`Get-FileHash -Algorithm SHA256\` in PowerShell followed by the file name.
`;
}

function cleanCommit() {
  assert.equal(run("git", "status", "--porcelain"), "", "Use a clean checkout");
  return run("git", "rev-parse", "HEAD");
}

function checksums() {
  return [dmg, exe]
    .map((name) => {
      const bytes = readFileSync(join(dir, name));
      assert(bytes.length > 0, `Empty asset: ${name}`);
      return `${sha256(bytes)}  ${name}\n`;
    })
    .join("");
}

// Public Mac downloads need a Developer ID signature and Apple's notarization.
function checkMacInstaller(file) {
  run("codesign", "--verify", "--strict", file);
  run("xcrun", "stapler", "validate", file);
  run(
    "spctl",
    "--assess",
    "--type",
    "open",
    "--context",
    "context:primary-signature",
    file,
  );
}

// A minisign key or signature is base64 text whose second line holds the key's ID.
function keyId(encoded) {
  const line = Buffer.from(encoded, "base64").toString().split("\n")[1] ?? "";
  const id = Buffer.from(line, "base64").subarray(2, 10).toString("hex");
  assert.equal(id.length, 16, "Not an update key or signature");
  return id;
}

function updateFeed(signature) {
  assert.equal(
    keyId(signature),
    keyId(json("src-tauri/tauri.conf.json").plugins.updater.pubkey),
    "The update was signed with a different key from the one in the app",
  );
  const url = `https://github.com/AwaleSagar/spell-craft/releases/download/${tag}/${update}`;
  const platforms = { "darwin-aarch64": { signature, url } };
  return JSON.stringify({ version, platforms }, null, 2) + "\n";
}

function prepare(notes) {
  assert.match(
    process.env.APPLE_SIGNING_IDENTITY ?? "",
    /^Developer ID Application: /,
    "Set APPLE_SIGNING_IDENTITY to your Developer ID Application certificate",
  );
  const commit = cleanCommit();
  assert.equal(run("uname", "-m"), "arm64", "Use an Apple silicon Mac");
  for (const script of ["package", "package:windows"]) {
    execFileSync("npm", ["run", script], { stdio: "inherit" });
  }
  assert.equal(cleanCommit(), commit, "Checkout changed during build");
  const target = "src-tauri/target";
  mkdirSync(dir, { recursive: true });
  copyFileSync(
    `${target}/release/bundle/dmg/Spellcraft-arm64.dmg`,
    join(dir, dmg),
  );
  copyFileSync(
    `${target}/x86_64-pc-windows-gnu/release/bundle/nsis/${exe}`,
    join(dir, exe),
  );
  checkMacInstaller(join(dir, dmg));
  const archive = `${target}/release/bundle/macos/Spellcraft.app.tar.gz`;
  copyFileSync(archive, join(dir, update));
  writeFileSync(join(dir, feed), updateFeed(read(`${archive}.sig`).trim()));
  writeFileSync(join(dir, "SHA256SUMS"), checksums());
  writeFileSync(join(dir, "notes.md"), notes);
  writeFileSync(join(dir, "commit.txt"), commit + "\n");
  console.log(`Prepared ${dir} at ${commit}`);
}

function checkStaging(notes) {
  const commit = read(join(dir, "commit.txt")).trim();
  assert.match(commit, /^[0-9a-f]{40}$/);
  assert.equal(read(join(dir, "notes.md")), notes);
  assert.equal(
    read(join(dir, "SHA256SUMS")),
    checksums(),
    "Installer checksum mismatch",
  );
  checkMacInstaller(join(dir, dmg));
  const { signature } = json(join(dir, feed)).platforms["darwin-aarch64"];
  assert.equal(read(join(dir, feed)), updateFeed(signature));
  return commit;
}

const gh = (...args) => run("gh", ...args);

function createDraft(commit) {
  assert.equal(cleanCommit(), commit, "Rebuild for this commit");
  const result = gh(
    "run",
    "list",
    "--workflow=ci.yml",
    "--event=push",
    "--branch=main",
    `--commit=${commit}`,
    "--limit=1",
    "--json=conclusion",
    "--jq=.[0].conclusion",
  );
  assert.equal(
    result,
    "success",
    "Expected successful CI on main for this commit",
  );
  assert.equal(
    run("git", "ls-remote", "--tags", "origin", `refs/tags/${tag}`),
    "",
    "Tag exists",
  );
  const releases = gh(
    "api",
    "--paginate",
    "repos/{owner}/{repo}/releases",
    "--jq=.[].tag_name",
  );
  assert(
    !releases.split("\n").includes(tag),
    "A draft or release already exists",
  );
  console.log(
    gh(
      "release",
      "create",
      tag,
      "--draft",
      `--target=${commit}`,
      `--title=Spellcraft ${version}`,
      `--notes-file=${join(dir, "notes.md")}`,
      ...assets.map((name) => join(dir, name)),
    ),
  );
}

function verifyDraft(commit, notes) {
  const url = gh("release", "view", tag, "--json=apiUrl", "--jq=.apiUrl");
  const remote = JSON.parse(gh("api", url));
  assert(remote.draft);
  assert(!remote.prerelease);
  assert.equal(remote.tag_name, tag);
  assert.equal(remote.target_commitish, commit);
  assert.equal(remote.body.trim(), notes.trim());
  assert.equal(remote.assets.length, assets.length);
  for (const name of assets) {
    const asset = remote.assets.find((item) => item.name === name);
    assert.equal(asset?.state, "uploaded", name);
    assert.equal(
      asset.digest,
      "sha256:" + sha256(readFileSync(join(dir, name))),
      name,
    );
  }
  console.log(
    `Verified draft ${tag} at ${commit} and all ${assets.length} uploaded assets.`,
  );
}

const notes = releaseNotes();
switch (process.argv[2]) {
  case "check":
    process.stdout.write(notes);
    break;
  case "prepare":
    prepare(notes);
    break;
  case "draft":
  case "verify": {
    const commit = checkStaging(notes);
    if (process.argv[2] === "draft") createDraft(commit);
    verifyDraft(commit, notes);
    break;
  }
  default:
    throw new Error("Expected check, prepare, draft or verify");
}
