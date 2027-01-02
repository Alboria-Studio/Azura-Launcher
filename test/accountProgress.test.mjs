/*
 * Tests for the account's progress in the interface.
 *
 * Run with: npm test
 */

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";

import { dayText, legalNotice, setupNoticeScreen } from "../src/noticeScreen.js";
import { eraseMode, otherComputers, otherSave, restoreQuestion, rowFor, setupAccountProgress, windowFor } from "../src/accountProgress.js";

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
  // What the service left out by itself has the same window.
  assert.equal(windowFor({ case: "active", corrected: false, notCounted: true }), "corrected");
  assert.equal(windowFor({ case: "active", corrected: true, notCounted: true }), "corrected");
  assert.equal(windowFor({ case: "active", notCounted: true, needsTelling: true }), null);
  // A question goes first.
  assert.equal(windowFor({ case: "unreadable", corrected: true, notCounted: true }), "bad");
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

/** The look of an account with progress, beside a save here that it does not use. */
const beside = (told, more = {}) => ({
  case: "active",
  sending: "saved",
  account: { figures: { level: 62, achievements: 41, savedMs: 2 }, startedMs: 1, startedOn: "Windows" },
  here: { level: null, achievements: 0 },
  other: { level: 47, achievements: 28, savedMs: 1, told },
  ...more,
});

test("the other save here is told until the player knows, after any question", () => {
  assert.equal(windowFor(beside(false)), "other");
  assert.equal(windowFor(beside(true)), null);
  assert.equal(windowFor(beside(false, { other: null })), null);
  assert.equal(windowFor(beside(false, { corrected: true })), "corrected");
  assert.equal(windowFor(beside(false, { case: "join" })), "join");
  // Told or not, it can be looked at while it is there, but not before the notice of what is sent.
  assert.ok(otherSave(beside(true)) && otherSave(beside(false)));
  for (const look of [null, beside(true, { needsTelling: true }), beside(true, { case: "unknown" }), beside(true, { account: null })]) {
    assert.equal(otherSave(look), null);
  }
});

test("restoring says what does not stay only in a save that goes with the account", () => {
  assert.equal(restoreQuestion({ keepsProgress: true, inAccount: true }), "saves.confirmRestoreAccount");
  for (const status of [null, {}, { keepsProgress: true, inAccount: false }, { keepsProgress: false, inAccount: true }]) {
    assert.equal(restoreQuestion(status), "saves.confirmRestore");
  }
});

/** The windows and rows of the account's progress on a page of its own; `answers` gives each step's look. */
const progressPage = (t, answers) => {
  class Element {
    constructor() {
      Object.assign(this, { children: [], hidden: true, disabled: false, isConnected: true, listeners: {}, dataset: {}, className: "", textContent: "" });
      this.classList = { toggle() {} };
    }
    get lastElementChild() {
      return this.children.at(-1);
    }
    append(...children) {
      this.children.push(...children);
    }
    replaceChildren(...children) {
      this.children = children;
    }
    addEventListener(name, run) {
      this.listeners[name] = run;
    }
    querySelector() {
      return this.children.find((child) => "padBack" in child.dataset) ?? null;
    }
    focus() {
      page.activeElement = this;
    }
  }
  const elements = {};
  const get = (id) => (elements[id] ??= new Element());
  const keys = [];
  const page = {
    activeElement: null,
    getElementById: get,
    createElement: () => new Element(),
    querySelectorAll: () => [get("progress-window")],
    addEventListener: (name, run) => keys.push(run),
  };
  const before = [globalThis.document, globalThis.MutationObserver, console.warn, console.info];
  globalThis.document = page;
  globalThis.MutationObserver = class {
    observe() {}
  };
  console.warn = console.info = () => {};
  t.after(() => ([globalThis.document, globalThis.MutationObserver, console.warn, console.info] = before));
  const seen = { steps: [], shown: [], played: 0, toasts: [] };
  const state = { account: "alboria", saveStatus: { keepsProgress: true, inAccount: true }, userName: "Anya" };
  const ready = { now: true };
  const progress = setupAccountProgress({
    state,
    t: (key) => key,
    toast: (text) => seen.toasts.push(text),
    formatWhen: String,
    formatDay: String,
    formatNumber: String,
    look: async (step, shown) => {
      seen.steps.push(step);
      if (shown) seen.shown.push(shown);
      const answer = answers[step]();
      if (answer.error) throw answer;
      return answer;
    },
    account: async () => ({ devices: [] }),
    playOther: () => seen.played++,
    refresh: async () => {},
    ready: () => ready.now,
    showBackups() {},
    notices: { announce() {}, withdraw() {} },
    readNotice() {},
    write() {},
    errorText: (error) => error.error,
  });
  return {
    progress,
    seen,
    ready,
    open: () => !get("progress-window").hidden,
    title: () => get("progress-title").textContent,
    row: () => !get("other-save-row").hidden,
    rowButton: get("other-save-button"),
    press: (text) => get("progress-actions").children.find((button) => button.textContent === text).listeners.click(),
    /** Ticks the box of the window on screen. */
    tick: () => {
      const input = get("progress-body").children.flatMap((part) => part.children).find((part) => part.type === "checkbox");
      input.checked = true;
      input.listeners.change();
    },
    texts: () => get("progress-body").children.map((part) => part.textContent),
    focused: () => page.activeElement?.textContent,
    escape: () => keys.forEach((run) => run({ key: "Escape", preventDefault() {} })),
    back: () => get("progress-window").listeners["pad-back"](),
  };
};
const PLAY = "progress.other.play";
const GO_ON = "progress.notice.yes";

