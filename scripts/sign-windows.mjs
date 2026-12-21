// Tauri calls this on the Mac for the app, NSIS plugins, uninstaller and setup.
// The non-exportable signing key stays in the Windows user's certificate store.
import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { copyFileSync, existsSync, unlinkSync } from "node:fs";
import { basename, extname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const envFile = fileURLToPath(new URL("../.env.local", import.meta.url));
if (existsSync(envFile)) process.loadEnvFile(envFile);
const {
  WINDOWS_USER: user,
  WINDOWS_IP: host,
  WINDOWS_SIGN_THUMBPRINT: thumbprint,
  WINDOWS_SDK_VERSION: sdk,
} = process.env;
if (
  !/^[\w.-]+$/.test(user || "") ||
  !/^[\d.]+$/.test(host || "") ||
  !/^[A-Fa-f0-9]{40}$/.test(thumbprint || "") ||
  !/^\d+(\.\d+){3}$/.test(sdk || "")
)
  throw new Error(
    "Missing or invalid Windows signing configuration. See docs/windows.md.",
  );

const file = resolve(process.argv[2]);
const peer = user + "@" + host;
const remote =
  "spellcraft-" + randomUUID() + (extname(file) === ".dll" ? ".dll" : ".exe");
const options = [
  "-o",
  "BatchMode=yes",
  "-o",
  "StrictHostKeyChecking=yes",
  "-o",
  "ConnectTimeout=10",
];
const run = (cmd, args) => execFileSync(cmd, args, { stdio: "inherit" });
const ssh = (command) => run("ssh", [...options, peer, command]);
const scp = (from, to) => run("scp", ["-qC", ...options, from, to]);
const tool =
  '"C:/Program Files (x86)/Windows Kits/10/bin/' + sdk + '/x64/signtool.exe"';
const signed = file + ".signed-" + randomUUID();
try {
  scp(file, peer + ":" + remote);
  // Preserve the Microsoft signature on the WebView2 loader.
  if (basename(file).toLowerCase() !== "webview2loader.dll") {
    ssh(tool + " sign /fd SHA256 /sha1 " + thumbprint + " " + remote);
  }
  ssh(tool + " verify /pa /q " + remote);
  scp(peer + ":" + remote, signed);
  copyFileSync(signed, file);
} finally {
  if (existsSync(signed)) unlinkSync(signed);
  ssh("del /q " + remote);
}
