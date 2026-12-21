import { test, expect } from "@playwright/test";
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as any;
    const state: any = {
      model: "deepseek/deepseek-v4.1-flash-1214",
      shortcut: "Command+Shift+E",
      registered: true,
      access: false,
      connected: false,
      onboarded: false,
      floating: false,
      login: false,
    };
    w.commands = [];
    w.__TAURI_INTERNALS__ = {
      transformCallback: (fn: Function) => fn,
      invoke: async (cmd: string, args: any = {}) => {
        if (cmd === "plugin:event|listen") {
          w[args.event] = args.handler;
          return 1;
        }
        if (cmd === "settings") return { ...state };
        if (cmd === "configure") {
          const { action, value } = args;
          if (action === "finish") state.onboarded = true;
          else if (action === "key") state.connected = true;
          else if (action === "access") state.access = true;
          else
            state[action] =
              value === "true" ? true : value === "false" ? false : value;
          return { ...state };
        }
        if (cmd === "status")
          return { id: 1, revision: 0, phase: "input", manual: true };
        if (cmd === "act") w.commands.push(args);
      },
    };
  });
});
test("onboarding, shortcut, key status and settings", async ({
  page,
}, info) => {
  await page.goto("/");
  await expect(page.getByText("OpenRouter API key")).toBeVisible();
  await page.evaluate(() => document.fonts.ready);
  await page.screenshot({ path: info.outputPath("welcome.png") });
  await page.getByText("Add API key").click();
  await page.getByText("Grant access").click();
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
  await expect(page.getByRole("button", { name: "New Prompt" })).toBeInViewport();
});
test("manual input, streaming, stale events, copy-only and dismiss", async ({
  page,
}, info) => {
  await page.setViewportSize({ width: 438, height: 316 });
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
  await expect(page.getByText("Replace")).toHaveCount(0);
  await expect(page.getByText("Retry")).toHaveCount(0);
  await page.getByRole("button", { name: "Copy" }).click();
  await expect(page.getByText("Copied")).toBeVisible();
  await page.keyboard.press("Escape");
  expect(
    await page.evaluate(() => (window as any).commands.at(-1).action),
  ).toEqual("dismiss");
});

test("retry, error recovery and replacement target the current request", async ({
  page,
}) => {
  await page.setViewportSize({ width: 438, height: 316 });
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