test("the other save is told once, and its row stays to see both again", async (t) => {
  let told = false;
  const page = progressPage(t, { look: () => beside(told), sawOther: () => beside((told = true)) });
  await page.progress.read();
  assert.deepEqual([page.open(), page.title(), page.focused(), page.row()], [true, "progress.other.window", GO_ON, true]);
  await page.press(GO_ON);
  assert.deepEqual([page.open(), page.row(), page.seen.steps], [false, true, ["look", "sawOther"]]);
  // Another player, or the launcher opened again: it does not come back by itself.
  page.progress.forget();
  assert.equal(page.row(), false);
  await page.progress.read();
  assert.deepEqual([page.open(), page.row()], [false, true]);
  // Seen again from the row, a new look does not close it, and Continue asks nothing of the service.
  page.rowButton.listeners.click();
  await page.progress.read();
  assert.equal(page.open(), true);
  await page.press(GO_ON);
  assert.deepEqual([page.open(), page.seen.steps.filter((step) => step === "sawOther").length], [false, 1]);
});

test("what was taken off says who did it, the team's first, and is told once", async (t) => {
  const [team, system] = ["progress.corrected", "progress.notCounted"];
  for (const [corrected, notCounted, texts] of [[true, false, [team]], [false, true, [system]], [true, true, [team, system]]]) {
    let told = false;
    const look = () => beside(true, { corrected: corrected && !told, notCounted: notCounted && !told });
    const page = progressPage(t, { look, sawCorrection: () => ((told = true), look()) });
    await page.progress.read();
    assert.deepEqual([page.open(), page.title(), page.texts(), page.focused()], [true, "progress.row.title", texts, GO_ON]);
    await page.press(GO_ON);
    assert.deepEqual([page.open(), page.seen.steps], [false, ["look", "sawCorrection"]]);
    page.progress.forget();
    await page.progress.read();
    assert.equal(page.open(), false);
  }
});

test("the window on screen also says what a later look adds, since Continue tells all of it", async (t) => {
  let notCounted = false;
  const page = progressPage(t, { look: () => beside(true, { corrected: true, notCounted }) });
  await page.progress.read();
  assert.deepEqual(page.texts(), ["progress.corrected"]);
  notCounted = true;
  await page.progress.read();
  assert.deepEqual([page.open(), page.texts()], [true, ["progress.corrected", "progress.notCounted"]]);
});

test("a first save that is not all counted says so right after it was chosen", async (t) => {
  for (const notCounted of [true, false]) {
    let told = false;
    const figures = { level: 47, chapters: { done: 21, total: 31 }, achievements: 28 };
    const after = () => beside(true, { notCounted: notCounted && !told });
    const page = progressPage(t, {
      look: () => ({ case: "choose", account: null, here: figures }),
      choose: after,
      sawCorrection: () => ((told = true), after()),
    });
    await page.progress.read();
    await page.press("progress.choose.yes");
    page.tick();
    await page.press("progress.confirm.yes");
    assert.deepEqual(page.seen.toasts, ["progress.confirm.done"]);
    assert.equal(page.open(), notCounted);
    if (!notCounted) continue;
    assert.deepEqual(page.texts(), ["progress.notCounted"]);
    await page.press(GO_ON);
    assert.deepEqual([page.open(), page.seen.steps], [false, ["look", "choose", "sawCorrection"]]);
  }
});

