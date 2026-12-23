import { useEffect, useState } from "react";
import { CircleArrowUp, Info } from "lucide-react";
import logo from "./mark.svg";
import { Row } from "./components";
import { getAbout, onUpdate, type About, type AboutAction } from "./ipc";
import { windows } from "./platform";

/** The version, this copy's update options and the live update state. */
export function useAbout(): About | undefined {
  const [about, set] = useState<About>();
  useEffect(() => {
    let live = true;
    // Listen first, so that a change during the first read isn't lost.
    const unlisten = onUpdate((update) => set((a) => a && { ...a, update }));
    void unlisten
      .then(getAbout)
      .then((a) => live && set(a))
      .catch(() => {});
    return () => {
      live = false;
      void unlisten.then((f) => f());
    };
  }, []);
  return about;
}

type Act = (action: AboutAction) => void;

export function UpdateRow({ about, act }: { about: About; act: Act }) {
  const { store, installs, version } = about;
  const { phase, version: next, percent, error } = about.update;
  const push = (label: string, action: AboutAction, main = false) => (
    <button
      className={main ? "push default" : "push"}
      onClick={() => act(action)}
    >
      {label}
    </button>
  );
  const busy = (label: string) => (
    <button className="push" disabled>
      {label}
    </button>
  );
  const check = windows ? "Check for updates" : "Check for Updates";
  const get = installs
    ? windows
      ? "Install update"
      : "Install Update"
    : windows
      ? "Download update"
      : "Download Update";
  const [desc, button] = store
    ? [
        "The Microsoft Store keeps Spellcraft up to date.",
        push("Open Microsoft Store", "store"),
      ]
    : {
        idle: [`You have version ${version}.`, push(check, "check")],
        checking: ["Checking for updates…", busy(check)],
        current: [
          `Version ${version} is the latest version.`,
          push(check, "check"),
        ],
        available: [
          <>
            Version {next} is available. You have {version}.{" "}
            <button className="link" onClick={() => act("update_notes")}>
              See what’s new
            </button>
          </>,
          push(get, "install", true),
        ],
        installing: [
          `Downloading version ${next}…${percent === null ? "" : ` ${percent}%`}`,
          busy(get),
        ],
        ready: [
          `Version ${next} is installed. Restart Spellcraft to use it.`,
          push(windows ? "Restart now" : "Restart Now", "restart", true),
        ],
        failed: [
          <>
            <span className="danger">{error}</span>
            {next && (
              <>
                {" "}
                <button className="link" onClick={() => act("update_notes")}>
                  Open the download page
                </button>
              </>
            )}
          </>,
          next
            ? push(windows ? "Try again" : "Try Again", "install")
            : push(check, "check"),
        ],
      }[phase];
  return (
    <Row
      icon={CircleArrowUp}
      title={windows ? "Software update" : "Software Update"}
      desc={<span role="status">{desc}</span>}
    >
      {button}
    </Row>
  );
}

export function AboutRow({ about, show }: { about: About; show: () => void }) {
  return (
    <Row
      icon={Info}
      title="About Spellcraft"
      desc={`Version ${about.version}. Release notes, privacy and support.`}
    >
      <button className="push" onClick={show}>
        {windows ? "About" : "About…"}
      </button>
    </Row>
  );
}

const links: [AboutAction, string, string][] = [
  ["website", "Website", "Website"],
  ["notes", "Release Notes", "Release notes"],
  ["privacy", "Privacy", "Privacy"],
  ["support", "Support", "Support"],
];

export function AboutPage({ about, act }: { about: About; act: Act }) {
  const [copied, setCopied] = useState(false);
  return (
    <section className="about" aria-labelledby="about-title">
      <img src={logo} alt="" draggable={false} />
      <h1 id="about-title">Spellcraft</h1>
      <p>
        Version {about.version}
        <br />
        {about.system}
      </p>
      <div className="group">
        <UpdateRow about={about} act={act} />
      </div>
      <nav aria-label="Spellcraft links">
        {links.map(([action, mac, win]) => (
          <button className="link" key={action} onClick={() => act(action)}>
            {windows ? win : mac}
          </button>
        ))}
      </nav>
      <button
        className="push"
        onClick={() => {
          act("copy");
          setCopied(true);
        }}
        onBlur={() => setCopied(false)}
      >
        {copied
          ? "Copied"
          : windows
            ? "Copy version info"
            : "Copy Version Info"}
      </button>
      <p className="copyright">© 2026 Sagar Awale</p>
    </section>
  );
}
