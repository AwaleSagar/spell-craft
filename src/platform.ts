// The one place the UI decides which platform it is on. Platform conventions
// (copy, shortcuts, styling) branch on this value.
export const windows = navigator.platform.startsWith("Win");
export const nativeSwitch =
  !windows && "switch" in document.createElement("input");
