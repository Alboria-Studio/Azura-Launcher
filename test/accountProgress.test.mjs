/*
 * Tests for the account's progress in the interface.
 *
 * Run with: npm test
 */

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";

import { dayText, legalNotice, setupNoticeScreen } from "../src/noticeScreen.js";
import { eraseMode, otherComputers, rowFor, windowFor } from "../src/accountProgress.js";

const NETWORK = { status: 0, error: "network" };

test("only a known case opens a window", () => {
  assert.equal(windowFor({ case: "choose" }), "choose");
  assert.equal(windowFor({ case: "chooseOrJoin" }), "empty");
  assert.equal(windowFor({ case: "join" }), "join");
  assert.equal(windowFor({ case: "unreadable" }), "bad");
  for (const look of [null, undefined, {}, { case: "unknown" }, { case: "active" }, { case: "startEmpty" }, { case: "later" }]) {
    assert.equal(windowFor(look), null);
  }
});

test("nothing is asked nor said to be sent before the notice of what is sent", () => {
  for (const name of ["choose", "chooseOrJoin", "join", "wentBack", "unreadable", "active", "startEmpty", "unknown"]) {
    const look = { case: name, sending: "saved", needsTelling: true, corrected: true };
    assert.deepEqual([windowFor(look), rowFor(look, null)], [null, null], name);
  }
});

test("a service put back and a correction by the team each have a window", () => {
  assert.equal(windowFor({ case: "wentBack" }), "back");
  assert.equal(windowFor({ case: "active", corrected: true }), "corrected");
  assert.equal(windowFor({ case: "active", corrected: false }), null);
  // A question goes first.
  assert.equal(windowFor({ case: "unreadable", corrected: true }), "bad");
  const back = rowFor({ case: "wentBack", account: {} }, null);
  assert.deepEqual([back.window, back.dot, back.text], ["back", true, "joinText"]);
});

test("offline, only a save that goes with the account says that it will be sent", () => {
  assert.equal(rowFor(null, NETWORK, true).text, "offlineText");
  assert.equal(rowFor(null, NETWORK, false).text, "unsureText");
});

test("the notice of the terms links only what changed, with the date of what does not apply yet", () => {
  const text = (document, appliesFrom) => ({ document, version: "2026-12-23", appliesFrom });
  const opened = [];
  const words = { t: (key, vars) => (vars ? `${key} ${vars.date}` : key), formatDay: (day) => day, openPage: (page) => opened.push(page) };
  const both = legalNotice([text("terms", "2027-01-31"), text("privacy", "2026-12-23")], "2026-12-23", words);
  assert.equal(both.text().length, 2);
  assert.equal(both.text()[1], "legal.terms 2027-01-31");
  for (const link of both.links()) link.open();
  assert.deepEqual(opened, ["terms", "privacy"]);
  const one = legalNotice([text("privacy", "2026-12-23")], "2026-12-23", words);
  assert.deepEqual([one.text().length, one.links().map((link) => link.label)], [1, ["progress.notice.read"]]);
});

test("the day a text starts to apply is the same everywhere", () => {
  const zone = process.env.TZ;
  try {
    for (const place of ["America/Los_Angeles", "Europe/Madrid", "Pacific/Auckland"]) {
      process.env.TZ = place;
      assert.equal(dayText("2027-01-31", "en"), "January 31, 2027", place);
    }
    // A moment is told in the player's own time.
    process.env.TZ = "America/Los_Angeles";
    assert.equal(dayText("2027-01-31T02:00:00Z", "en"), "January 30, 2027");
  } finally {
    if (zone === undefined) delete process.env.TZ;
    else process.env.TZ = zone;
  }
});

/** The notice screen on a page of its own, with what it shows and says. */
const noticePage = (t) => {
  class Element {
    constructor() {
      Object.assign(this, { children: [], hidden: true, listeners: {}, dataset: {} });
    }
    get lastElementChild() {
      return this.children.at(-1);
    }
    replaceChildren(...children) {
      this.children = children;
    }
    addEventListener(name, run) {
      this.listeners[name] = run;
    }
    focus() {}
  }
  const elements = {};
  const get = (id) => (elements[id] ??= Object.assign(new Element(), { id }));
  const before = [globalThis.document, globalThis.MutationObserver, console.warn];
  globalThis.document = { getElementById: get, createElement: () => new Element(), querySelectorAll: () => [get("notice-window")], addEventListener() {} };
  globalThis.MutationObserver = class {
    observe() {}
  };
  console.warn = () => {};
  t.after(() => ([globalThis.document, globalThis.MutationObserver, console.warn] = before));
  const toasts = [];
  const screen = setupNoticeScreen({ t: (key) => key, toast: (text) => toasts.push(text), ready: () => true, errorText: (error) => error.error });
  return {
    screen,
    toasts,
    open: () => !get("notice-window").hidden,
    goOn: () => get("notice-actions").lastElementChild.listeners.click(),
    back: () => get("notice-window").listeners["pad-back"](),
  };
};
const notice = (id, done) => ({ id, title: () => id, text: () => [], links: () => [], done });

