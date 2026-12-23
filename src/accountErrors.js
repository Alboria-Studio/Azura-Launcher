/*
 * Which message a failed Alboria request shows (accountErrors in the locales). Kept apart from
 * account.js, with no DOM, so it can be tested on its own.
 */

/** The error codes the service answers that have their own message. */
const KNOWN_ERRORS = new Set([
  "network",
  "email_taken",
  "no_account",
  "bad_code",
  "code_expired",
  "too_many_requests",
  "disposable_email",
  "email_suppressed",
  "banned",
  "gamertag_taken",
  "mail_failed",
  "bad_request",
  "client_too_old",
  "codes_unavailable",
  "already_verified",
  "no_link",
]);

/**
 * Whether the service refused the gamertag itself: no later try with the same name will do, unlike
 * the other failures. It is a `bad_request` with a reason of its own.
 */
export const isGamertagRefused = (error) => error?.error === "bad_request" && error?.reason === "gamertag_refused";

/** The key of `error`'s message under accountErrors; "generic" for a code without one. */
export const accountErrorKey = (error) => {
  if (isGamertagRefused(error)) return "gamertag_refused";
  return KNOWN_ERRORS.has(error?.error) ? error.error : "generic";
};
