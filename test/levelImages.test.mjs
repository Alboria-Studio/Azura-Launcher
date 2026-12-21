/*
 * Tests for when the launcher may start the level images' upscale.
 *
 * Run with: npm test
 */

import { test } from "node:test";
import assert from "node:assert/strict";

import { levelImagesDue, levelImagesHold } from "../src/levelImages.js";

/** Everything ready: a current runtime, the game closed, nothing else under way. */
const ready = {
  status: "idle",
  game: "idle",
  runtime: { installed: true, buildFound: true, updateAvailable: false },
  installingRuntime: false,
  updatePreparing: false,
};

test("a current runtime with nothing under way starts the upscale", () => {
  assert.equal(levelImagesHold(ready), null);
});

test("an update's Game step holds the upscale back", () => {
  // The case of a launcher just updated: the hidden window's start must not run the old runtime.
  const now = { ...ready, updatePreparing: true, runtime: { installed: true, buildFound: true, updateAvailable: true } };
  assert.equal(levelImagesHold(now), "the update is preparing the game");
  // Even when the runtime already reads as current (a relink that finished): the step waits for update-done.
  assert.equal(levelImagesHold({ ...ready, updatePreparing: true }), "the update is preparing the game");
});

test("a runtime older than the launcher's holds the upscale back", () => {
  // A failed Game step leaves the old runtime, which may start the game instead of exporting.
  const now = { ...ready, runtime: { installed: true, buildFound: true, updateAvailable: true } };
  assert.equal(levelImagesHold(now), "the runtime is older than the launcher's");
});

test("a runtime install under way holds the upscale back", () => {
  assert.equal(levelImagesHold({ ...ready, installingRuntime: true }), "the runtime is being installed");
});

test("a missing runtime holds the upscale back", () => {
  const now = { ...ready, runtime: { installed: false, buildFound: true, updateAvailable: true } };
  assert.equal(levelImagesHold(now), "the runtime is not installed");
});

test("the game open or a step already running holds it back", () => {
  assert.equal(levelImagesHold({ ...ready, game: "running" }), "the game is open");
  assert.equal(levelImagesHold({ ...ready, game: "starting" }), "the game is open");
  assert.equal(levelImagesHold({ ...ready, status: "running" }), "already running");
});

test("the upscale is due with no picture made yet, or when one is pending", () => {
  assert.equal(levelImagesDue({ available: true, made: 0 }, false), true);
  assert.equal(levelImagesDue({ available: true, made: 40 }, true), true);
  assert.equal(levelImagesDue({ available: true, made: 40 }, false), false);
});

test("without the upscaler the upscale is never due", () => {
  assert.equal(levelImagesDue({ available: false, made: 0 }, true), false);
});
