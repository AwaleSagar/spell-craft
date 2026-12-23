import { test, expect } from "@playwright/test";
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    // Keep the default suite on Mac conventions on every Playwright host.
    const windows = location.search.includes("windows");
    Object.defineProperty(navigator, "platform", {
      value: windows ? "Win32" : "MacIntel",
    });
    const w = window as any;
    const state: any = {
      model: "deepseek/deepseek-v4.1-flash-1214",
      shortcut: windows ? "Control+Shift+E" : "Command+Shift+E",
      registered: true,
      replace_shortcut: windows ? "Control+Shift+U" : "Command+Shift+U",
      replace_registered: true,
      access: false,
      access_some: false,
      access_scoped: false,
      connected: false,
      onboarded: false,
      floating: false,
      login: false,
      gaps: true,
      credits: false,
      data_policy: "no_collection",
      update_checks: true,
      today: 20810,
      projects: [],
      active_project: "",
      spellbook: "",
      notes: {},
      modes: {},
      overrides: {
        "com.todesktop.cursor": { profile: "coding", app: "Cursor" },
        "com.tinyspeck.slackmacgap": { profile: "human", app: "Slack" },
      },
    };
    let nextProject = 1;
    w.commands = [];
    w.configs = [];
    w.creditCalls = 0;
    w.creditResult = { remaining: 17.5, scope: "account" };
    w.actError = "";
    w.__TAURI_INTERNALS__ = {
      transformCallback: (fn: Function) => fn,
      invoke: async (cmd: string, args: any = {}) => {
        if (cmd === "plugin:event|listen") {
          // Several components listen to "refresh"; call every handler.
          const handlers = ((w.listeners ??= {})[args.event] ??= []);
          handlers.push(args.handler);
          w[args.event] = (e: any) => handlers.forEach((h: Function) => h(e));
          return 1;
        }
        if (cmd === "credits") {
          w.creditCalls++;
          if (w.creditResult instanceof Error) throw w.creditResult.message;
          return w.creditResult;
        }
        if (cmd === "settings") return { ...state };
        if (cmd === "about")
          return {
            version: "0.3.0",
            system: windows ? "Windows 11 (x86_64)" : "macOS 27.3 (aarch64)",
            store: false,
            installs: !windows,
            update: { phase: "idle", version: "", percent: null, error: "" },
            ...w.about_info,
          };
        if (cmd === "about_action") {
          (w.aboutActions ??= []).push(args.action);
          return;
        }
        if (cmd === "configure") {
          const { action, value } = args;
          w.configs.push({ action, value });
          const note = /^note\.(chat|coding|image|human)$/.exec(action);
          if ((action === "spellbook" || note) && [...value].length > 600)
            throw "Keep notes under 600 characters.";
          if (note) {
            state.notes = { ...state.notes, [note[1]]: value };
            if (!value) delete state.notes[note[1]];
          } else if (action === "forget") {
            state.overrides = { ...state.overrides };
            delete state.overrides[value];
          } else if (action === "data_policy") {
            if (!["no_collection", "zero_retention", "any"].includes(value))
              throw "Invalid privacy setting.";
            state.data_policy = value;
          } else if (action === "project.add") {
            const name = value.trim();
            if (!name || [...name].length > 40)
              throw "Project name must be 1 to 40 characters.";
            if (state.projects.length >= 20)
              throw "You can save up to 20 projects.";
            if (
              state.projects.some(
                (p: any) => p.name.toLowerCase() === name.toLowerCase(),
              )
            )
              throw "A project with that name already exists.";
            state.projects = [
              ...state.projects,
              {
                id: `p${nextProject++}`,
                name,
                notes: "",
                reviewed: state.today,
              },
            ];
          } else if (action === "project.save") {
            const next = JSON.parse(value);
            const name = String(next.name ?? "").trim();
            const notes = String(next.notes ?? "");
            if (!name || [...name].length > 40)
              throw "Project name must be 1 to 40 characters.";
            if ([...notes].length > 600)
              throw "Keep notes under 600 characters.";
            if (
              state.projects.some(
                (p: any) =>
                  p.id !== next.id &&
                  p.name.toLowerCase() === name.toLowerCase(),
              )
            )
              throw "A project with that name already exists.";
            state.projects = state.projects.map((p: any) =>
              p.id === next.id
                ? { ...p, name, notes, reviewed: state.today }
                : p,
            );
          } else if (action === "project.reviewed") {
            state.projects = state.projects.map((p: any) =>
              p.id === value ? { ...p, reviewed: state.today } : p,
            );
          } else if (action === "project.remove") {
            state.projects = state.projects.filter((p: any) => p.id !== value);
            if (state.active_project === value) state.active_project = "";
          } else if (action === "project.use") {
            if (value && !state.projects.some((p: any) => p.id === value))
              throw "Unknown project.";
            state.active_project = value;
          } else if (action === "finish") state.onboarded = true;
          else if (action === "key") state.connected = true;
          else if (action === "access") state.access = true;
          else
            state[action] =
              value === "true" ? true : value === "false" ? false : value;
          return { ...state };
        }
        if (cmd === "status")
          return {
            id: 1,
            revision: 0,
            phase: "input",
            manual: true,
            warnings: [],
            masked_secrets: 0,
            stream_phase: "idle",
            change: "full",
            assumptions: [],
            rejected: [],
            projects: [],
            project: "",
          };
        if (cmd === "act") {
          w.commands.push(args);
          if (w.actError && args.action !== "check") throw w.actError;
        }
      },
    };
  });
});
test("access on macOS 27.3 asks for every app, not a list", async ({
  page,
}, info) => {
  await page.goto("/");
  const show = (change: object) =>
    page.evaluate((change) => {
      const w = window as any;
      const invoke = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = async (cmd: string, args: any) => {
        const out = await invoke(cmd, args);
        return cmd === "settings" ? { ...out, ...change } : out;
      };
      w.refresh({ payload: null });
    }, change);
  await show({ access_scoped: true });
  await expect(page.getByText("not Choose Apps")).toBeVisible();
  await page.screenshot({ path: info.outputPath("scoped.png") });
  await show({ access_scoped: true, access_some: true });
  await expect(page.getByText("On for chosen apps only")).toBeVisible();
  await expect(page.getByText("Allowed", { exact: true })).toHaveCount(0);
  await page.getByText("Grant access").click();
  expect(await page.evaluate(() => (window as any).configs)).toEqual([
    { action: "access", value: "" },
  ]);
});
test("onboarding, shortcut, key status and settings", async ({
  page,
}, info) => {
  await page.goto("/");
  await expect(page.getByText("OpenRouter API key")).toBeVisible();
  await page.evaluate(() => document.fonts.ready);
  await page.screenshot({ path: info.outputPath("welcome.png") });
  await page.getByText("Add API key").click();
  await expect(page.getByText("use it in all your apps")).toBeVisible();
  await page.getByText("Grant access").click();
  await expect(page.getByText("Allowed", { exact: true })).toBeVisible();
  await page.getByLabel("Change keyboard shortcut").click();
  await page.keyboard.press("Alt+Shift+H");
  await expect(page.locator("kbd").last()).toHaveText("H");
  await page.getByText("Finish setup").click();
  await expect(page.getByLabel("AI model")).toHaveValue(
    "deepseek/deepseek-v4.1-flash-1214",
  );
  await page.getByLabel("AI model").selectOption("mistralai/mistral-5-flash");
  await expect(page.getByLabel("AI model")).toHaveValue(
    "mistralai/mistral-5-flash",
  );
  await page.getByRole("switch", { name: /Floating/ }).click();
  await expect(page.getByRole("switch", { name: /Floating/ })).toBeChecked();
  await page.screenshot({ path: info.outputPath("settings.png") });
  await expect(
    page.getByRole("button", { name: "New Prompt" }),
  ).toBeInViewport();
});
test("the instant replace shortcut has its own setting and indicator", async ({
  page,
}, info) => {
  await page.goto("/");
  await page.getByRole("button", { name: /Finish|Continue/ }).click();
  const row = page.locator(".row", { hasText: "Replace Instantly" });
  await expect(row.locator("kbd")).toHaveText(["⌘", "⇧", "U"]);
  await row.scrollIntoViewIfNeeded();
  await page.screenshot({ path: info.outputPath("replace-setting.png") });
  await page.getByLabel("Change instant replace shortcut").click();
  await page.keyboard.press("Alt+Shift+J");
  await expect(row.locator("kbd")).toHaveText(["⌥", "⇧", "J"]);
  expect(await page.evaluate(() => (window as any).configs.at(-1))).toEqual({
    action: "replace_shortcut",
    value: "Alt+Shift+J",
  });
  // The other shortcut is untouched.
  await expect(
    page.getByLabel("Change keyboard shortcut").locator("kbd"),
  ).toHaveText(["⌘", "⇧", "E"]);

  await page.setViewportSize({ width: 148, height: 40 });
  await page.goto("/?popup");
  const send = (view: object) =>
    page.evaluate((v) => (window as any).rewrite({ payload: v }), view);
  await send({ id: 2, revision: 1, phase: "streaming", direct: true });
  await expect(page.getByRole("status")).toHaveText("Rewriting…");
  await expect(page.getByRole("button")).toHaveCount(0);
  await page.screenshot({ path: info.outputPath("indicator.png") });
  // It could not replace: the ordinary popup takes over with the rewrite.
  await page.setViewportSize({ width: 438, height: 380 });
  await send({
    id: 2,
    revision: 2,
    phase: "ready",
    text: "Investigate the login bug.",
    lost: true,
    error: "Couldn’t replace the text in the app. Copy the rewrite instead.",
  });
  await expect(page.getByText("Investigate the login bug.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Copy" })).toBeVisible();
});
test("manual input, streaming, stale events, copy-only and dismiss", async ({
  page,
}, info) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.getByRole("button", { name: "Enhance" })).toBeDisabled();
  await page.locator("textarea").fill("fix login");
  await page.getByText("Enhance").click();
  expect(await page.evaluate(() => (window as any).commands[0])).toEqual({
    id: 1,
    action: "send",
    value: "fix login",
  });
  const send = (phase: string, id: number, lost = false) =>
    page.evaluate(
      ({ phase, id, lost }) =>
        (window as any).rewrite({
          payload: {
            phase,
            id,
            lost,
            replace: !lost,
            revision: lost ? 2 : 1,
            text: "Investigate why login is failing, fix the underlying issue, and verify that users can sign in again.",
          },
        }),
      { phase, id, lost },
    );
  await send("streaming", 1);
  await expect(page.getByText("Replace")).toHaveCount(0);
  await send("ready", 2);
  await send("error", 1);
  await expect(page.getByText("Replace")).toBeVisible();
  await page.screenshot({ path: info.outputPath("popup.png") });
  await send("ready", 2, true);
  // No safe target: Copy stays as it was (the default button), and Replace is
  // offered too, to keep editing the rewrite in the popup.
  const replaceButton = page.getByRole("button", { name: "Replace" });
  const copyButton = page.getByRole("button", { name: "Copy" });
  await expect(replaceButton).toBeVisible();
  await expect(copyButton).toHaveClass(/default/);
  await expect(replaceButton).not.toHaveClass(/default/);
  await expect(page.getByText("Retry")).toHaveCount(0);
  await copyButton.click();
  await expect(page.getByText("Copied")).toBeVisible();
  await replaceButton.click();
  expect(
    await page.evaluate(() => (window as any).commands.at(-1)),
  ).toMatchObject({ id: 2, action: "swap" });
  // The backend answers with a fresh manual prompt that carries the rewrite.
  await page.evaluate(() =>
    (window as any).rewrite({
      payload: {
        id: 3,
        revision: 1,
        phase: "input",
        manual: true,
        text: "Investigate why login is failing.",
      },
    }),
  );
  await expect(page.locator("textarea")).toHaveValue(
    "Investigate why login is failing.",
  );
  await expect(page.getByRole("button", { name: "Enhance" })).toBeEnabled();
  await page.keyboard.press("Escape");
  expect(
    await page.evaluate(() => (window as any).commands.at(-1).action),
  ).toEqual("dismiss");
});

