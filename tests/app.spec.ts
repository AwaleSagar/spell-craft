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
      spellbook: "",
      notes: {},
      modes: {},
      overrides: {
        "com.todesktop.cursor": { profile: "coding", app: "Cursor" },
        "com.tinyspeck.slackmacgap": { profile: "human", app: "Slack" },
      },
    };
    w.commands = [];
    w.configs = [];
    w.creditCalls = 0;
    w.creditResult = { remaining: 17.5, scope: "account" };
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
          };
        if (cmd === "act") w.commands.push(args);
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
