import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import test from "node:test";
import { prepareLine, prepareShown, READING_SHARE, spaceToFree, wholePercent } from "../src/prepareLine.js";

const view = (state, more = {}) => ({ state, reason: null, done: 0, total: 0, ...more });

test("nothing to say, no line", () => {
  assert.equal(prepareLine(view("hidden")), null);
  assert.equal(prepareLine(view("something new")), null);
});

test("reading and preparing are one bar that never goes back", () => {
  let place = 0;
  const steps = [
    view("reading"),
    view("reading", { done: 50, total: 100 }),
    view("reading", { done: 100, total: 100 }),
    view("preparing", { done: 0, total: 900 }),
    view("paused", { reason: "asked", done: 1, total: 900 }),
    view("preparing", { done: 450, total: 900 }),
    // More work was found.
    view("preparing", { done: 450, total: 2000 }),
    view("preparing", { done: 2000, total: 2000 }),
  ];
  const seen = steps.map((step) => (place = prepareLine(step, place).bar));
  assert.deepEqual([...seen].sort((a, b) => a - b), seen);
  assert.equal(seen[2], READING_SHARE);
  assert.equal(seen[4], READING_SHARE);
  assert.equal(seen.at(-1), 1);
});

test("each pause says why and what can be done", () => {
  const button = (reason) => prepareLine(view("paused", { reason })).button;
  assert.equal(button("asked"), "resume");
  assert.equal(button("battery"), "resumeNow");
  assert.equal(button("low_power"), "resumeNow");
  assert.equal(button("heat"), null);
  assert.equal(button("a reason of a later version"), "resume");
  assert.notEqual(prepareLine(view("paused", { reason: "battery" })).text, prepareLine(view("paused", { reason: "low_power" })).text);
});

test("the end has no bar, and only a failure has a button", () => {
  for (const [state, button] of [["done", null], ["failed", "retry"], ["noSpace", "retry"]]) {
    const line = prepareLine(view(state), 0.7);
    assert.equal(line.bar, null);
    assert.equal(line.button, button);
  }
});

test("nothing of it shows where the game cannot prepare its shaders, as on Windows and Linux", () => {
  const now = { supported: true, on: true, game: "idle", view: view("preparing"), place: 0 };
  assert.equal(prepareShown(now).setting, true);
  assert.equal(prepareShown(now).line.look, "work");
  for (const state of ["reading", "preparing", "paused", "done", "failed", "noSpace"]) {
    assert.deepEqual(prepareShown({ ...now, supported: false, view: view(state) }), { setting: false, line: null });
  }
  // The setting stays where it can be turned on again.
  assert.deepEqual(prepareShown({ ...now, on: false }), { setting: true, line: null });
  assert.deepEqual(prepareShown({ ...now, game: "running" }), { setting: true, line: null });
  assert.deepEqual(prepareShown({ ...now, view: null }), { setting: true, line: null });
});

test("percent and space round to the safe side", () => {
  assert.equal(wholePercent(0.999), 0.99);
  assert.equal(wholePercent(0.29), 0.29);
  assert.equal(wholePercent(1), 1);
  assert.equal(spaceToFree(1_210_000_000, "en"), "1.3 GB");
  assert.equal(spaceToFree(2_000_000_000, "en"), "2 GB");
  assert.equal(spaceToFree(1, "en"), "0.1 GB");
});

test("every language has every text of the line", () => {
  const states = ["reading", "done", "failed", "noSpace"].map((state) => view(state));
  const pauses = ["asked", "battery", "low_power", "heat"].map((reason) => view("paused", { reason }));
  const lines = [...states, ...pauses].map((each) => prepareLine(each));
  const keys = new Set(lines.flatMap(({ title, text, button }) => [title, text, ...(button ? [`prepare.${button}`] : [])]));
  const folder = new URL("../src/locales/", import.meta.url);
  for (const file of readdirSync(folder)) {
    const texts = JSON.parse(readFileSync(new URL(file, folder), "utf8"));
    for (const key of keys) assert.ok(texts.prepare[key.split(".")[1]], `${file}: ${key}`);
    assert.ok(texts.prepare.noSpaceText.includes("{size}"), file);
  }
});