test("retry, error recovery and replacement target the current request", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  const change = (phase: string, id: number) =>
    page.evaluate(
      ({ phase, id }) => {
        (window as any).rewrite({
          payload: {
            phase,
            id,
            revision: 1,
            text: "Verify the fix.",
            replace: true,
            error: "Check your settings.",
          },
        });
      },
      { phase, id },
    );
  await change("error", 2);
  await expect(page.getByText("Replace")).toHaveCount(0);
  await page.getByText("Open Settings").click();
  await page.getByText("Retry").click();
  await change("ready", 3);
  await page.getByText("Replace").click();
  expect(
    await page.evaluate(() =>
      (window as any).commands
        .filter((a: any) => a.action !== "check")
        .map((a: any) => [a.id, a.action]),
    ),
  ).toEqual([
    [2, "settings"],
    [2, "retry"],
    [3, "replace"],
  ]);
});

test("showing credits is a saved setting, off by default", async ({
  page,
}, info) => {
  await page.goto("/");
  await page.getByText("Add API key").click();
  await page.getByText("Finish setup").click();
  const value = page.getByLabel("Remaining credits", { exact: true });
  const eye = page.getByRole("button", { name: /credits/ });
  const calls = () => page.evaluate(() => (window as any).creditCalls);
  const saved = () =>
    page.evaluate(() =>
      (window as any).configs
        .filter((c: any) => c.action === "credits")
        .map((c: any) => c.value),
    );
  const reopen = () =>
    page.evaluate(() => (window as any).refresh({ payload: null }));

  // Off by default: the balance is neither shown nor fetched.
  await expect(value).toHaveText("••••••");
  await expect(eye).toHaveAccessibleName("Show credits");
  await expect(eye).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByText("$17.50")).toHaveCount(0);
  expect(await calls()).toBe(0);
  await expect(page.getByRole("button", { name: "New Prompt" })).toBeInViewport(
    {
      ratio: 1,
    },
  );
  await page.screenshot({ path: info.outputPath("credits-masked.png") });

  // The eye turns the setting on, saves it, and shows the balance.
  await eye.click();
  await expect(value).toHaveText("$17.50");
  await expect(eye).toHaveAccessibleName("Hide credits");
  await expect(eye).toHaveAttribute("aria-pressed", "true");
  await expect(
    page.getByText("Your OpenRouter account balance."),
  ).toBeVisible();
  expect(await saved()).toEqual(["true"]);
  await page.screenshot({ path: info.outputPath("credits-shown.png") });

  // Reopening Settings keeps it shown, with a fresh balance.
  await page.evaluate(() => {
    (window as any).creditResult = { remaining: 4.2, scope: "key" };
  });
  await reopen();
  await expect(value).toHaveText("$4.20");
  await expect(eye).toHaveAccessibleName("Hide credits");
  await expect(
    page.getByText("Left on this key’s spending limit."),
  ).toBeVisible();
  expect(await calls()).toBe(2);

  // If a lookup fails when Settings opens, the error shows, the balance is
  // masked, and the saved choice stays on.
  await page.evaluate(() => {
    (window as any).creditResult = new Error("Cannot reach OpenRouter.");
  });
  await reopen();
  await expect(page.getByRole("alert")).toContainText(
    "Cannot reach OpenRouter.",
  );
  await expect(value).toHaveText("••••••");
  await expect(eye).toHaveAccessibleName("Hide credits");
  expect(await saved()).toEqual(["true"]);

  // The eye turns it off again: saved, masked, and gone from the page.
  await page.evaluate(() => {
    (window as any).creditResult = { remaining: 17.5, scope: "account" };
  });
  await eye.click();
  await expect(value).toHaveText("••••••");
  await expect(eye).toHaveAccessibleName("Show credits");
  expect(await saved()).toEqual(["true", "false"]);
  expect(await page.content()).not.toContain("17.50");
  expect(await page.content()).not.toContain("4.20");

  // While off, reopening Settings fetches nothing.
  const before = await calls();
  await reopen();
  await expect(value).toHaveText("••••••");
  expect(await calls()).toBe(before);

  // A reveal that fails shows the error and turns the setting back off.
  await page.evaluate(() => {
    (window as any).creditResult = new Error("Cannot reach OpenRouter.");
  });
  await eye.click();
  await expect(page.getByRole("alert")).toContainText(
    "Cannot reach OpenRouter.",
  );
  await expect(value).toHaveText("••••••");
  await expect(eye).toHaveAccessibleName("Show credits");
  expect(await saved()).toEqual(["true", "false", "true", "false"]);
});

