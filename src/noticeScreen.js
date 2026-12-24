/*
 * The general screen that tells the player something they have to know before going on: what Azura sends
 * of the progress in an account (accountProgress.js), and a change of Alboria's terms or privacy notice
 * (setupLegalNotice). One is shown at a time, and each keeps its own record: closing one says nothing of
 * the other.
 *
 * Only Continue counts as having seen it. Escape, a controller's Back and a Continue that fails put it
 * off until the launcher opens again, and nothing here stops the player from playing.
 *
 * `ask` shows a notice at once and waits for the answer, for what has to be said before going on now.
 */

/** How often the terms and the privacy notice are looked at again while the launcher is open. */
const LEGAL_CHECK_MS = 30 * 60 * 1000;

/**
 * Wires the screen. `ready()` says whether it can show now (the game closed). Returns `{ announce,
 * withdraw, ask, render }`. A notice is `{ id, title, text, links: [{ label, open }], done }`, where the
 * texts are functions, so that they follow the language, and `done()` records that it was seen.
 */
export const setupNoticeScreen = ({ t, toast, ready, errorText }) => {
  const $ = (id) => document.getElementById(id);
  const box = $("notice-window");
  const waiting = new Map();
  const putOff = new Set();
  let shown = null;
  let busy = false;

  /** Whether another window is over the launcher. What's new waits under this one. */
  const covered = () => [...document.querySelectorAll("[data-modal]")].some((modal) => !modal.hidden && modal !== box && modal.id !== "release-notes");

  const button = (label, className, onClick) => {
    const element = document.createElement("button");
    element.type = "button";
    element.className = `btn ${className}`.trim();
    element.textContent = label;
    element.disabled = busy;
    element.addEventListener("click", onClick);
    return element;
  };

  const draw = () => {
    box.hidden = !shown;
    if (!shown) return;
    $("notice-title").textContent = shown.title();
    $("notice-body").replaceChildren(
      ...shown.text().map((text) => Object.assign(document.createElement("p"), { className: "progress-text", textContent: text })),
    );
    $("notice-actions").replaceChildren(
      ...shown.links().map(({ label, open }) => button(label, "", open)),
      button(t("progress.notice.yes"), "btn-primary", accept),
    );
  };

  /** Shows the first notice that waits, with nothing over it. */
  const next = () => {
    // A question is asked by what is about to happen, and it is answered whatever changes meanwhile.
    if (shown && !shown.dismissed && !busy && !ready()) shown = null;
    else if (!shown && ready() && !covered()) shown = [...waiting.values()].find((notice) => !putOff.has(notice.id)) ?? null;
    else return;
    draw();
    if (shown) $("notice-actions").lastElementChild.focus();
  };

  const accept = async () => {
    if (busy) return;
    const notice = shown;
    busy = true;
    draw();
    try {
      await notice.done();
      waiting.delete(notice.id);
    } catch (error) {
      console.warn(`The notice "${notice.id}" could not be recorded as seen:`, error?.error ?? error);
      putOff.add(notice.id);
      toast(errorText(error));
    }
    shown = null;
    busy = false;
    draw();
    next();
  };

  /** Closes the notice without having seen it. */
  const dismiss = () => {
    if (!shown || busy) return;
    const notice = shown;
    shown = null;
    if (notice.dismissed) notice.dismissed();
    else putOff.add(notice.id);
    draw();
    next();
  };

  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || event.defaultPrevented || !shown || busy) return;
    event.preventDefault();
    dismiss();
  });
  // A controller's Back, in a window that has no button for it (gamepadNav.js).
  box.addEventListener("pad-back", dismiss);
  const watcher = new MutationObserver(next);
  for (const modal of document.querySelectorAll("[data-modal]")) {
    if (modal !== box) watcher.observe(modal, { attributes: true, attributeFilter: ["hidden"] });
  }

  return {
    announce: (notice) => {
      waiting.set(notice.id, notice);
      next();
    },
    /** The notice `id` is no longer for who plays now. */
    withdraw: (id) => {
      waiting.delete(id);
      putOff.delete(id);
      if (shown?.id !== id || busy) return;
      shown = null;
      draw();
      next();
    },
    /** Shows `{ title, text }` over anything else: true once the player goes on, false when they do not. */
    ask: (question) =>
      new Promise((resolve) => {
        shown = { id: "question", links: () => [], ...question, done: async () => resolve(true), dismissed: () => resolve(false) };
        draw();
        $("notice-actions").lastElementChild.focus();
      }),
    /** The game opened or closed, or the language changed. */
    render: () => {
      next();
      if (shown && !busy) draw();
    },
  };
};

/** `when` as a long date in the language `locale`. A day alone (`YYYY-MM-DD`) is that day everywhere. */
export const dayText = (when, locale) => {
  const zone = /^\d{4}-\d{2}-\d{2}$/.test(when) ? { timeZone: "UTC" } : {};
  return new Intl.DateTimeFormat(locale, { dateStyle: "long", ...zone }).format(new Date(when));
};

/** What the notice about the `texts` that changed says: { title, text, links }, `today` being YYYY-MM-DD. */
export const legalNotice = (texts, today, { t, formatDay, openPage }) => {
  const labels = { privacy: () => t("progress.notice.read"), terms: () => t("legal.readTerms") };
  const later = texts.filter((text) => text.appliesFrom > today);
  return {
    title: () => t("legal.title"),
    text: () => [t("legal.text"), ...later.map((text) => t(`legal.${text.document}`, { date: formatDay(text.appliesFrom) }))],
    links: () => texts.map(({ document }) => ({ label: labels[document](), open: () => openPage(document) })),
  };
};

/**
 * Announces a change of the terms or the privacy notice, with an account or without one. `changes()` gives
 * the texts newer than the last ones this computer showed, and `seen(texts)` records them. When they
 * cannot be read nothing shows, and they are looked at again later.
 */
export const setupLegalNotice = ({ screen, changes, seen, t, formatDay, openPage }) => {
  const check = async () => {
    try {
      const texts = await changes();
      if (!texts.length) return;
      const today = new Date().toISOString().slice(0, 10);
      screen.announce({ id: "legal", ...legalNotice(texts, today, { t, formatDay, openPage }), done: () => seen(texts) });
    } catch (error) {
      console.info("Whether the terms changed could not be read:", error?.error ?? error);
    }
  };
  setInterval(check, LEGAL_CHECK_MS);
  return check();
};