test("Continue tells only what the window showed, and what came after is shown next", async (t) => {
  const looks = [["a/1"], ["a/2"], []].map((takenOff) => beside(true, { notCounted: takenOff.length > 0, takenOff }));
  const page = progressPage(t, { look: () => looks.shift(), sawCorrection: () => looks.shift() });
  await page.progress.read();
  await page.press(GO_ON);
  assert.deepEqual([page.open(), page.seen.shown], [true, [["a/1"]]]);
  await page.press(GO_ON);
  assert.deepEqual([page.open(), page.seen.shown], [false, [["a/1"], ["a/2"]]]);
});

test("whole sends and values left out of others are one window with one text, told together", async (t) => {
  const takenOff = ["a/1", "left_out:a/2"];
  const page = progressPage(t, { look: () => beside(true, { notCounted: true, takenOff }), sawCorrection: () => beside(true, { takenOff: [] }) });
  await page.progress.read();
  assert.deepEqual([page.open(), page.texts()], [true, ["progress.notCounted"]]);
  await page.press(GO_ON);
  assert.deepEqual([page.open(), page.seen.shown], [false, [takenOff]]);
});

test("what is not counted is said in general, in every language", () => {
  const folder = new URL("../src/locales/", import.meta.url);
  const files = readdirSync(folder).filter((name) => name.endsWith(".json"));
  assert.equal(files.length, 13);
  for (const name of files) {
    const { progress } = JSON.parse(readFileSync(new URL(name, folder), "utf8"));
    // The word for the level is the one of the save's figures.
    assert.ok(progress.notCounted && !progress.notCounted.toLowerCase().includes(progress.level.toLowerCase()), name);
    assert.ok(!/[—–]/.test(progress.notCounted), name);
  }
  const { progress } = JSON.parse(readFileSync(new URL("es.json", folder), "utf8"));
  assert.equal(
    progress.notCounted,
    "Parte del progreso de su cuenta no se ha contado porque no se puede conseguir jugando. Es posible que vea menos progreso que antes. Si cree que es un error, puede reclamar.",
  );
});

test("the row says nothing when it is not known whether something waits", () => {
  assert.equal(rowFor(beside(true, { sending: null }), null), null);
  assert.equal(rowFor(beside(true, { sending: "saved", notCounted: true }), null).text, "savedText");
  assert.equal(rowFor(beside(true, { sending: "waiting", notCounted: true }), null).text, "waitingText");
});

test("Escape and a controller's Back put the other save off until the launcher opens again", async (t) => {
  for (const leave of ["escape", "back"]) {
    const page = progressPage(t, { look: () => beside(false) });
    await page.progress.read();
    page[leave]();
    await page.progress.read();
    assert.deepEqual([page.open(), page.row(), page.seen.steps], [false, true, ["look", "look"]], leave);
    page.progress.forget();
    await page.progress.read();
    assert.equal(page.open(), true, leave);
  }
});

test("the button plays the other save and asks nothing of the service", async (t) => {
  for (const told of [false, true]) {
    const page = progressPage(t, { look: () => beside(told) });
    await page.progress.read();
    if (told) page.rowButton.listeners.click();
    page.press(PLAY);
    assert.deepEqual([page.open(), page.seen.played, page.seen.steps], [false, 1, ["look"]]);
  }
});

test("the window and the row go when that save goes, and wait while the game runs", async (t) => {
  let other = beside(false);
  const page = progressPage(t, { look: () => other });
  page.ready.now = false;
  await page.progress.read();
  assert.deepEqual([page.open(), page.row()], [false, false]);
  page.ready.now = true;
  await page.progress.read();
  assert.equal(page.open(), true);
  // The game starts: the window closes and the row's button waits.
  page.ready.now = false;
  page.progress.render();
  assert.deepEqual([page.open(), page.row(), page.rowButton.disabled], [false, true, true]);
  page.ready.now = true;
  page.progress.render();
  assert.equal(page.rowButton.disabled, false);
  page.rowButton.listeners.click();
  other = beside(false, { other: null });
  await page.progress.read();
  assert.deepEqual([page.open(), page.row()], [false, false]);
});

test("the other save is told when the first answer comes late", async (t) => {
  let answer = NETWORK;
  const page = progressPage(t, { look: () => answer });
  await page.progress.read();
  assert.deepEqual([page.open(), page.row()], [false, false]);
  answer = beside(false);
  await page.progress.read();
  assert.deepEqual([page.open(), page.row()], [true, true]);
});

test("a Continue that does not reach the service leaves the window, and Escape closes it", async (t) => {
  const page = progressPage(t, { look: () => beside(false), sawOther: () => NETWORK });
  await page.progress.read();
  await page.press(GO_ON);
  assert.deepEqual([page.open(), page.seen.toasts], [true, ["network"]]);
  page.escape();
  assert.equal(page.open(), false);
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