// Sends a popup view the way the backend's "rewrite" event does.
const emit = (page: any, view: Record<string, unknown>) =>
  page.evaluate(
    (payload: unknown) => (window as any).rewrite({ payload }),
    view,
  );
const acts = (page: any) =>
  page.evaluate(() =>
    (window as any).commands.filter((a: any) => a.action !== "check"),
  );
const ready = {
  id: 1,
  revision: 1,
  phase: "ready",
  replace: true,
  original: "fix login bug",
  text: "Fix the login bug and verify it.",
  profile: "coding",
  mode: "clarify",
  app: "Cursor",
  gaps: [],
  clarifications: [],
  warnings: [],
  masked_secrets: 0,
  stream_phase: "idle",
};

test("mode control and destination menu send act requests", async ({
  page,
}, info) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();

  // An older payload without the new fields falls back to General / Clarify.
  const destination = page.getByRole("button", { name: /^Destination/ });
  await expect(destination).toHaveText(/General/);
  const mode = (name: string) =>
    page.getByRole("group", { name: "Mode" }).getByRole("button", { name });
  await expect(mode("Clarify")).toHaveAttribute("aria-pressed", "true");

  // Clicking the current mode does nothing; another mode is sent.
  await page.locator("textarea").fill("add dark mode");
  await mode("Clarify").click();
  await mode("Spec").click();
  expect(await acts(page)).toEqual([{ id: 1, action: "mode", value: "spec" }]);
  await expect(page.locator("textarea")).toBeFocused();

  // The backend publishes the new mode and the captured app's destination.
  await emit(page, {
    id: 1,
    revision: 1,
    phase: "input",
    manual: true,
    mode: "spec",
    profile: "coding",
    app: "Cursor",
  });
  await expect(mode("Spec")).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("textarea")).toHaveValue("add dark mode");
  await expect(destination).toHaveAccessibleName(
    "Destination: Coding agent · Cursor",
  );
  await page.screenshot({ path: info.outputPath("popup-controls.png") });

  // ⌘2 picks Clarify.
  await page.keyboard.press("Meta+2");
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "mode",
    value: "clarify",
  });

  // The destination menu sends act("profile"); Escape closes only the menu.
  await destination.click();
  const menu = page.getByRole("menu", { name: "Destination" });
  await expect(menu).toBeVisible();
  await expect(
    menu.getByRole("menuitemradio", { name: "Coding agent" }),
  ).toHaveAttribute("aria-checked", "true");
  await page.screenshot({ path: info.outputPath("popup-destination.png") });
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  expect((await acts(page)).map((a: any) => a.action)).not.toContain("dismiss");
  await destination.click();
  await menu.getByRole("menuitemradio", { name: "Person" }).click();
  await expect(menu).toHaveCount(0);
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "profile",
    value: "human",
  });
});

test("a crowded popup keeps the rewrite, questions and answers apart", async ({
  page,
}, info) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  // The content that overlapped in the packaged app.
  await emit(page, {
    ...ready,
    profile: "general",
    app: "",
    original: "write something for the launch",
    text: "Write something for the launch of our new product. Draft a concise launch announcement with a headline, a short body that explains what the product is, who it is for, and why it matters, and a clear call to action. Keep the tone confident and suitable for an external launch audience, and make it easy to adapt across launch channels. Make sure a reader can tell what to do next.",
    gaps: [
      { label: "Product name", options: ["exact launch name", "working name"] },
      {
        label: "Target audience",
        options: ["new customers", "existing customers", "partners"],
      },
      {
        label: "Preferred channel or format",
        options: [
          "announcement post",
          "email",
          "social media",
          "press release",
        ],
      },
    ],
    clarifications: [{ label: "What is launching", answer: "new product" }],
  });
  await expect(page.getByRole("group", { name: "Product name" })).toBeVisible();
  await page.screenshot({ path: info.outputPath("popup-crowded.png") });
  const box = async (selector: string) =>
    (await page.locator(selector).boundingBox())!;
  const output = await box(".output");
  const extras = await box(".extras");
  const pills = await box(".pills");
  const gaps = await box(".gaps");
  const footer = await box("footer");
  // The rewrite, then one panel for answers and questions, then the buttons.
  expect(output.y + output.height).toBeLessThanOrEqual(extras.y + 0.5);
  expect(extras.y + extras.height).toBeLessThanOrEqual(footer.y + 0.5);
  // Inside the panel, applied answers come first and never touch the questions.
  expect(pills.y + pills.height).toBeLessThanOrEqual(gaps.y + 0.5);
  // The panel scrolls rather than squeezing its rows.
  const scrolls = await page
    .locator(".extras")
    .evaluate((el) => el.scrollHeight > el.clientHeight);
  expect(scrolls).toBe(true);
  // The rewrite keeps room for at least three lines.
  expect(output.height).toBeGreaterThanOrEqual(60);
  // Question rows never spill into each other: every chip stays inside its row,
  // and rows don't overlap. The questions area scrolls instead.
  const rows = await page.locator(".gap").evaluateAll((els) =>
    els.map((row) => {
      const r = row.getBoundingClientRect();
      const kids = [...row.children].map((c) => c.getBoundingClientRect());
      return {
        top: r.top,
        bottom: r.bottom,
        spill: kids.some(
          (k) => k.bottom > r.bottom + 0.5 || k.top < r.top - 0.5,
        ),
      };
    }),
  );
  expect(rows.length).toBe(3);
  for (const [i, row] of rows.entries()) {
    expect(row.spill, `row ${i} spills`).toBe(false);
    if (i > 0) expect(row.top).toBeGreaterThanOrEqual(rows[i - 1].bottom - 0.5);
  }
  // The last question can be scrolled into view and clicked.
  const last = page.getByRole("button", { name: "press release" });
  await last.scrollIntoViewIfNeeded();
  await expect(last).toBeInViewport();
});

test("single gap chip and Other… send clarifications immediately", async ({
  page,
}, info) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  await emit(page, {
    ...ready,
    gaps: [{ label: "Audience", options: ["developers", "customers"] }],
    clarifications: [{ label: "Channel", answer: "email" }],
  });
  const audience = page.getByRole("group", { name: "Audience" });
  await expect(audience).toBeVisible();
  await expect(
    page.getByRole("list", { name: "Applied answers" }).getByRole("listitem"),
  ).toContainText(["Channel: email"]);
  await page.screenshot({ path: info.outputPath("popup-gaps.png") });

  await audience.getByRole("button", { name: "customers" }).click();
  let last = (await acts(page)).at(-1);
  expect(last.action).toBe("clarify");
  expect(JSON.parse(last.value)).toEqual({
    label: "Audience",
    answer: "customers",
  });

  // Other… opens an inline field; Escape closes it without dismissing.
  await audience.getByRole("button", { name: /Other/ }).click();
  const other = page.getByLabel("Other answer for Audience", { exact: true });
  await expect(other).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(other).toHaveCount(0);
  expect((await acts(page)).map((a: any) => a.action)).not.toContain("dismiss");

  await audience.getByRole("button", { name: /Other/ }).click();
  await other.fill("  board members  ");
  await other.press("Enter");
  last = (await acts(page)).at(-1);
  expect(last.action).toBe("clarify");
  expect(JSON.parse(last.value)).toEqual({
    label: "Audience",
    answer: "board members",
  });
  await expect(other).toHaveCount(0);

  // Gaps only show on a finished rewrite.
  await emit(page, { ...ready, revision: 2, phase: "streaming", gaps: [] });
  await expect(audience).toHaveCount(0);
});

