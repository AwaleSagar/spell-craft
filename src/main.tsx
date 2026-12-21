import { createRoot } from "react-dom/client";
import { accentColors } from "./ipc";
import { windows } from "./platform";
import { Popup } from "./popup";
import { Preferences } from "./preferences";
import "./style.css";
import "./windows.css";

if (windows) {
  const root = document.documentElement;
  root.classList.add("windows");
  // WebView2 doesn't consistently expose the user's Fluent accent shades.
  const refreshAccent = async () => {
    try {
      const colors = await accentColors();
      if (colors) {
        root.style.setProperty("--accent-light", colors[0]);
        root.style.setProperty("--accent-dark", colors[1]);
      }
    } catch {
      // Keep the Fluent defaults outside the desktop runtime.
    }
  };
  void refreshAccent();
  window.addEventListener("focus", refreshAccent);
}
const popup = new URLSearchParams(location.search).has("popup");
createRoot(document.getElementById("root")!).render(
  popup ? <Popup /> : <Preferences />,
);
