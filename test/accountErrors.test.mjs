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
  // Who is creating an account is not told that theirs is fine; who is adding a computer is.
  const computer = { status: 403, error: "banned", by: "computer", until };
  assert.equal(accountErrorKey(computer, "create"), "banned_computer_new_until");
  assert.equal(accountErrorKey({ ...computer, until: null }, "create"), "banned_computer_new");
  assert.equal(accountErrorKey(computer, "signin"), "banned_computer_until");
  // The player's own ban keeps the general message.
  assert.equal(accountErrorKey({ status: 403, error: "banned", by: null, until: null }, "create"), "banned");
  assert.equal(accountErrorKey({ status: 403, error: "banned", by: null, until: null }), "banned");
  assert.equal(accountErrorKey({ error: "bad_code", by: "computer", until }), "bad_code");
});

test("a connection stopped by another account's ban has a message only where accounts and computers are added", () => {
  const address = { status: 403, error: "banned", by: "address", until: "2027-01-23T09:00:00.000Z" };
  assert.equal(accountErrorKey(address, "create"), "banned_address");
  assert.equal(accountErrorKey(address, "signin"), "banned_address");
  assert.equal(accountErrorKey(address), "banned");
  // Its message has a date, so an answer without one keeps the general message.
  assert.equal(accountErrorKey({ ...address, until: null }, "create"), "banned");
});

test("those messages are in every language, and only the ones with an end have a date", () => {
  for (const { code } of SUPPORTED_LOCALES) {
    const texts = messages(code);
    const dated = [texts.banned_computer_until, texts.banned_computer_new_until, texts.banned_address];
    const permanent = [texts.banned_computer, texts.banned_computer_new];
    for (const text of dated) assert.equal(text?.split("{date}").length, 2, code);
    for (const text of permanent) assert.ok(text && !text.includes("{"), code);
    for (const text of [...dated, ...permanent]) assert.ok(text.includes("privacy@alboria.org"), code);
    // Without an account the message is the same one, less the sentence about it.
    assert.ok(texts.banned_computer_new.length < texts.banned_computer.length, code);
  }
});