test("multi-gap staging batches clarifications and applied pills are removable", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  await emit(page, {
    ...ready,
    gaps: [
      { label: "Audience", options: ["developers", "customers"] },
      { label: "Output", options: ["bullet list", "email draft"] },
    ],
    clarifications: [{ label: "Channel", answer: "email" }],
  });

  const audience = page.getByRole("group", { name: "Audience" });
  const output = page.getByRole("group", { name: "Output" });
  const devs = audience.getByRole("button", { name: "developers" });
  const custs = audience.getByRole("button", { name: "customers" });
  const bullets = output.getByRole("button", { name: "bullet list" });

  // Clicking a chip in multi-gap mode stages it without sending an action.
  await devs.click();
  await expect(devs).toHaveAttribute("data-staged", "true");
  expect(await acts(page)).toEqual([]);
  await expect(page.getByRole("button", { name: "Apply 1" })).toBeVisible();

  // Clicking a sibling swaps the staged choice; clicking again unstages it.
  await custs.click();
  await expect(devs).not.toHaveAttribute("data-staged", "true");
  await expect(custs).toHaveAttribute("data-staged", "true");
  await custs.click();
  await expect(custs).not.toHaveAttribute("data-staged", "true");
  await expect(page.getByRole("button", { name: /^Apply/ })).toHaveCount(0);

  // Stage two answers and submit via Apply 2.
  await custs.click();
  await bullets.click();
  await expect(page.getByRole("button", { name: "Apply 2" })).toBeVisible();
  await page.getByRole("button", { name: "Apply 2" }).click();
  const batchAct = (await acts(page)).at(-1);
  expect(batchAct.action).toBe("clarify_batch");
  expect(JSON.parse(batchAct.value)).toEqual([
    { label: "Audience", answer: "customers" },
    { label: "Output", answer: "bullet list" },
  ]);

  // Removing an applied pill dispatches unclarify with the label.
  await page.getByRole("button", { name: "Remove Channel" }).click();
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "unclarify",
    value: "Channel",
  });
});

test("show changes renders a word diff and remembers the choice", async ({
  page,
}, info) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  await emit(page, ready);
  const toggle = page.getByRole("button", { name: "Show changes" });
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator(".output ins, .output del")).toHaveCount(0);

  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator(".output del")).toHaveText(["fix"]);
  await expect(page.locator(".output ins")).toHaveText([
    "Fix",
    "the ",
    " and verify it.",
  ]);
  await expect(page.locator(".output .hunk")).toHaveCount(3);
  expect(
    await page.evaluate(() => localStorage.getItem("spellcraft.diff")),
  ).toBe("true");
  await page.screenshot({ path: info.outputPath("popup-diff.png") });

  // The choice survives reopening the popup.
  await page.reload();
  await expect(page.locator("textarea")).toBeVisible();
  await emit(page, ready);
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator(".output ins")).toHaveCount(3);

  // Very long texts are shown plain.
  const long = Array.from({ length: 1600 }, (_, i) => "word" + i).join(" ");
  await emit(page, {
    ...ready,
    revision: 2,
    original: long,
    text: long + " end",
  });
  await expect(page.locator(".output")).toContainText("word1599 end");
  await expect(page.locator(".output ins, .output del")).toHaveCount(0);

  await emit(page, { ...ready, revision: 3 });
  await toggle.click();
  await expect(page.locator(".output ins, .output del")).toHaveCount(0);
  expect(
    await page.evaluate(() => localStorage.getItem("spellcraft.diff")),
  ).toBe("false");
});

test("interactive hunk diff review composes partial reverts and resets", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  await emit(page, ready);

  await page.getByRole("button", { name: "Show changes" }).click();
  const hunks = page.locator(".output .hunk");
  await expect(hunks).toHaveCount(3);

  // Revert the third hunk (" and verify it."): composed text drops that suffix.
  await hunks.nth(2).click();
  await expect(hunks.nth(2)).toHaveAttribute("data-reverted", "true");
  await expect(hunks.nth(2)).toHaveAttribute("aria-pressed", "false");
  await expect(page.getByText("1 reverted")).toBeVisible();

  await page.getByRole("button", { name: "Copy" }).click();
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "copy",
    value: "Fix the login bug",
  });

  await page.getByRole("button", { name: "Replace" }).click();
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "replace",
    value: "Fix the login bug",
  });

  // Reset clears reverted hunks so copy/replace send empty string.
  await page.getByRole("button", { name: "Reset" }).click();
  await expect(page.getByText("1 reverted")).toHaveCount(0);
  await expect(hunks.nth(2)).toHaveAttribute("aria-pressed", "true");
  await page.getByRole("button", { name: "Replace" }).click();
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "replace",
    value: "",
  });
});

test("losing selection preserves reviewed edits and many warnings leave actions reachable", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  await emit(page, ready);
  await page.getByRole("button", { name: "Show changes" }).click();
  await page.locator(".output .hunk").nth(2).click();
  await emit(page, {
    ...ready,
    revision: 2,
    lost: true,
    replace: false,
    warnings: Array.from({ length: 35 }, (_, i) => ({
      kind: "dropped_anchor" as const,
      anchor: String(i),
    })),
  });
  await expect(page.locator(".lost")).toBeVisible();
  await expect(page.getByRole("button", { name: "Copy" })).toBeInViewport();
  await page.getByRole("button", { name: "Copy" }).click();
  expect((await acts(page)).at(-1)?.value).toBe("Fix the login bug");
});

test("warning pills dispatch repair and masked secret pill renders", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  await emit(page, {
    ...ready,
    warnings: [
      { kind: "dropped_anchor", anchor: "auth.ts" },
      { kind: "not_shorter" },
    ],
    masked_secrets: 2,
  });

  await expect(page.getByText('Missing "auth.ts"')).toBeVisible();
  await expect(page.getByText("Not shorter")).toBeVisible();
  await expect(
    page.getByText("2 secrets masked · Copy restores placeholders"),
  ).toBeVisible();

  await page.getByRole("button", { name: "Fix" }).click();
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "repair",
    value: "",
  });
});

test("input lint is mode-aware, flags secrets, and offers Use Spec without stealing focus", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  const textarea = page.locator("textarea");
  await expect(textarea).toBeVisible();
  const modeHint = page.getByText(
    "Vague prompt — try Spec mode to draw out details.",
  );
  await expect(modeHint).toHaveCount(0);

  await textarea.fill("fix it");
  await expect(modeHint).toBeVisible();
  const useSpec = page.getByRole("button", { name: "Use Spec" });
  await expect(useSpec).toBeVisible();

  // Clicking Use Spec sends mode="spec" without stealing textarea focus.
  await textarea.focus();
  await useSpec.click();
  expect(await acts(page)).toEqual([{ id: 1, action: "mode", value: "spec" }]);
  await expect(textarea).toBeFocused();

  // Once in Spec mode, the vague-prompt hint disappears.
  await emit(page, {
    id: 1,
    revision: 1,
    phase: "input",
    manual: true,
    profile: "general",
    mode: "spec",
    warnings: [],
    masked_secrets: 0,
    stream_phase: "idle",
  });
  await expect(modeHint).toHaveCount(0);

  // Secret detection shows warning immediately regardless of mode.
  await textarea.fill("Use sk-1234567890abcdef1234567890 to call the API");
  await expect(
    page.getByText(
      "Secret detected — will be masked automatically before sending.",
    ),
  ).toBeVisible();
  await expect(page.locator(".lint-bar.secret")).toBeVisible();
});

