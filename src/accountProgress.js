/*
 * The account's progress in the interface: which window asks the player something, the state row in
 * Saves with the dot in the menu, and what "Erase all progress" does.
 *
 * The native side (account_save.rs) says how the account's progress and the save here are, as a
 * `look`: { case, account, here, sending, trouble, startedEmpty, needsTelling, corrected, notCounted,
 * takenOff, canLeave, other, saveChanged }. This file only shows it and sends back what the player chose. Before anything else
 * comes the notice of what is sent (`needsTelling`), on the general screen (noticeScreen.js): the
 * native side sends nothing until it is closed with Continue. Without a look (no answer, the game running,
 * a runtime that does not keep the account's progress) there is nothing to ask, so no window opens and
 * nothing can be chosen.
 */

/** Gears of War 3's title ID, as an account's devices report their game. */
const TITLE_ID = "4D5308AB";

/** How many of the account's other computers the window lists; the rest are counted. */
export const OTHERS_SHOWN = 3;

/** Where a player writes to when they think that what was taken off their progress is a mistake. */
const APPEAL_ADDRESS = "privacy@alboria.org";

const CASE_WINDOWS = { choose: "choose", chooseOrJoin: "empty", join: "join", wentBack: "back", unreadable: "bad" };

/** The windows with a choice about the account's other computers, which have to be known first. */
const NEEDS_OTHERS = ["choose", "empty", "join"];

/** The save here that the account does not use, { figures…, told }, or null. Nothing of it before the notice. */
export const otherSave = (look) => (look?.case === "active" && !look.needsTelling && look.account ? (look.other ?? null) : null);

/** The question before restoring a backup: in a save that goes with the account it says what does not stay. */
export const restoreQuestion = (saveStatus) =>
  saveStatus?.keepsProgress && saveStatus.inAccount ? "saves.confirmRestoreAccount" : "saves.confirmRestore";

/**
 * The window for `look`: the question of its case, what was taken off the account's progress (by the team,
 * `corrected`, or by the service itself, `notCounted`: one window for both), or the other save here until the
 * player was told of it. None before the notice.
 */
export const windowFor = (look) => {
  if (!look || look.needsTelling) return null;
  if (CASE_WINDOWS[look.case]) return CASE_WINDOWS[look.case];
  if (look.corrected || look.notCounted) return "corrected";
  return otherSave(look)?.told === false ? "other" : null;
};

/**
 * The account's other computers that have Azura, the last used first. The entries of one computer (it
 * was installed again there) are one, and this computer's never count.
 */
export const otherComputers = (devices) => {
  const here = devices.find((device) => device.current);
  const last = new Map();
  for (const device of devices) {
    if (device.current || device.title_id !== TITLE_ID) continue;
    if (device.computer != null && device.computer === here?.computer) continue;
    const key = device.computer ?? device.public_key;
    const known = last.get(key);
    if (!known || Date.parse(known.last_seen_at) < Date.parse(device.last_seen_at)) last.set(key, device);
  }
  return [...last.values()].sort((a, b) => Date.parse(b.last_seen_at) - Date.parse(a.last_seen_at));
};

/** The service's words for keeping no progress: it was turned off, or has nowhere to keep it. */
const OFF = ["not_available", "progress_off"];

/** Whether a failed request says that the service was not reached, or is down for a moment. */
const isOffline = (error) => error?.error === "network" || (error?.status >= 500 && !OFF.includes(error.error));

/**
 * The state row in Saves: { state, badge, text, button, window, dot }, with translation keys under
 * `progress.row`, or null when there is nothing to say. `error` is why there is no look, and
 * `inAccount` says that the save here already goes with the account: what is earned offline in any other
 * is not sent later.
 */
export const rowFor = (look, error, inAccount = false) => {
  const row = (state, name, more = {}) => ({ state, badge: name, text: `${name}Text`, button: null, window: null, dot: false, ...more });
  if (!look) return isOffline(error) ? row("", "offline", inAccount ? {} : { text: "unsureText" }) : null;
  // Until the player was told, nothing goes with the account nor is asked.
  if (look.needsTelling) return null;
  const asks = (state, badge, name) =>
    row(state, badge, { text: `${name}Text`, button: `${name}Button`, window: windowFor(look), dot: true });
  switch (look.case) {
    case "choose":
      return asks("warn", "only", "choose");
    case "wentBack":
      return asks("warn", "only", "join");
    case "chooseOrJoin":
    case "join":
      return asks("warn", "only", "join");
    case "unreadable":
      return asks("error", "unreadable", "unreadable");
    case "active":
      if (look.sending === "saved") return row("ok", "saved");
      if (look.sending === "waiting") return row("warn", "waiting");
      if (look.sending === "failed") return row("error", "failed", { dot: true });
      return null;
    default:
      return null;
  }
};