test("a notice whose Continue fails closes and waits for the next time", async (t) => {
  const page = noticePage(t);
  let tries = 0;
  const failing = notice("progress", async () => {
    tries++;
    throw NETWORK;
  });
  page.screen.announce(failing);
  assert.ok(page.open());
  await page.goOn();
  assert.deepEqual([page.open(), page.toasts, tries], [false, ["network"], 1]);
  // Announced again by the next look, it stays closed until the launcher opens again.
  page.screen.announce(failing);
  assert.ok(!page.open());
});

test("a controller's Back puts a notice off, and the next one shows", (t) => {
  const page = noticePage(t);
  const never = async () => assert.fail("it was not seen");
  page.screen.announce(notice("progress", never));
  page.screen.announce(notice("legal", never));
  page.back();
  assert.ok(page.open());
  page.back();
  assert.ok(!page.open());
});

test("a question asked before playing waits for its answer", async (t) => {
  const page = noticePage(t);
  const question = { title: () => "", text: () => [] };
  const yes = page.screen.ask(question);
  await page.goOn();
  assert.equal(await yes, true);
  // Refused, it is asked again the next time.
  for (let time = 0; time < 2; time++) {
    const no = page.screen.ask(question);
    assert.ok(page.open());
    page.back();
    assert.deepEqual([await no, page.open()], [false, false]);
  }
});

test("without an answer the row says at most that there is no connection", () => {
  for (const error of [NETWORK, { status: 502, error: "server" }]) {
    const row = rowFor(null, error);
    assert.deepEqual([row.badge, row.button, row.window, row.dot], ["offline", null, null, false]);
  }
  for (const error of [null, { status: 503, error: "not_available" }, { status: 404, error: "not_found" }, { status: 503, error: "progress_off" }, { status: 0, error: "progress" }, { status: 0, error: "gameRunning" }]) {
    assert.equal(rowFor(null, error), null);
  }
});

test("the row says how each case is, and the dot shows only when the player has to do something", () => {
  const seen = (look) => {
    const row = rowFor(look, null);
    return row && [row.state, row.badge, row.text, row.button, row.dot];
  };
  assert.deepEqual(seen({ case: "choose" }), ["warn", "only", "chooseText", "chooseButton", true]);
  assert.deepEqual(seen({ case: "join" }), ["warn", "only", "joinText", "joinButton", true]);
  assert.deepEqual(seen({ case: "chooseOrJoin" }), ["warn", "only", "joinText", "joinButton", true]);
  assert.deepEqual(seen({ case: "unreadable" }), ["error", "unreadable", "unreadableText", "unreadableButton", true]);
  assert.deepEqual(seen({ case: "active", sending: "saved" }), ["ok", "saved", "savedText", null, false]);
  assert.deepEqual(seen({ case: "active", sending: "waiting" }), ["warn", "waiting", "waitingText", null, false]);
  assert.deepEqual(seen({ case: "active", sending: "failed" }), ["error", "failed", "failedText", null, true]);
  assert.equal(seen({ case: "active", sending: null }), null);
  assert.equal(seen({ case: "unknown" }), null);
});

test("erasing reaches the account only with an answer about it", () => {
  const mode = (more) => eraseMode({ alboria: true, keepsProgress: true, look: null, error: null, ...more });
  assert.equal(mode({ look: { case: "active" } }), "account");
  assert.equal(mode({ error: NETWORK }), "offline");
  assert.equal(mode(), "offline");
  assert.equal(mode({ error: { status: 503, error: "not_available" } }), "local");
  assert.equal(mode({ error: { status: 503, error: "progress_off" } }), "local");
  assert.equal(mode({ alboria: false }), "local");
  assert.equal(mode({ keepsProgress: false, error: { status: 0, error: "progressUnsupported" } }), "local");
});

test("the other computers are the account's with Azura, each one once, the last used first", () => {
  const device = (key, computer, day, more = {}) => ({
    public_key: key, title_id: "4D5308AB", platform: key, last_seen_at: `2026-12-${day}T10:00:00Z`, computer, current: false, ...more,
  });
  const devices = [
    device("this", 1, "23", { current: true }),
    device("this before", 1, "20"),
    device("old", 2, "02"),
    device("old again", 2, "14"),
    device("no number", null, "18"),
    device("another game", 3, "22", { title_id: "00000001" }),
  ];
  assert.deepEqual(otherComputers(devices).map((other) => other.platform), ["no number", "old again"]);
  assert.deepEqual(otherComputers([device("this", null, "23", { current: true })]), []);
  assert.deepEqual(otherComputers([]), []);
});

test("every text of the account's progress is in every language, with the same blanks", () => {
  const folder = new URL("../src/locales/", import.meta.url);
  const flat = (value, path = "") =>
    typeof value === "string" ? [[path, value]] : Object.entries(value).flatMap(([key, inner]) => flat(inner, `${path}.${key}`));
  const blanks = (text) => (text.match(/\{\w+\}/g) ?? []).sort().join();
  const texts = (file) => new Map(flat(JSON.parse(readFileSync(new URL(file, folder), "utf8")).progress));
  const english = texts("en.json");
  assert.ok(english.size > 70);
  for (const file of readdirSync(folder).filter((name) => name.endsWith(".json"))) {
    const own = texts(file);
    assert.deepEqual([...own.keys()].sort(), [...english.keys()].sort(), file);
    for (const [key, text] of own) assert.equal(blanks(text), blanks(english.get(key)), `${file} ${key}`);
  }
});