test("streaming phase shows Thinking… and Finding questions… before tokens arrive", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();

  await emit(page, {
    ...ready,
    phase: "streaming",
    text: "",
    stream_phase: "thinking",
  });
  await expect(page.getByText("Thinking…")).toBeVisible();

  await emit(page, {
    ...ready,
    revision: 2,
    phase: "streaming",
    text: "",
    stream_phase: "gaps",
  });
  await expect(page.getByText("Finding questions…")).toBeVisible();

  await emit(page, {
    ...ready,
    revision: 3,
    phase: "streaming",
    text: "Fixed prompt",
    stream_phase: "writing",
  });
  await expect(page.getByText("Fixed prompt")).toBeVisible();
  await expect(page.getByText("Thinking…")).toHaveCount(0);
});

test("spellbook, clarifying questions and app destinations", async ({
  page,
}, info) => {
  await page.goto("/");
  await page.getByText("Add API key").click();
  await page.getByText("Finish setup").click();
  const configs = () => page.evaluate(() => (window as any).configs);

  const gaps = page.getByRole("switch", { name: "Clarifying questions" });
  await expect(gaps).toBeChecked();
  await gaps.click();
  await expect(gaps).not.toBeChecked();
  expect((await configs()).at(-1)).toEqual({ action: "gaps", value: "false" });

  // Notes save when the field loses focus.
  const coding = page.getByLabel("Coding agent", { exact: true });
  await coding.fill("Rust and React");
  await expect(page.getByText("14/600")).toBeVisible();
  expect((await configs()).at(-1).action).toBe("gaps");
  await coding.blur();
  expect((await configs()).at(-1)).toEqual({
    action: "note.coding",
    value: "Rust and React",
  });
  const all = page.getByLabel("All destinations", { exact: true });
  await all.fill("I prefer concise answers.");
  await all.blur();
  expect((await configs()).at(-1)).toEqual({
    action: "spellbook",
    value: "I prefer concise answers.",
  });
  // Blurring an unchanged note sends nothing.
  const count = (await configs()).length;
  await all.focus();
  await all.blur();
  expect(await configs()).toHaveLength(count);

  // Over the limit, the counter turns red and the backend error is shown.
  await coding.fill("x".repeat(601));
  await expect(page.getByText("601/600")).toHaveClass(/danger/);
  await expect(coding).toHaveAttribute("aria-invalid", "true");
  await coding.blur();
  await expect(page.getByRole("alert")).toContainText(
    "Keep notes under 600 characters.",
  );
  await expect(coding).toHaveValue("x".repeat(601));
  await coding.fill("x".repeat(600));
  await expect(page.getByText("600/600")).not.toHaveClass(/danger/);
  await coding.blur();
  await expect(page.getByRole("alert")).toHaveCount(0);
  await page.screenshot({
    path: info.outputPath("spellbook.png"),
    fullPage: true,
  });

  // App destinations come from overrides; Forget removes one.
  const heading = page.getByRole("heading", { name: "App destinations" });
  await expect(heading).toBeVisible();
  await page.getByRole("button", { name: "Forget Cursor" }).click();
  expect((await configs()).at(-1)).toEqual({
    action: "forget",
    value: "com.todesktop.cursor",
  });
  await expect(page.getByRole("button", { name: "Forget Cursor" })).toHaveCount(
    0,
  );
  await page.getByRole("button", { name: "Forget Slack" }).click();
  await expect(heading).toHaveCount(0);
  await expect(page.getByRole("button", { name: "New Prompt" })).toBeInViewport(
    {
      ratio: 1,
    },
  );
});

test("a replace that did not happen says so and keeps Copy", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  await page.evaluate(() =>
    (window as any).rewrite({
      payload: {
        id: 4,
        revision: 3,
        phase: "ready",
        lost: true,
        replace: false,
        text: "Investigate why login is failing.",
        error:
          "Couldn’t replace the text in the app. Copy the rewrite instead.",
      },
    }),
  );
  await expect(page.getByRole("status")).toHaveText(
    "Couldn’t replace the text in the app. Copy the rewrite instead.",
  );
  await expect(page.getByText("The selection changed")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Copy" })).toHaveClass(
    /default/,
  );
  await expect(
    page.getByText("Investigate why login is failing."),
  ).toBeVisible();
});

test("Windows setup, credential status and popup keyboard controls", async ({
  page,
}) => {
  await page.goto("/?windows");
  await expect(page.locator("kbd")).toHaveText(["Ctrl", "Shift", "E"]);
  await expect(page.getByText("Accessibility access")).toHaveCount(0);
  await page.getByText("Add API key…", { exact: true }).click();
  await expect(
    page.getByText("Saved in Windows Credential Manager."),
  ).toBeVisible();
  await expect(page.getByText("Change key…", { exact: true })).toBeVisible();
  await page.getByText("Finish setup", { exact: true }).click();
  await expect(page.getByText("Floating Enhance button")).toHaveCount(0);
  await expect(page.getByText(/system tray/)).toBeVisible();
  await page.goto("/?popup&windows");
  await page.locator("textarea").fill("write a story");
  await page.keyboard.press("Control+3");
  await page.keyboard.press("Control+Enter");
  expect(await acts(page)).toEqual([
    { id: 1, action: "mode", value: "spec" },
    { id: 1, action: "send", value: "write a story" },
  ]);
});

for (const platform of ["mac", "windows"]) {
  for (const colorScheme of ["light", "dark"] as const) {
    test(`${platform} ${colorScheme} branding fits the desktop windows`, async ({
      page,
    }, info) => {
      await page.emulateMedia({ colorScheme });
      const capture = async (name: string) => {
        if (name !== "settings") {
          const mark = page.locator("main img");
          await expect(mark).toBeVisible();
          await mark.evaluate((img: HTMLImageElement) => img.decode());
        }
        await expect(
          page.locator(
            name === "settings" ? "footer .push" : "footer .default",
          ),
        ).toBeInViewport({
          ratio: 1,
        });
        const overflow = await page
          .locator("main, .form, .row, .controls, footer")
          .evaluateAll((elements) =>
            elements
              .filter((el) => el.scrollWidth > el.clientWidth)
              .map((el) => el.className),
          );
        expect(overflow).toEqual([]);
        await page.screenshot({
          path: info.outputPath(`${platform}-${colorScheme}-${name}.png`),
        });
      };
      await page.goto("/?" + platform);
      await expect(
        page.getByRole("heading", { name: "Set up Spellcraft" }),
      ).toBeVisible();
      await capture("setup");
      await page.getByText("Add API Key").click();
      await page.getByText("Finish Setup").click();
      await expect(
        page.getByRole("heading", { name: "Rewriting" }),
      ).toBeVisible();
      const widths = await page
        .locator(".group")
        .evaluateAll((groups) => groups.map((group) => group.clientWidth));
      expect(new Set(widths).size).toBe(1);
      await capture("settings");

      await page.setViewportSize({ width: 438, height: 380 });
      await page.goto("/?popup&" + platform);
      await expect(page.getByLabel("Prompt", { exact: true })).toBeVisible();
      await page
        .getByLabel("Prompt", { exact: true })
        .fill("write a project update");
      await capture("input");
      await emit(page, {
        ...ready,
        profile: "human",
        app: "Slack",
        original: "write a project update",
        text: "Draft a short project update for the team. Summarize what shipped this week, flag any blockers, and list the next steps with an owner for each.",
        gaps: [{ label: "Tone", options: ["Friendly", "Formal"] }],
      });
      await expect(page.getByRole("button", { name: "Replace" })).toBeVisible();
      await capture("rewrite");
    });
  }
}