/**
 * What the reset card in Saves does: "local" erases this computer's save, "account" the account's
 * progress too, and "offline" waits for a connection. `keepsProgress`: the runtime keeps the save with
 * the account's progress.
 */
export const eraseMode = ({ alboria, keepsProgress, look, error }) => {
  if (!alboria || !keepsProgress) return "local";
  if (look) return "account";
  // A service that does not keep progress has none to erase.
  return OFF.includes(error?.error) || error?.status === 404 ? "local" : "offline";
};

/**
 * Wires the windows and the row. `look(step)` asks the native side ("look", "told", "choose", "join",
 * "keep", "leave", "erase", "sawCorrection", "sawOther"); `playOther()` starts the game with the save that
 * the account does not use; `notices` is the general screen, `readNotice()` opens the
 * privacy notice and `write(address)` the player's mail; `account()` reads the account with its devices; `refresh()` reads the saves and the
 * achievements again after something changed them; `ready()` says whether the launcher can ask now (the
 * game closed, no update being prepared).
 */
export const setupAccountProgress = ({ state, t, toast, formatWhen, formatDay, formatNumber, look: ask, account: readAccount, playOther, refresh, ready, showBackups, notices, readNotice, write, errorText }) => {
  const $ = (id) => document.getElementById(id);
  const box = $("progress-window");
  const body = $("progress-body");
  const actions = $("progress-actions");

  let look = null;
  let error = null;
  /** The account's other computers; null while they are not known, and then nothing is chosen. */
  let others = null;
  /** The window on screen: { name, from, sure, busy }, or null. */
  let shown = null;
  /** The player already answered, or was asked, since the launcher opened. */
  let asked = false;
  /** Each reading's number: only the last one counts. */
  let reading = 0;
  let focusBefore = null;

  const signedIn = () => state.account === "alboria";
  const keepsProgress = () => Boolean(state.saveStatus?.keepsProgress);

  const make = (tag, className, text) => {
    const element = document.createElement(tag);
    if (className) element.className = className;
    if (text !== undefined) element.textContent = text;
    return element;
  };
  const paragraph = (key, vars, className = "") => make("p", `progress-text ${className}`.trim(), t(`progress.${key}`, vars));

  /** The figures of a save, [label, value], without the ones that are not known. */
  const figures = (save) => {
    const all = [];
    if (save.level != null) all.push([t("progress.level"), formatNumber(save.level)]);
    if (save.chapters) {
      all.push([t("progress.chapters"), t("progress.of", { done: formatNumber(save.chapters.done), total: formatNumber(save.chapters.total) })]);
    }
    all.push([t("progress.achievements"), formatNumber(save.achievements)]);
    if (save.savedMs) all.push([t("saves.lastSaved"), formatWhen(save.savedMs)]);
    return all;
  };

  /** A save's card: its title and a tag when it is one of two, and its figures. */
  const saveCard = (save, { title, tag, kept } = {}) => {
    const card = make("div", `save-card${kept ? " is-kept" : ""}`);
    if (title) {
      const head = make("div", "save-card-head");
      head.append(make("strong", "", title));
      if (tag) head.append(make("span", `save-card-tag${kept ? " is-kept" : ""}`, tag));
      card.append(head);
    }
    const list = make("div", "save-card-figures");
    for (const [label, value] of figures(save)) {
      const figure = make("div");
      figure.append(make("span", "metric-label", label), make("strong", "metric-value", value));
      list.append(figure);
    }
    card.append(list);
    return card;
  };

  const heading = (key) => make("h3", "progress-heading", t(`progress.${key}`));

  const pointList = (points) => {
    const list = make("ul", "progress-points");
    for (const [key, strong] of points) list.append(make("li", strong ? "is-strong" : "", t(`progress.${key}`)));
    return list;
  };

  /** The box to tick before a button that cannot be undone works. */
  const sureBox = (key) => {
    const label = make("label", "consent");
    const input = make("input");
    input.type = "checkbox";
    input.id = "progress-sure";
    input.checked = shown.sure;
    input.disabled = shown.busy;
    input.addEventListener("change", () => {
      shown.sure = input.checked;
      actions.querySelector("[data-needs-sure]").disabled = !shown.sure || shown.busy;
    });
    label.append(input, make("span", "", t(`progress.${key}`)));
    return label;
  };

  const button = (label, className, onClick, { sure = false, back = false } = {}) => {
    const element = make("button", `btn ${className}`.trim(), label);
    element.type = "button";
    element.disabled = shown.busy || (sure && !shown.sure);
    if (sure) element.dataset.needsSure = "";
    if (back) element.dataset.padBack = "";
    element.addEventListener("click", onClick);
    return element;
  };
  const notNow = () => button(t("progress.notNow"), "", close, { back: true });

  /** Each window: its size, its title, what it says and its buttons (split: the first at the left edge). */
  const WINDOWS = {
    corrected: () => ({
      title: "row.title",
      content: ["corrected", "notCounted"].filter((kind) => look[kind]).map((kind) => paragraph(kind)),
      buttons: [button(APPEAL_ADDRESS, "", () => write(APPEAL_ADDRESS)), button(t("progress.notice.yes"), "btn-primary", () => run("sawCorrection"))],
    }),
    leave: () => ({
      title: "leave.title",
      content: [paragraph("leave.text")],
      buttons: [button(t("progress.leave.yes"), "", () => run("leave")), button(t("progress.leave.no"), "", close, { back: true })],
    }),
    back: () => {
      const here = saveCard(look.here, { title: t("progress.here") });
      const choose = button(t("progress.empty.choose"), "", () => run("keep"));
      const pair = make("div", "progress-pair");
      pair.append(saveCard(look.account.figures, { title: t("progress.account") }), here);
      return {
        wide: true,
        title: "back.title",
        content: [paragraph("back.text"), pair, paragraph("join.copy")],
        buttons: [button(t("progress.empty.keep"), "", () => run("join")), choose, notNow()],
      };
    },
    choose: () => {
      const mine = make("div");
      mine.append(heading("choose.here"), saveCard(look.here), paragraph("choose.once"));
      const yes = button(t("progress.choose.yes"), "btn-primary", () => open("confirm", "choose"));
      const content = [paragraph("choose.text")];
      if (others.length) {
        const theirs = make("div", `progress-computers${others.length >= OTHERS_SHOWN ? " is-many" : ""}`);
        theirs.append(heading("others.title"));
        for (const device of others.slice(0, OTHERS_SHOWN)) {
          const item = make("div", "backup-item");
          item.append(
            make("div", "backup-item-title", device.platform || "?"),
            make("div", "backup-item-meta", t("progress.others.used", { date: formatDay(device.last_seen_at) })),
          );
          theirs.append(item);
        }
        if (others.length > OTHERS_SHOWN) theirs.append(paragraph("others.more", { count: formatNumber(others.length - OTHERS_SHOWN) }));
        theirs.append(paragraph("others.unknown"));
        const pair = make("div", "progress-pair");
        pair.append(mine, theirs);
        content.push(pair, paragraph("others.advice", {}, "is-strong"));
      } else {
        content.push(mine);
      }
      return { wide: others.length > 0, title: "choose.title", content, later: "choose.later", buttons: [yes, notNow()] };
    },
    confirm: () => {
      const { level, chapters, achievements } = look.here;
      const line =
        level != null && chapters
          ? t("progress.confirm.line", {
              level: formatNumber(level),
              chapters: t("progress.of", { done: formatNumber(chapters.done), total: formatNumber(chapters.total) }),
              achievements: formatNumber(achievements),
            })
          : figures(look.here).map((figure) => figure.join(" ")).join(" · ");
      const points = [["confirm.only", true]];
      if (shown.from === "empty") points.push(["empty.confirm", true]);
      points.push(["confirm.fromNow"]);
      if (others.length) points.push(["confirm.others"]);
      return {
        split: true,
        title: "confirm.title",
        content: [make("p", "save-card save-line", line), pointList(points), sureBox("confirm.sure")],
        later: "confirm.later",
        buttons: [button(t("progress.confirm.yes"), "", () => run("choose"), { sure: true }), notNow()],
      };
    },
    join: () => {
      const pair = make("div", "progress-pair");
      pair.append(
        saveCard(look.account.figures, { title: t("progress.account"), tag: t("progress.stays"), kept: true }),
        saveCard(look.here, { title: t("progress.here"), tag: t("progress.replaced") }),
      );
      return {
        wide: true,
        split: true,
        title: "join.title",
        content: [paragraph("join.since", startedAt()), pair, paragraph("join.copy")],
        later: "join.later",
        buttons: [button(t("progress.join.yes"), "", () => run("join")), notNow()],
      };
    },
    other: () => {
      const pair = make("div", "progress-pair");
      pair.append(saveCard(look.account.figures, { title: t("progress.account") }), saveCard(look.other, { title: t("progress.here") }));
      // The native side notes that the player knows of it once the game starts.
      const play = button(t("progress.other.play"), "", () => {
        close();
        playOther();
      });
      const goOn = button(t("progress.notice.yes"), "btn-primary", () => (look.other.told ? close() : run("sawOther")));
      return {
        wide: true,
        title: "other.window",
        content: [paragraph("join.since", startedAt()), pair, paragraph("other.kept", {}, "is-balanced"), paragraph("other.how", {}, "is-balanced")],
        later: "other.later",
        buttons: [play, goOn],
      };
    },
    empty: () => {
      const pair = make("div", "progress-pair");
      pair.append(saveCard(look.account.figures, { title: t("progress.account") }), saveCard(look.here, { title: t("progress.here") }));
      return {
        wide: true,
        title: "empty.title",
        content: [paragraph("empty.text", startedAt()), pair, paragraph("empty.which")],
        later: "empty.later",
        buttons: [
          button(t("progress.empty.keep"), "", () => open("join", "empty")),
          button(t("progress.empty.choose"), "btn-primary", () => open("confirm", "empty")),
          notNow(),
        ],
      };
    },
    erase: () => ({
      split: true,
      title: "erase.title",
      content: [pointList([["erase.what", true], ["erase.where", true], ["erase.copy"]]), sureBox("erase.sure")],
      buttons: [
        button(t("progress.erase.yes"), "btn-danger", () => run("erase"), { sure: true }),
        button(t("saves.cancel"), "", close, { back: true }),
      ],
    }),
    bad: () => {
      const points = [["bad.nothing", true]];
      if (look.account) points.push(["bad.account"]);
      // A folder that is not available has nothing to restore.
      if (look.trouble !== "lost") points.push(["bad.play"]);
      const text = { lost: "bad.lost", damaged: "bad.damaged" }[look.trouble] ?? "bad.text";
      const see = button(t("progress.bad.yes"), "btn-primary", () => {
        close();
        showBackups();
      });
      return { title: "bad.title", content: [paragraph(text), pointList(points)], later: "bad.later", buttons: [see, notNow()] };
    },
  };

  /** When and where the account's progress started. */
  const startedAt = () => ({ date: look.account.startedMs ? formatDay(look.account.startedMs) : "—", device: look.account.startedOn || "?" });

  /** Draws the window on screen again, with the focus where it was. */
  const renderWindow = () => {
    box.hidden = !shown;
    if (!shown) return;
    const focused = [...actions.children].indexOf(document.activeElement);
    const { wide = false, split = false, title, content, later, buttons } = WINDOWS[shown.name]();
    $("progress-box").classList.toggle("is-wide", wide);
    actions.classList.toggle("is-split", split);
    $("progress-title").textContent = t(`progress.${title}`);
    const { gamertag, tag } = state.alboria?.identity ?? {};
    $("progress-player").textContent = gamertag ? `${gamertag}#${tag}` : state.userName;
    if (later) content.push(paragraph(later, {}, "progress-later"));
    body.replaceChildren(...content);
    actions.replaceChildren(...buttons);
    if (focused >= 0) actions.children[focused]?.focus();
  };

  /**
   * Opens the window `name`, reached from the window `from`, with the focus on its safe answer, or on the
   * last button when it asks nothing.
   */
  const open = (name, from = null) => {
    if (!shown) focusBefore = document.activeElement;
    shown = { name, from, sure: false, busy: false };
    asked = true;
    renderWindow();
    body.scrollTop = 0;
    (actions.querySelector("[data-pad-back]") ?? actions.lastElementChild).focus();
  };

  /** "Not now": nothing was sent nor written, and nothing is now. */
  const close = () => {
    if (shown?.busy) return;
    shown = null;
    renderWindow();
    if (focusBefore?.isConnected) focusBefore.focus();
  };

  /** Whether another window is over the launcher. What's new waits under this one. */
  const covered = () => [...document.querySelectorAll("[data-modal]")].some((modal) => !modal.hidden && modal !== box && modal.id !== "release-notes");

  /** Opens the window that the case asks for, once since the launcher opened and with nothing over it. */
  const openIfAsked = () => {
    const name = windowFor(look);
    if (asked || shown || !name || !signedIn() || !ready() || covered()) return;
    if (NEEDS_OTHERS.includes(name) && !others) return;
    open(name);
  };

  /** The notice of what is sent, closed with Continue: records it, and goes on from what it left. */
  const told = async () => {
    const number = ++reading;
    const answer = await ask("told");
    if (number !== reading) return;
    look = answer;
    error = null;
    if (!(await readOthers(number))) return;
    if (look.startedEmpty) toast(t("progress.started"));
    await refresh();
    render();
  };

  /** Does what the player chose, and shows what it left. */
  const run = async (step) => {
    if (shown.busy || (["choose", "erase"].includes(step) && !shown.sure)) return;
    shown.busy = true;
    renderWindow();
    const number = ++reading;
    try {
      // Only what the window showed is told: the service may have taken off more since.
      const answer = await (step === "sawCorrection" ? ask(step, look.takenOff) : ask(step));
      if (number !== reading) return;
      look = answer;
      error = null;
      if (!(await readOthers(number))) return;
      shown = null;
      renderWindow();
      const next = windowFor(look);
      const active = look.case === "active";
      if (step === "erase") toast(t("progress.erase.done"));
      else if (active && step === "choose") toast(t("progress.confirm.done"));
      else if (active && step === "join") toast(t("progress.join.done"));
      // Another computer chose first: what the account has now is shown instead.
      else if (next && (others || !NEEDS_OTHERS.includes(next))) open(next);
      // What the account does not count of the save just chosen is said at once, beside the toast.
      if (!shown && next === "corrected") open(next);
      if (!shown && focusBefore?.isConnected) focusBefore.focus();
      await refresh();
    } catch (failure) {
      console.warn(`The account's progress: "${step}" failed:`, failure?.error ?? failure, failure?.message ?? "");
      if (number !== reading) return;
      if (shown) shown.busy = false;
      renderWindow();
      // Alboria takes nothing from a development build: nothing changed and nothing is wrong.
      if (failure?.error !== "dev_build") toast(errorText(failure));
      // What the window shows may no longer be so: it is read again, and the window goes if it is not.
      if (failure?.error === "progressChanged") await read();
    }
    render();
  };

  /**
   * Reads the account's other computers when the window of `look` needs them: choosing cannot be undone,
   * so they have to be known before it is offered. False when another reading, not `number`, is under way.
   */
  const readOthers = async (number) => {
    if (!NEEDS_OTHERS.includes(windowFor(look))) return true;
    let known = null;
    try {
      known = otherComputers((await readAccount()).devices ?? []);
    } catch (failure) {
      console.info("The account's other computers could not be known:", failure?.error ?? failure);
    }
    if (number !== reading) return false;
    others = known;
    return true;
  };

  /** Asks how the account's progress is. A failure leaves nothing to choose. */
  const read = async () => {
    const number = ++reading;
    if (!signedIn() || !ready()) return false;
    try {
      const answer = await ask("look");
      if (number !== reading) return false;
      look = answer;
      error = null;
      if (look.startedEmpty) toast(t("progress.started"));
    } catch (failure) {
      if (number !== reading) return false;
      console.info("How the account's progress is could not be known:", failure?.error ?? failure);
      look = null;
      error = failure;
    }
    // A window on something that is no longer so does not stay.
    const still = () => (shown.name === "other" ? otherSave(look) : shown.name === "erase" || [shown.name, shown.from].includes(windowFor(look)));
    if (shown && !still()) {
      shown = null;
      renderWindow();
    }
    // Continue tells all that this look has, so the window always says all of it.
    if (shown?.name === "corrected" && !shown.busy) renderWindow();
    if (!(await readOthers(number))) return false;
    if (look?.needsTelling) {
      notices.announce({
        id: "progress",
        title: () => t("progress.notice.title"),
        text: () => [t("progress.notice.text")],
        links: () => [{ label: t("progress.notice.read"), open: readNotice }],
        done: told,
      });
    }
    render();
    return Boolean(look?.saveChanged);
  };

  /** Another player plays, or nobody: what was known is not theirs. */
  const forget = () => {
    reading++;
    look = null;
    error = null;
    others = null;
    asked = false;
    shown = null;
    notices.withdraw("progress");
    renderWindow();
    render();
  };

  const mode = () => eraseMode({ alboria: signedIn(), keepsProgress: keepsProgress(), look, error });

  /** Draws the row, the dot, the reset card and the window that the player has to see. */
  const render = () => {
    const offline = !look && !error && state.alboria?.status === "offline" ? { error: "network" } : error;
    const row = signedIn() && keepsProgress() ? rowFor(look, offline, Boolean(state.saveStatus?.inAccount)) : null;
    $("progress-row").hidden = !row;
    $("nav-saves-dot").hidden = !row?.dot;
    if (row) {
      $("progress-row-badge").dataset.state = row.state;
      $("progress-row-state").textContent = t(`progress.row.${row.badge}`);
      const { gamertag, tag } = state.alboria?.identity ?? {};
      $("progress-row-text").textContent = t(`progress.row.${row.text}`, {
        player: gamertag ? `${gamertag}#${tag}` : state.userName,
        date: look?.account?.figures.savedMs ? formatWhen(look.account.figures.savedMs) : "—",
      });
      const go = $("progress-row-button");
      go.hidden = !row.button;
      if (row.button) go.textContent = t(`progress.row.${row.button}`);
      go.disabled = !ready() || (NEEDS_OTHERS.includes(row.window) && !others);
      const leave = $("progress-row-leave");
      leave.hidden = !look?.canLeave;
      leave.disabled = !ready();
    }

    $("other-save-row").hidden = !(signedIn() && keepsProgress() && otherSave(look));
    $("other-save-button").disabled = !ready();

    const erase = mode();
    const local = erase === "local";
    $("reset-title").textContent = t(local ? "saves.clean" : "progress.erase.name");
    $("reset-help").textContent = t(local ? "saves.cleanHelp" : erase === "offline" ? "progress.erase.offline" : "progress.erase.help");
    $("btn-reset-saves").textContent = t(local ? "saves.clean" : "progress.erase.name");
    $("btn-reset-saves").disabled = !ready() || erase === "offline";
    if (shown && !shown.busy && !ready()) {
      shown = null;
      renderWindow();
    }
    openIfAsked();
  };

  $("progress-row-button").addEventListener("click", () => {
    const name = windowFor(look);
    if (name && (others || !NEEDS_OTHERS.includes(name))) open(name);
  });
  $("other-save-button").addEventListener("click", () => open("other"));
  $("progress-row-leave").addEventListener("click", () => open("leave", "choose"));
  // A controller's Back puts the other save's window off, as Escape does: it asks nothing to cancel.
  box.addEventListener("pad-back", () => {
    if (shown?.name === "other") close();
  });
  // An Escape that closed the notice over this window has not been pressed for this one.
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !event.defaultPrevented && shown) {
      event.preventDefault();
      close();
    }
  });
  // A window that closes (the update question, the welcome) may leave the way free for this one.
  // One that opens over it (an update found meanwhile) is answered first, and this one asks again after.
  const watcher = new MutationObserver(() => {
    if (shown && !shown.busy && covered()) {
      asked = asked && shown.name === "erase";
      shown = null;
      renderWindow();
    }
    openIfAsked();
  });
  for (const modal of document.querySelectorAll("[data-modal]")) {
    if (modal !== box) watcher.observe(modal, { attributes: true, attributeFilter: ["hidden"] });
  }

  return {
    read,
    forget,
    render,
    /** Whether there was an answer about the account's progress. */
    known: () => Boolean(look),
    /** The language changed: the window on screen is written again. */
    renderAll: () => {
      renderWindow();
      render();
    },
    /** Opens the question of "Erase all progress"; false when the card erases only this computer's save. */
    askErase: () => {
      if (mode() !== "account") return false;
      open("erase");
      return true;
    },
  };
};
