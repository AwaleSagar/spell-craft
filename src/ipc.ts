// Every call from the webview into the Rust side goes through this module.
// The types come from src/bindings/, generated from the Rust types
// (`UPDATE_BINDINGS=1 cargo test --manifest-path src-tauri/Cargo.toml`).
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Clarification } from "./bindings/Clarification";
import type { Credits } from "./bindings/Credits";
import type { Gap } from "./bindings/Gap";
import type { Mode } from "./bindings/Mode";
import type { Profile } from "./bindings/Profile";
import type { Settings } from "./bindings/Settings";
import type { StreamPhase } from "./bindings/StreamPhase";
import type { View } from "./bindings/View";
import type { Violation } from "./bindings/Violation";
import { isMode, isProfile } from "./domain";

export type {
  Clarification,
  Credits,
  Gap,
  Mode,
  Profile,
  Settings,
  StreamPhase,
  View,
  Violation,
};

/** Changes the Settings window can make (`PreferenceChange` in commands.rs). */
export type SettingAction =
  | "access"
  | "keys"
  | "key"
  | "remove"
  | "model"
  | "shortcut"
  | "replace_shortcut"
  | "login"
  | "floating"
  | "finish"
  | "gaps"
  | "credits"
  | "spellbook"
  | "forget"
  | `note.${Exclude<Profile, "general">}`;

/** What the popup can ask for (`Action` in session.rs). */
export type PopupAction =
  | "dismiss"
  | "settings"
  | "check"
  | "send"
  | "retry"
  | "repair"
  | "mode"
  | "profile"
  | "clarify"
  | "clarify_batch"
  | "unclarify"
  | "copy"
  | "replace"
  | "swap";

const isStreamPhase = (v: unknown): v is StreamPhase =>
  v === "idle" || v === "thinking" || v === "writing" || v === "gaps";

// A popup view arrives as an event payload. Fill anything missing so a
// malformed or partial payload cannot break rendering.
const decodeView = (v: Partial<View>): View => ({
  id: v.id ?? 0,
  revision: v.revision ?? 0,
  phase: v.phase ?? "",
  text: v.text ?? "",
  error: v.error ?? "",
  replace: v.replace ?? false,
  lost: v.lost ?? false,
  manual: v.manual ?? false,
  direct: v.direct ?? false,
  original: v.original ?? "",
  profile: isProfile(v.profile) ? v.profile : "general",
  mode: isMode(v.mode) ? v.mode : "clarify",
  gaps: Array.isArray(v.gaps) ? v.gaps : [],
  clarifications: Array.isArray(v.clarifications) ? v.clarifications : [],
  app: v.app ?? "",
  warnings: Array.isArray(v.warnings) ? v.warnings : [],
  masked_secrets: typeof v.masked_secrets === "number" ? v.masked_secrets : 0,
  stream_phase: isStreamPhase(v.stream_phase) ? v.stream_phase : "idle",
});

export const getSettings = () => invoke<Settings>("settings");
export const configure = (action: SettingAction, value = "") =>
  invoke<Settings>("configure", { action, value });
export const getCredits = () => invoke<Credits>("credits");
export const getStatus = () => invoke<View>("status").then(decodeView);
export const act = (id: number | undefined, action: PopupAction, value = "") =>
  invoke<void>("act", { action, id, value });
export const newPrompt = () => invoke<void>("manual");
export const accentColors = () =>
  invoke<[string, string] | null>("accent_colors");

/** The popup's view changed. */
export const onRewrite = (handler: (v: View) => void): Promise<UnlistenFn> =>
  listen<View>("rewrite", (e) => handler(decodeView(e.payload)));
/** The Settings window was shown again. */
export const onRefresh = (handler: () => void): Promise<UnlistenFn> =>
  listen("refresh", handler);