test("keyboard navigation previews modes without starting a rewrite", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup&windows");
  const mode = page.getByRole("group", { name: "Mode" });
  await mode.getByRole("button", { name: "Clarify" }).press("ArrowRight");
  await expect(mode.getByRole("button", { name: "Spec" })).toBeFocused();
  expect(await acts(page)).toEqual([]);
  await page.keyboard.press("Enter");
  expect(await acts(page)).toEqual([{ id: 1, action: "mode", value: "spec" }]);
  await page.getByRole("button", { name: /Destination/ }).click();
  await page.keyboard.press("End");
  await expect(page.getByRole("menuitemradio").last()).toBeFocused();
  await page.keyboard.press("Home");
  await expect(page.getByRole("menuitemradio").first()).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", { name: /Destination/ })).toBeFocused();
});

test("image lint hint matches single visual description Spec wording", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  await emit(page, {
    id: 1,
    revision: 1,
    phase: "input",
    manual: true,
    profile: "image",
    mode: "polish",
    warnings: [],
    masked_secrets: 0,
    stream_phase: "idle",
  });
  const textarea = page.locator("textarea");
  await textarea.fill("Please draw a lighthouse at dusk");
  await expect(
    page.getByText(
      "Spec mode writes one detailed visual description, without labeled sections (aspect ratio only if given).",
    ),
  ).toBeVisible();
  await page.getByRole("button", { name: "Use Spec" }).click();
  expect(await acts(page)).toEqual([{ id: 1, action: "mode", value: "spec" }]);
  await expect(textarea).toBeFocused();
});

test("evidence paste, keyboard flow, limit count, errors, and staged answers", async ({
  page,
}, info) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  await emit(page, {
    ...ready,
    gaps: [
      { label: "Audience", options: ["developers", "customers"] },
      { label: "Error message", options: [], evidence: true },
    ],
  });

  // Stage an ordinary answer first.
  const devs = page
    .getByRole("group", { name: "Audience" })
    .getByRole("button", { name: "developers" });
  await devs.click();
  await expect(devs).toHaveAttribute("data-staged", "true");
  await expect(page.getByRole("button", { name: "Apply 1" })).toBeVisible();

  // Open the evidence paste field.
  const pasteBtn = page.getByRole("button", { name: "Paste Error message" });
  await pasteBtn.click();
  const field = page.getByLabel("Evidence for Error message");
  await expect(field).toBeFocused();
  await expect(
    page.getByText("Attached word for word. Credentials are masked."),
  ).toBeVisible();
  await expect(page.getByText("0/8000")).toBeVisible();
  const fontFamily = await field.evaluate(
    (el) => getComputedStyle(el).fontFamily,
  );
  expect(fontFamily.toLowerCase()).toMatch(/mono|menlo|consolas/);

  // Escape closes only the evidence field and returns focus to Paste….
  await page.keyboard.press("Escape");
  await expect(field).toHaveCount(0);
  await expect(pasteBtn).toBeFocused();
  expect(await acts(page)).toEqual([]);

  // Reopen, check Enter adds a newline, and test near/over limit count.
  await pasteBtn.click();
  await field.fill("line1");
  await field.press("Enter");
  await field.type("  line2");
  await expect(field).toHaveValue("line1\n  line2");
  await expect(page.getByText("13/8000")).toBeVisible();
  await page.screenshot({ path: info.outputPath("popup-evidence-editor.png") });

  await field.fill("a".repeat(7200));
  await expect(page.getByText("7200/8000")).toHaveClass(/near/);
  await field.fill("a".repeat(8001));
  await expect(page.getByText("8001/8000")).toHaveClass(/danger/);
  await expect(field).toHaveAttribute("aria-invalid", "true");

  // Error on Attach surfaces clearly without wiping rewrite or staged answers.
  await page.evaluate(() => {
    (window as any).actError = "Evidence must be 8,000 characters or fewer.";
  });
  await page.getByRole("button", { name: "Attach" }).click();
  await expect(page.getByRole("alert")).toHaveText(
    "Evidence must be 8,000 characters or fewer.",
  );
  await expect(
    page.getByText("Fix the login bug and verify it."),
  ).toBeVisible();
  await expect(field).toHaveValue("a".repeat(8001));
  await expect(devs).toHaveAttribute("data-staged", "true");
  await expect(page.getByRole("button", { name: "Apply 1" })).toBeVisible();

  // Attach with Cmd+Enter while answers are staged sends one clarify_batch
  // containing both the staged answer and the evidence (so a new id never drops
  // staged answers).
  await page.evaluate(() => {
    (window as any).actError = "";
  });
  await field.fill("TypeError: boom\n  at auth.ts:12\n\n  at main.ts:4");
  await field.press("Meta+Enter");
  await expect(field).toHaveCount(0);
  const allActs = await acts(page);
  const last = allActs.at(-1);
  expect(last.action).toBe("clarify_batch");
  expect(JSON.parse(last.value)).toEqual([
    { label: "Audience", answer: "developers" },
    {
      label: "Error message",
      answer: "TypeError: boom\n  at auth.ts:12\n\n  at main.ts:4",
      evidence: true,
    },
  ]);
  expect(allActs.filter((a: any) => a.action === "clarify_batch")).toHaveLength(
    2,
  );
  // Simulate the backend publishing a new id (which resets staged state).
  await emit(page, {
    ...ready,
    id: 2,
    revision: 1,
    gaps: [],
    clarifications: [
      { label: "Audience", answer: "developers", evidence: false },
      {
        label: "Error message",
        answer: "TypeError: boom\n  at auth.ts:12\n\n  at main.ts:4",
        evidence: true,
      },
    ],
  });
  await expect(
    page.getByText("Included when you copy or replace"),
  ).toBeVisible();
  const toggle = page.getByRole("button", { name: /Error message.*4 lines/ });
  await expect(toggle).toHaveAttribute("aria-expanded", "false");
  await expect(page.locator(".attachment-pre")).toHaveCount(0);
  await page.screenshot({
    path: info.outputPath("popup-evidence-collapsed.png"),
  });
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  await expect(page.locator(".attachment-pre")).toHaveText(
    "TypeError: boom\n  at auth.ts:12\n\n  at main.ts:4",
  );
  await page.getByRole("button", { name: "Remove Error message" }).click();
  expect((await acts(page)).at(-1)).toEqual({
    id: 2,
    action: "unclarify",
    value: "Error message",
  });
});

test("attaching evidence with no staged answers sends a single clarify payload", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  await emit(page, {
    ...ready,
    gaps: [{ label: "Error message", options: [], evidence: true }],
  });
  await page.getByRole("button", { name: "Paste Error message" }).click();
  const field = page.getByLabel("Evidence for Error message");
  await field.fill("boom\n  at line 9");
  await page.getByRole("button", { name: "Attach" }).click();
  await expect(field).toHaveCount(0);
  expect(await acts(page)).toEqual([
    {
      id: 1,
      action: "clarify",
      value: JSON.stringify({
        label: "Error message",
        answer: "boom\n  at line 9",
        evidence: true,
      }),
    },
  ]);
});

test("Windows evidence editor uses Ctrl+Enter to attach and Enter for newlines", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup&windows");
  await expect(page.locator("textarea")).toBeVisible();
  await emit(page, {
    ...ready,
    gaps: [{ label: "Failing test", options: [], evidence: true }],
  });
  await page.getByRole("button", { name: "Paste Failing test" }).click();
  const field = page.getByLabel("Evidence for Failing test");
  await field.fill("test_one");
  await field.press("Enter");
  await field.type("FAILED");
  await field.press("Control+Enter");
  const last = (await acts(page)).at(-1);
  expect(last.action).toBe("clarify");
  expect(JSON.parse(last.value)).toEqual({
    label: "Failing test",
    answer: "test_one\nFAILED",
    evidence: true,
  });
});

