/*
 * Tests for the message of a failed Alboria request.
 *
 * Run with: npm test
 */

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import { accountErrorKey, isGamertagRefused } from "../src/accountErrors.js";
import { SUPPORTED_LOCALES } from "../src/locale.js";

const messages = (code) =>
  JSON.parse(readFileSync(new URL(`../src/locales/${code}.json`, import.meta.url), "utf8")).accountErrors;

test("a refused gamertag has its own message", () => {
  const error = { status: 400, error: "bad_request", reason: "gamertag_refused" };
  assert.equal(accountErrorKey(error), "gamertag_refused");
  assert.equal(isGamertagRefused(error), true);
});

test("any other bad request keeps the general message", () => {
  for (const reason of [undefined, null, "", "email", "GAMERTAG_REFUSED"]) {
    const error = { status: 400, error: "bad_request", reason };
    assert.equal(accountErrorKey(error), "bad_request", `reason ${reason}`);
    assert.equal(isGamertagRefused(error), false);
  }
});

test("the reason counts only in a bad request", () => {
  assert.equal(accountErrorKey({ error: "gamertag_taken", reason: "gamertag_refused" }), "gamertag_taken");
  // As an error code of its own it is not one the service sends.
  assert.equal(accountErrorKey({ error: "gamertag_refused" }), "generic");
});

test("codes with no message, and failures that are not the service's, are generic", () => {
  for (const error of [{ error: "server" }, { error: "toString" }, new Error("x"), null, undefined]) {
    assert.equal(accountErrorKey(error), "generic");
  }
});

test("the message is in every language, apart from the general one", () => {
  for (const { code } of SUPPORTED_LOCALES) {
    const texts = messages(code);
    assert.ok(texts.gamertag_refused?.includes("#"), code);
    assert.notEqual(texts.gamertag_refused, texts.bad_request, code);
  }
});

test("a computer stopped by another account's ban has a message of its own, with its end or without", () => {
  const until = "2027-01-23T09:00:00.000Z";
  assert.equal(accountErrorKey({ status: 403, error: "banned", by: "computer", until }), "banned_computer_until");
  assert.equal(accountErrorKey({ status: 403, error: "banned", by: "computer", until: null }), "banned_computer");
  // The player's own ban, and one of the address, keep the general message.
  assert.equal(accountErrorKey({ status: 403, error: "banned", by: null, until: null }), "banned");
  assert.equal(accountErrorKey({ status: 403, error: "banned", by: "address", until }), "banned");
  assert.equal(accountErrorKey({ error: "bad_code", by: "computer", until }), "bad_code");
});

test("that message is in every language, and only the one with an end has a date", () => {
  for (const { code } of SUPPORTED_LOCALES) {
    const texts = messages(code);
    assert.equal(texts.banned_computer_until?.split("{date}").length, 2, code);
    assert.ok(!texts.banned_computer?.includes("{"), code);
    for (const text of [texts.banned_computer_until, texts.banned_computer]) {
      assert.ok(text?.includes("privacy@alboria.org"), code);
    }
  }
});
