/*
 * What the Play page's line about the preparation of the shaders says (prepare.rs). Kept apart from
 * main.js so it can be tested without a window.
 *
 * Reading the lists of what to prepare and preparing it are one piece of work to the player: one bar
 * and the same words, though the runtime counts each on its own.
 */

/** The part of the bar that reading takes. Preparing, which takes most of the time, has the rest. */
export const READING_SHARE = 0.2;

/** Texts and button of each reason to be paused; one this launcher does not know reads as `asked`. */
const PAUSES = {
  asked: { title: "prepare.paused", text: "prepare.pausedText", button: "resume" },
  battery: { title: "prepare.battery", text: "prepare.batteryText", button: "resumeNow" },
  low_power: { title: "prepare.battery", text: "prepare.lowPowerText", button: "resumeNow" },
  // It goes on by itself in a moment, and pressing on would only heat the computer more.
  heat: { title: "prepare.heat", text: "prepare.heatText", button: null },
};

const fraction = ({ done, total }) => (total > 0 ? Math.min(1, done / total) : 0);

/**
 * What the line shows, or null when there is no line.
 *
 * @param {{ state: string, reason: string | null, done: number, total: number }} view
 *   What prepare.rs sends.
 * @param {number} before  The bar's place until now (0 to 1): it never goes back.
 * @returns {null | { look: "work" | "still" | "done" | "failed", title: string, text: string,
 *   button: null | "pause" | "resume" | "resumeNow" | "retry", bar: number | null }}
 *   Translation keys, the button's action, and the bar's place, null for none.
 */
export const prepareLine = (view, before = 0) => {
  switch (view.state) {
    case "reading":
    case "preparing": {
      const place = view.state === "reading" ? fraction(view) * READING_SHARE : READING_SHARE + fraction(view) * (1 - READING_SHARE);
      return { look: "work", title: "prepare.working", text: "prepare.workingText", button: "pause", bar: Math.max(before, place) };
    }
    case "paused":
      // It stands where it was: the counts do not say which of the two they are of.
      return { look: "still", ...(PAUSES[view.reason] ?? PAUSES.asked), bar: before };
    case "done":
      return { look: "done", title: "prepare.done", text: "prepare.doneText", button: null, bar: null };
    case "failed":
      return { look: "failed", title: "prepare.failed", text: "prepare.failedText", button: "retry", bar: null };
    case "noSpace":
      return { look: "failed", title: "prepare.noSpace", text: "prepare.noSpaceText", button: "retry", bar: null };
    default:
      return null;
  }
};

/**
 * What is shown of the preparation at all.
 *
 * @param {object} now
 * @param {boolean} now.supported  Whether the installed game can: false on Windows and Linux.
 * @param {boolean} now.on  The player's setting.
 * @param {string} now.game  The game's state: "idle", or anything else while it starts or runs.
 * @param {object | null} now.view  What prepare.rs last sent.
 * @param {number} now.place  The bar's place until now.
 * @returns {{ setting: boolean, line: ReturnType<typeof prepareLine> }}
 */
export const prepareShown = ({ supported, on, game, view, place }) => ({
  setting: supported,
  line: supported && on && game === "idle" && view ? prepareLine(view, place) : null,
});

/**
 * The bar's place in whole percent, rounded down so that 100 % means finished.
 *
 * @param {number} place  From 0 to 1.
 */
export const wholePercent = (place) => Math.floor(place * 100 + 1e-9) / 100;

/**
 * "1,3 GB": how much to free on the disk. In the units macOS counts the disk with (1 GB is a
 * thousand million bytes) and rounded up, so that freeing what it says is enough.
 */
export const spaceToFree = (bytes, locale) =>
  new Intl.NumberFormat(locale, { style: "unit", unit: "gigabyte", unitDisplay: "short", maximumFractionDigits: 1 }).format(
    Math.max(1, Math.ceil(bytes / 1e8)) / 10,
  );