test("right-sized rewrite states for unchanged, light, and full", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();

  // Unchanged: quiet notice, Copy default, Replace not default, Rewrite anyway.
  await emit(page, {
    ...ready,
    change: "unchanged",
    text: "fix login bug",
    original: "fix login bug",
  });
  await expect(page.getByText("Looks good. No changes needed.")).toBeVisible();
  await expect(page.getByRole("button", { name: "Copy" })).toHaveClass(
    /default/,
  );
  await expect(page.getByRole("button", { name: "Replace" })).not.toHaveClass(
    /default/,
  );
  await expect(page.getByRole("button", { name: "Show changes" })).toHaveCount(
    0,
  );
  await page.getByRole("button", { name: "Rewrite anyway" }).click();
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "retry",
    value: "",
  });

  // Unchanged with attached evidence: output differs from input, so keep
  // Replace as default and note that evidence is attached.
  await emit(page, {
    ...ready,
    revision: 2,
    change: "unchanged",
    text: "fix login bug",
    original: "fix login bug",
    clarifications: [
      { label: "Error message", answer: "TypeError: boom", evidence: true },
    ],
  });
  await expect(page.getByText("Looks good. Evidence attached.")).toBeVisible();
  await expect(page.getByText("Looks good. No changes needed.")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Replace" })).toHaveClass(
    /default/,
  );
  await expect(page.getByRole("button", { name: "Copy" })).not.toHaveClass(
    /default/,
  );
  await page.getByRole("button", { name: "Replace" }).click();
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "replace",
    value: "",
  });

  // Light: quiet label, normal Retry and Replace default.
  await emit(page, { ...ready, revision: 3, change: "light" });
  await expect(page.getByText("Light edit")).toBeVisible();
  await expect(page.getByText("Looks good. No changes needed.")).toHaveCount(0);
  await expect(page.getByText("Looks good. Evidence attached.")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Retry" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Replace" })).toHaveClass(
    /default/,
  );

  // Full: no change label.
  await emit(page, { ...ready, revision: 4, change: "full" });
  await expect(page.getByText("Light edit")).toHaveCount(0);
  await expect(page.getByText("Looks good. No changes needed.")).toHaveCount(0);
  await expect(page.getByText("Looks good. Evidence attached.")).toHaveCount(0);
});

test("assumptions list rejects and restores items with accessible names", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();
  await emit(page, {
    ...ready,
    assumptions: [
      "The existing database schema stays unchanged",
      "A very long assumption text that should truncate cleanly on one line without pushing its remove button outside the popup area",
    ],
    rejected: ["Skip integration tests"],
  });

  await expect(
    page.getByText("Assumed: The existing database schema stays unchanged"),
  ).toBeVisible();
  const removeBtn = page.getByRole("button", {
    name: "Remove assumption: The existing database schema stays unchanged",
  });
  await removeBtn.click();
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "reject",
    value: "The existing database schema stays unchanged",
  });

  const restoreBtn = page.getByRole("button", {
    name: "Restore assumption: Skip integration tests",
  });
  await expect(restoreBtn).toBeVisible();
  await restoreBtn.click();
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "unreject",
    value: "Skip integration tests",
  });

  // Verify the long assumption stays inside the popup without clipping its button.
  const overflow = await page
    .locator(".assumptions .assumption")
    .evaluateAll((els) =>
      els.some((el) => el.scrollWidth > el.clientWidth + 1),
    );
  expect(overflow).toBe(false);
});

test("project switcher hides when empty and switches projects by keyboard", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 380 });
  await page.goto("/?popup");
  await expect(page.locator("textarea")).toBeVisible();

  // Hidden when no projects exist.
  await expect(page.getByRole("button", { name: /^Project:/ })).toHaveCount(0);

  // Visible when projects exist.
  await emit(page, {
    ...ready,
    projects: [
      { id: "p1", name: "Spellcraft" },
      { id: "p2", name: "Docs site" },
    ],
    project: "p1",
  });
  const trigger = page.getByRole("button", { name: "Project: Spellcraft" });
  await expect(trigger).toBeVisible();
  await trigger.click();
  const menu = page.getByRole("menu", { name: "Project" });
  await expect(
    menu.getByRole("menuitemradio", { name: "Spellcraft" }),
  ).toHaveAttribute("aria-checked", "true");
  await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  await expect(trigger).toBeFocused();
  expect((await acts(page)).map((a: any) => a.action)).not.toContain("dismiss");

  await trigger.click();
  await page.keyboard.press("End");
  await expect(
    menu.getByRole("menuitemradio", { name: "Docs site" }),
  ).toBeFocused();
  await page.keyboard.press("Enter");
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "project",
    value: "p2",
  });

  await emit(page, {
    ...ready,
    revision: 2,
    projects: [
      { id: "p1", name: "Spellcraft" },
      { id: "p2", name: "Docs site" },
    ],
    project: "p2",
  });
  await page.getByRole("button", { name: "Project: Docs site" }).click();
  await page.keyboard.press("Home");
  await expect(
    menu.getByRole("menuitemradio", { name: "No project" }),
  ).toBeFocused();
  await page.keyboard.press("Enter");
  expect((await acts(page)).at(-1)).toEqual({
    id: 1,
    action: "project",
    value: "",
  });
});

test("Settings manages provider privacy, projects, and 90-day review suggestion", async ({
  page,
}, info) => {
  await page.goto("/");
  await page.getByText("Add API key").click();
  await page.getByText("Finish setup").click();
  const configs = () => page.evaluate(() => (window as any).configs);

  // Provider privacy select.
  const privacy = page.getByLabel("Provider privacy");
  await expect(privacy).toHaveValue("no_collection");
  await expect(
    page.getByText(
      "Only uses OpenRouter providers that do not collect your prompts.",
    ),
  ).toBeVisible();
  await privacy.selectOption("zero_retention");
  await expect(privacy).toHaveValue("zero_retention");
  await expect(
    page.getByText("Only uses OpenRouter providers with zero data retention."),
  ).toBeVisible();
  expect((await configs()).at(-1)).toEqual({
    action: "data_policy",
    value: "zero_retention",
  });

  // Add a project, edit notes, save, and select it as active.
  await page.getByLabel("New project name").fill("Spellcraft");
  await page.getByRole("button", { name: "Add project" }).click();
  expect((await configs()).at(-1)).toEqual({
    action: "project.add",
    value: "Spellcraft",
  });
  await expect(page.getByText("Reviewed today")).toBeVisible();

  // Duplicate name returns an error in the footer.
  await page.getByLabel("New project name").fill("spellcraft");
  await page.getByRole("button", { name: "Add project" }).click();
  await expect(page.getByRole("alert")).toContainText("already exists");

  const notes = page.getByLabel("Notes for Spellcraft");
  await notes.fill("Rust core and React UI.");
  await expect(page.getByText("23/600")).toBeVisible();
  await page.getByRole("button", { name: "Save Spellcraft" }).click();
  expect((await configs()).at(-1).action).toBe("project.save");
  expect(JSON.parse((await configs()).at(-1).value)).toEqual({
    id: "p1",
    name: "Spellcraft",
    notes: "Rust core and React UI.",
  });

  await page.getByLabel("Active project").selectOption("p1");
  expect((await configs()).at(-1)).toEqual({
    action: "project.use",
    value: "p1",
  });

  // Simulate a stale project reviewed 95 days ago.
  await page.evaluate(() => {
    const w = window as any;
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd: string, args: any) => {
      const out = await invoke(cmd, args);
      if (cmd === "settings") {
        return {
          ...out,
          projects: out.projects.map((p: any) =>
            p.id === "p1" ? { ...p, reviewed: out.today - 95 } : p,
          ),
        };
      }
      return out;
    };
    w.refresh({ payload: null });
  });
  await expect(
    page.getByText("Reviewed 95 days ago · Review suggested"),
  ).toBeVisible();
  await page.screenshot({
    path: info.outputPath("settings-projects.png"),
    fullPage: true,
  });

  // Marking reviewed updates reviewed to today.
  await page.getByRole("button", { name: "Mark Spellcraft reviewed" }).click();
  expect((await configs()).at(-1)).toEqual({
    action: "project.reviewed",
    value: "p1",
  });
  await expect(page.getByText("Reviewed today")).toBeVisible();
  await expect(page.getByText("Review suggested")).toHaveCount(0);

  // Removing the active project clears selection.
  await page.getByRole("button", { name: "Remove Spellcraft" }).click();
  expect((await configs()).at(-1)).toEqual({
    action: "project.remove",
    value: "p1",
  });
  await expect(page.getByLabel("Active project")).toHaveCount(0);
});

