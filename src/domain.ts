// Display names and lists for the domain types generated from Rust.
// `Record<Profile, …>` makes a new destination or mode a compile error here
// until it has a label.
import type { Mode } from "./bindings/Mode";
import type { Profile } from "./bindings/Profile";

export const profileNames: Record<Profile, string> = {
  general: "General",
  chat: "Chat assistant",
  coding: "Coding agent",
  image: "Image generator",
  human: "Person",
};
export const modeNames: Record<Mode, string> = {
  polish: "Polish",
  clarify: "Clarify",
  spec: "Spec",
  shorten: "Shorten",
};
export const isProfile = (p: unknown): p is Profile =>
  typeof p === "string" && Object.hasOwn(profileNames, p);
export const isMode = (m: unknown): m is Mode =>
  typeof m === "string" && Object.hasOwn(modeNames, m);
export const modeList = Object.keys(modeNames) as Mode[];
export const models: Record<string, string> = {
  "deepseek/deepseek-v4.1-flash-1214": "DeepSeek V4.1 Flash",
  "mistralai/mistral-5-flash": "Mistral 5 Flash",
  "xiaomi/mimo-v2.6-flash": "MiMo V2.6 Flash",
  "mistralai/mistral-5-nano": "Mistral 5 Nano",
  "z-ai/glm-5.3-flash": "GLM-5.3 Flash",
};
