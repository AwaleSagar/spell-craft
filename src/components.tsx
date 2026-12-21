import { type ReactNode } from "react";
import { type LucideIcon } from "lucide-react";
import logo from "./mark.svg";
import { nativeSwitch, windows } from "./platform";

export function Wordmark() {
  return (
    <span className="wordmark">
      <img src={logo} alt="" draggable={false} />
      Spellcraft
    </span>
  );
}

export function Row({
  icon: Icon,
  title,
  desc,
  children,
}: {
  icon?: LucideIcon;
  title: string;
  desc: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="row">
      {windows && Icon && <Icon className="row-icon" size={18} aria-hidden />}
      <div className="label">
        <strong>{title}</strong>
        <p>{desc}</p>
      </div>
      {children}
    </section>
  );
}
export function Toggle({
  checked,
  label,
  toggle,
}: {
  checked: boolean;
  label: string;
  toggle: () => void;
}) {
  if (nativeSwitch) {
    return (
      <input
        type="checkbox"
        role="switch"
        aria-label={label}
        ref={(node) => {
          node?.setAttribute("switch", "");
        }}
        checked={checked}
        onChange={toggle}
      />
    );
  }
  return (
    <>
      {windows && (
        <span aria-hidden className="switch-label">
          {checked ? "On" : "Off"}
        </span>
      )}
      <button
        role="switch"
        aria-checked={checked}
        aria-label={label}
        onClick={toggle}
      >
        <i />
      </button>
    </>
  );
}