for (const platform of ["mac", "windows"]) {
  for (const colorScheme of ["light", "dark"] as const) {
    test(`${platform} ${colorScheme} crowded popup keeps actions reachable`, async ({
      page,
    }, info) => {
      await page.emulateMedia({ colorScheme });
      await page.setViewportSize({ width: 438, height: 380 });
      await page.goto("/?popup&" + platform);
      await expect(page.locator("textarea")).toBeVisible();
      await emit(page, {
        ...ready,
        change: "light",
        projects: [
          { id: "p1", name: "Spellcraft Desktop" },
          { id: "p2", name: "Docs" },
        ],
        project: "p1",
        text: "Fix the authentication race condition when refreshing expired tokens. Check src-tauri/src/openrouter.rs and core/src/prompt.rs before changing code, and add a focused regression test covering concurrent requests. Make sure errors stay readable and avoid logging credentials or prompt text.",
        clarifications: [
          { label: "Scope", answer: "auth only" },
          {
            label: "Error message",
            answer:
              "TokenError: expired\n  at refresh.rs:42\n  at client.rs:108",
            evidence: true,
          },
        ],
        gaps: [
          { label: "Target", options: ["macOS", "Windows", "both"] },
          { label: "Failing test", options: [], evidence: true },
        ],
        assumptions: ["Keep the existing retry backoff schedule"],
        rejected: ["Rewrite the HTTP client"],
        warnings: [{ kind: "dropped_anchor", anchor: "auth.ts" }],
      });

      await page.getByRole("button", { name: "Paste Failing test" }).click();
      await expect(page.getByLabel("Evidence for Failing test")).toBeVisible();

      for (const name of ["Copy", "Replace", "Retry"]) {
        await expect(
          page.getByRole("button", { name, exact: true }),
        ).toBeInViewport({
          ratio: 1,
        });
      }
      const overflow = await page
        .locator("main, .controls, footer")
        .evaluateAll((els) =>
          els
            .filter((el) => el.scrollWidth > el.clientWidth + 1)
            .map((el) => el.className),
        );
      expect(overflow).toEqual([]);
      const extras = (await page.locator(".extras").boundingBox())!;
      const footer = (await page.locator("footer").boundingBox())!;
      expect(extras.y + extras.height).toBeLessThanOrEqual(footer.y + 0.5);
      await page.screenshot({
        path: info.outputPath(`${platform}-${colorScheme}-crowded-new.png`),
      });
    });
  }
}

test("Check for Updates and About on macOS", async ({ page }, info) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Continue to Settings" }).click();
  const update = (phase: string, change: object = {}) =>
    page.evaluate((payload) => (window as any).update({ payload }), {
      phase,
      version: "",
      percent: null,
      error: "",
      ...change,
    });
  const actions = () => page.evaluate(() => (window as any).aboutActions);
  const status = page.locator("section.row", { hasText: "Software Update" });

  await expect(status).toContainText("You have version 0.3.0.");
  await status.getByRole("button", { name: "Check for Updates" }).click();
  await update("checking");
  await expect(status.getByRole("button")).toBeDisabled();
  await update("current");
  await expect(status).toContainText("Version 0.3.0 is the latest version.");

  await update("available", { version: "0.4.0" });
  await expect(status).toContainText("Version 0.4.0 is available.");
  await status.getByRole("button", { name: "See what’s new" }).click();
  await status.getByRole("button", { name: "Install Update" }).click();
  await update("installing", { version: "0.4.0", percent: 40 });
  await expect(status).toContainText("Downloading version 0.4.0… 40%");
  await expect(status.getByRole("button")).toBeDisabled();

  await update("failed", { version: "0.4.0", error: "Couldn’t install." });
  await expect(status).toContainText("Couldn’t install.");
  await status.getByRole("button", { name: "Open the download page" }).click();
  await status.getByRole("button", { name: "Try Again" }).click();
  await update("ready", { version: "0.4.0" });
  await status.getByRole("button", { name: "Restart Now" }).click();
  await update("failed", { error: "Couldn’t check." });
  await status.getByRole("button", { name: "Check for Updates" }).click();
  expect(await actions()).toEqual([
    "check",
    "update_notes",
    "install",
    "update_notes",
    "install",
    "restart",
    "check",
  ]);

  await page
    .getByRole("switch", { name: "Check for updates automatically" })
    .click();
  expect(await page.evaluate(() => (window as any).configs.at(-1))).toEqual({
    action: "update_checks",
    value: "false",
  });

  await update("available", { version: "0.4.0" });
  await page.getByRole("button", { name: "About…" }).scrollIntoViewIfNeeded();
  await page.screenshot({ path: info.outputPath("settings-updates.png") });
  await page.getByRole("button", { name: "About…" }).click();
  await expect(page.getByRole("heading", { name: "Spellcraft" })).toBeVisible();
  await expect(page.getByText("macOS 27.3 (aarch64)")).toBeVisible();
  await page.screenshot({ path: info.outputPath("about.png") });
  for (const name of ["Website", "Release Notes", "Privacy", "Support"])
    await page.getByRole("button", { name, exact: true }).click();
  await page.getByRole("button", { name: "Copy Version Info" }).click();
  await expect(page.getByRole("button", { name: "Copied" })).toBeVisible();
  expect((await actions()).slice(-5)).toEqual([
    "website",
    "notes",
    "privacy",
    "support",
    "copy",
  ]);
  await page.getByRole("button", { name: "Done" }).click();
  await expect(page.getByText("Provider privacy")).toBeVisible();
});

test("the menu opens About during setup", async ({ page }) => {
  await page.goto("/");
  await expect(
    page.getByRole("heading", { name: "Set up Spellcraft" }),
  ).toBeVisible();
  await page.evaluate(() => (window as any).about({ payload: null }));
  await expect(
    page.getByText("Version 0.3.0", { exact: false }).first(),
  ).toBeVisible();
  await page.getByRole("button", { name: "Done" }).click();
  await expect(
    page.getByRole("heading", { name: "Set up Spellcraft" }),
  ).toBeVisible();
});

test("Windows downloads updates or leaves them to the Store", async ({
  page,
}, info) => {
  await page.goto("/?windows");
  await page.getByRole("button", { name: "Continue to Settings" }).click();
  const row = page.locator("section.row", { hasText: "Software update" });
  await page.evaluate(() =>
    (window as any).update({
      payload: {
        phase: "available",
        version: "0.4.0",
        percent: null,
        error: "",
      },
    }),
  );
  await expect(
    row.getByRole("button", { name: "Download update" }),
  ).toBeVisible();
  await page.evaluate(() => (window as any).about({ payload: null }));
  await page.screenshot({ path: info.outputPath("about-windows.png") });

  await page.addInitScript(() => {
    (window as any).about_info = { store: true };
  });
  await page.reload();
  await page.getByRole("button", { name: "Continue to Settings" }).click();
  await row.getByRole("button", { name: "Open Microsoft Store" }).click();
  expect(await page.evaluate(() => (window as any).aboutActions)).toEqual([
    "store",
  ]);
  await expect(
    page.getByRole("switch", { name: "Check for updates automatically" }),
  ).toHaveCount(0);
});
