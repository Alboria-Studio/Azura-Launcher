/*
 * The hand-over to the Alboria app (macOS only; the native side is src-tauri/src/handover/).
 *
 * The native side decides everything and tells this page one view (platform.js handoverCheck):
 * - offer: the explanation, with Install and, before its date, Later; from its date the hand-over
 *   starts by itself, still showing its screens;
 * - working: the launcher's own part, with its steps and the download's bar;
 * - waiting: the app has it. A player signed in to Alboria gets the account's "Approve a browser"
 *   dialog, where they type the code the app shows; a local player signs in or creates an account
 *   in the app;
 * - done: the app has everything, and the launcher moves itself to the Trash and quits;
 * - failed, with a code, which says what failed and offers the diagnostic file.
 *
 * Nothing shows while the view is none, which is always the case until our server opens it. main.js
 * sets this up on macOS only.
 */

import { handoverCheck, handoverDismiss, handoverStart, onHandover } from "./platform.js";

/** The launcher's steps in order, as the native side names them (handover/mod.rs Phase). */
const PHASES = ["check", "download", "verify", "install", "open"];
/** Failure codes with a message of their own (contract section 7); others use the general one. */
const KNOWN_FAILURES = [
  "signal_invalid",
  "download_failed",
  "checksum_mismatch",
  "signature_invalid",
  "install_failed",
  "app_not_started",
  "export_invalid",
  "sign_in_failed",
  "timeout",
  "cancelled",
  "app_too_old",
  "macos_too_old",
  "offline",
  "game_running",
];
/** While open, how often the page asks again (the native side reads the signal at most daily). */
const RECHECK_MS = 6 * 60 * 60_000;

/**
 * Sets up the hand-over screens. `account()` is the account the player chose ("alboria" or
 * "local"); `openApprove()` opens the account's "Approve a browser" dialog; `openDiagnostics()`
 * takes the player to the diagnostic file; `formatDate(date)` writes a `YYYY-MM-DD` date in the
 * player's language. Returns `{ start, render }`: `start` asks the native side once the start's
 * update check has ended, and `render` redraws in a new language.
 */
export const setupHandover = ({ t, account, openApprove, openDiagnostics, formatDate }) => {
  const $ = (id) => document.getElementById(id);
  const screen = $("handover");
  let view = { kind: "none" };
  // The approve dialog opens by itself once per wait.
  let approveOpened = false;
  let starting = false;

  const signedIn = () => account() === "alboria";

  const showPart = (part) => {
    for (const element of screen.querySelectorAll("[data-handover]")) element.hidden = element.dataset.handover !== part;
  };

  const setBubble = (key) => {
    $("handover-bubble").textContent = t(key);
  };

  const setBar = (bar, fraction) => {
    bar.hidden = fraction === null;
    bar.firstElementChild.style.width = `${Math.round(Math.min(1, Math.max(0, fraction ?? 0)) * 100)}%`;
  };

  const renderOffer = () => {
    setBubble("handover.bubble");
    // What comes along: the account line depends on whether the player is signed in.
    const items = [signedIn() ? "accountSignedIn" : "accountLocal", "settings", "checked", "stays"];
    $("handover-kept").replaceChildren(
      ...items.map((item) => {
        const li = document.createElement("li");
        li.textContent = t(`handover.${item}`);
        if (item === "stays") li.classList.add("is-stays");
        return li;
      }),
    );
    $("handover-later").hidden = view.automatic;
    $("handover-when").textContent = view.automatic
      ? t("handover.automaticNow")
      : view.automaticFrom
        ? t("handover.automaticFrom", { date: formatDate(view.automaticFrom) })
        : t("handover.laterNote");
    showPart("offer");
  };

  const renderWorking = () => {
    setBubble("handover.bubbleWorking");
    const now = PHASES.indexOf(view.phase);
    $("handover-steps").replaceChildren(
      ...PHASES.map((phase, index) => {
        const li = document.createElement("li");
        li.textContent = t(`handover.phase.${phase}`);
        if (index < now) li.classList.add("is-done");
        if (index === now) li.classList.add("is-now");
        return li;
      }),
    );
    const downloading = view.phase === "download" && view.total > 0;
    setBar($("handover-bar"), downloading ? view.downloaded / view.total : null);
    $("handover-bar-text").textContent = downloading
      ? t("handover.downloaded", { done: Math.round(view.downloaded / 1e6), total: Math.round(view.total / 1e6) })
      : "";
    showPart("working");
  };

  const renderWaiting = () => {
    setBubble(signedIn() ? "handover.bubbleCode" : "handover.bubbleWaiting");
    $("handover-waiting-text").textContent = t(signedIn() ? "handover.waitingCode" : "handover.waitingLocal");
    $("handover-approve").hidden = !signedIn();
    showPart("waiting");
    // The app signs in through the dialog the launcher already has: it opens by itself, once.
    if (signedIn() && !approveOpened) {
      approveOpened = true;
      openApprove();
    }
  };

  const renderDone = () => {
    setBubble("handover.bubbleDone");
    showPart("done");
  };

  const renderFailed = () => {
    setBubble("handover.bubbleFailed");
    const code = KNOWN_FAILURES.includes(view.code) ? view.code : "other";
    $("handover-failed-text").textContent = t(`handover.failure.${code}`);
    showPart("failed");
  };

  const render = () => {
    screen.hidden = view.kind === "none";
    if (view.kind === "offer") renderOffer();
    else if (view.kind === "working") renderWorking();
    else if (view.kind === "waiting") renderWaiting();
    else if (view.kind === "done") renderDone();
    else if (view.kind === "failed") renderFailed();
  };

  const show = (next) => {
    if (!next) return;
    const before = view.kind;
    view = next;
    if (view.kind !== "waiting") approveOpened = false;
    if (before !== view.kind) console.info(`Hand-over: ${view.kind}${view.code ? `, ${view.code}` : ""}.`);
    render();
    // From its date the hand-over starts by itself, still showing its screens.
    if (view.kind === "offer" && view.automatic) start();
  };

  const start = async () => {
    if (starting || (view.kind !== "offer" && view.kind !== "failed")) return;
    starting = true;
    try {
      await handoverStart();
    } catch (error) {
      // A hand-over already under way goes on, and its own views follow.
      if (error?.code === "busy") console.info("Hand-over: already under way.");
      else show({ kind: "failed", code: error?.code ?? "other", message: error?.message ?? String(error) });
    } finally {
      starting = false;
    }
  };

  const close = () => {
    view = { kind: "none" };
    render();
    handoverDismiss();
  };

  $("handover-go").addEventListener("click", start);
  $("handover-retry").addEventListener("click", start);
  $("handover-later").addEventListener("click", () => {
    console.info("Hand-over put off until the next start.");
    close();
  });
  $("handover-failed-close").addEventListener("click", close);
  $("handover-approve").addEventListener("click", () => openApprove());
  $("handover-diagnostic").addEventListener("click", () => {
    close();
    openDiagnostics();
  });

  onHandover(show);

  return {
    /** Asks the native side what to show, now and from time to time while the launcher is open. */
    start: () => {
      const ask = () => handoverCheck().then(show, (error) => console.warn("The hand-over check failed:", error));
      ask();
      setInterval(() => {
        if (view.kind === "none") ask();
      }, RECHECK_MS);
    },
    render,
  };
};
