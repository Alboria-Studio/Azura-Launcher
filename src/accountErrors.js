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

/**
 * Whether the service refused this computer because of another account's ban: the player's own account is
 * fine. It is a `banned` that says `by: "computer"`; `until` is when that ban ends, null when it does not.
 */
const isComputerBanned = (error) => error?.error === "banned" && error?.by === "computer";

/**
 * Whether the service takes no new accounts or computers from this connection, because of another account's
 * ban: a `banned` that says `by: "address"`. Such a ban always has an end.
 */
const isAddressBanned = (error) => error?.error === "banned" && error?.by === "address" && Boolean(error?.until);

/**
 * The key of `error`'s message under accountErrors; "generic" for a code without one. `joining` says what
 * the player was doing when it came: "create" for a new account, "signin" for this computer joining one
 * they have, null for anything else.
 */
export const accountErrorKey = (error, joining = null) => {
  if (isGamertagRefused(error)) return "gamertag_refused";
  if (isComputerBanned(error)) {
    // Who has no account yet is not told that theirs is fine.
    const key = joining === "create" ? "banned_computer_new" : "banned_computer";
    return error.until ? `${key}_until` : key;
  }
  if (joining && isAddressBanned(error)) return "banned_address";
  return KNOWN_ERRORS.has(error?.error) ? error.error : "generic";
};
