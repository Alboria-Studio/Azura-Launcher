/*
 * Azura launcher: interface behaviour.
 *
 * Everything that needs the operating system goes through platform.js, which calls the Rust side
 * inside the app and simulates it in a plain browser.
 *
 * Starting the game installs the runtime first when it is missing or a newer build exists, then
 * runs it through platform.js and shows its output in the log panel.
 *
 * Settings are loaded once on start-up, saved shortly after every change, and reloaded when the
 * window regains focus, because the in-game settings menu (F4) writes to the same azura.toml.
 *
 * Text that depends on state (status lines, the launch button, formatted numbers and dates) is
 * written by the render functions below, which run again after every language change.
 */

import { getLocale, getPreference, initI18n, onLocaleChange, setPreference, systemLocale, t } from "./i18n.js";
import { SUPPORTED_LOCALES } from "./locale.js";
import {
  choosableGpus,
  gpuChoiceVisible,
  gpuLabel,
  renderSize,
  resolutionScalesFor,
  resolutionValue,
  resolveAutoScale,
  scaleOfResolution,
  selectedGpu,
  setDetectedSystem,
} from "./graphics.js";
import {
  canStartUpdate,
  playsOffline,
  shouldAskUpdate,
  updateBlocksPlay,
  updateButtonState,
} from "./update.js";
import { minutesUntil, noticeKey, serviceView } from "./alboriaService.js";
import { setupFriends } from "./friendsPanel.js";
import {
  alboriaServer,
  devGameSound,
  devInstallVersion,
  devRuntimeVersion,
  onDevVersionProgress,
  alboriaStatus,
  checkForUpdate,
  checkGameFolder,
  getAppVersion,
  getRuntimeStatus,
  getSystemInfo,
  getReleaseNotes,
  installRuntime,
  installUpdate,
  isNativeApp,
  openNoticeLink,
  setAlboriaServer,
  setDevGameSound,
  launchGame,
  levelImagesState,
  upscaleLevelImages,
  getUpdateUnderWay,
  cancelLevelImages,
  onLevelImagesProgress,
  openPrepare,
  canPrepare,
  pausePrepare,
  resumePrepare,
  retryPrepare,
  listGpus,
  loadSettings,
  onGameExit,
  onGameOutput,
  onGameRestart,
  onGpuMissing,
  onUpdateProgress,
  changeSavesFolder,
  createSaveBackup,
  getAchievements,
  getCompilerStatus,
  installCompiler,
  openAlboriaDiscord,
  openAlboriaText,
  legalChanges,
  legalSeen,
  onRuntimeBuildProgress,
  onGamepadInput,
  showBuildLog,
  getSaveStatus,
  openSavesFolder,
  revealSavesFolder,
  pickGameFolder,
  pickGameImage,
  onPathDropped,
  pickSavesFolder,
  pickDlcPackage,
  installDlc,
  removeDlc,
  dlcState,
  repairSaves,
  resetSaves,
  restoreSaveBackup,
  saveFilesMissing,
  accountProgress,
  alboriaAccount,
  saveSettings,
  onStartCheckOutcome,
  onUpdateDone,
} from "./platform.js";
import { defaultGameLanguage, gameLanguageName } from "./gameLanguages.js";
import { setupGamepad } from "./gamepadNav.js";
import { TEXT_RULES } from "./textRules.js";
import { achievementView } from "./achievements.js";
import { createBuildTracker } from "./buildProgress.js";
import { levelImagesDue, levelImagesHold } from "./levelImages.js";
import { prepareLine, prepareShown, spaceToFree, wholePercent } from "./prepareLine.js";
import { LOCK_ICON, completedBanner, renderAchievementsPage } from "./achievementsPage.js";
import { setupAccount } from "./account.js";
import { restoreQuestion, setupAccountProgress } from "./accountProgress.js";
import { dayText, setupLegalNotice, setupNoticeScreen } from "./noticeScreen.js";
import { mirrorSelects, syncMirrors } from "./selectMirror.js";
import { setupDiagnostics } from "./diagnostics.js";

const SPORE_COUNT = 26;
/** Launcher version shown in a browser; the app reads its real version (see detectSystem). */
const BROWSER_LAUNCHER_VERSION = "0.1.0";
const RUNTIME_VERSION = "0.10.0";

/** Delay before saving after a change, so a burst of edits writes the files once. */
const SAVE_DELAY_MS = 300;

/** Lines kept in the game log; older ones are dropped so a chatty game cannot grow it forever. */
const MAX_LOG_LINES = 2000;

/** Interface state that outlives a language change. */
const state = {
  // Result of the last folder check (see platform.js), or null before any folder is chosen.
  gameCheck: null,
  // Last game folder that passed the check; the one saved in the settings.
  savedGameFolder: null,
  // Engine code of the game language in the Installation view ("INT", "FRA", ...), and whether the
  // user picked it. Only a user's pick survives a change of game folder; an automatic one is
  // recomputed, so a folder that has the launcher's language gets it preselected.
  gameLanguage: null,
  gameLanguageChosen: false,
  // State of the runtime ({ installed, buildFound, updateAvailable }, see platform.getRuntimeStatus)
  // and whether it is being installed.
  runtime: { installed: false, buildFound: false, updateAvailable: false },
  installingRuntime: false,
  // Why the last runtime install failed ({ kind, key, vars, log }), shown where it was started, in
  // the Installation view; null once it succeeds or is tried again, or once the missing compiler it
  // failed for is there.
  runtimeInstallError: null,
  // The kit build's last progress ({ phase, done, total }), or null when no build runs.
  buildProgress: null,
  // The runtime build from the kit the Play view's card shows: its tracker (buildProgress.js) and,
  // once it failed, why ({ key, vars, log }); null when there is none to show.
  build: null,
  // Folder for the saves (shown in the Installation view; changed only by moving the saves) and
  // the folder waiting for the player to confirm replacing the saves already in it.
  savesFolder: "",
  /** The folder saves go to when the player has not chosen one (settings.rs). */
  savesDefaultFolder: "",
  /** On macOS, whether the saves stayed in Documents, so the Saves page offers the move. */
  savesInDocuments: false,
  savesConflict: null,
  // "idle", "starting" (asked to start) or "running" (the process is up).
  game: "idle",
  // The level images' upscale, an installation step after an install, an update or a new pack:
  // "idle" or "running", with the pictures ready of all the game has. Play waits while it runs.
  levelImages: { status: "idle", done: 0, total: 0 },
  // True from this window's start while the update window's Game step prepares the game from the
  // new kit (updater.rs resume), until update-done: the level images' upscale waits for it.
  updatePreparing: false,
  // Message shown in the log header: a translation key, its values and "ok" / "error" / "".
  logState: null,
  // Newer launcher version ({ version, ... }) when one is published, and the install progress:
  // null (not installing) or a percentage, -1 while the size is unknown.
  update: null,
  updateProgress: null,
  // Whether installing the update failed in this session (then it is no longer forced).
  updateFailed: false,
  // Whether the confirmation under the update button is showing.
  updateConfirming: false,
  // The update was found by the look made as the launcher started (it then installs without asking).
  // The player answered "Later": they play without online until the launcher's next start.
  updateDeferred: false,
  // How Alboria is (alboria_status): undefined before the first answer, null when it could not be
  // reached; read only with an Alboria account (renderService).
  service: undefined,
  serviceReadAt: 0,
  // This Mac ({ chip, memoryGb, arch }), or null when unknown (always in a browser).
  system: null,
  launcherVersion: BROWSER_LAUNCHER_VERSION,
  userName: "",
  // The account the player plays with: "alboria", "local", or null until the welcome screen asks
  // (account.js, which also keeps the service's state in `alboria`).
  account: null,
  fullscreen: true,
  // Render resolution (render_resolution, also in the game's Video menu): "auto" (follows this Mac)
  // or the render size the user chose ("2560x1440").
  renderResolution: "auto",
  // State of the saved games (see saves.rs), or null until it is read.
  saveStatus: null,
  // The save action waiting for the player's confirmation: { action: "reset" } or
  // { action: "restore", backup }, or null.
  savesPending: null,
  // What the Achievements section shows (see platform.getAchievements), { status: "loading" }
  // while it is first read, or null before that. The view and the filter the player chose; the view
  // is saved with the settings.
  achievements: null,
  achievementsView: "list",
  achievementsFilter: "all",
  // What this launcher version brings ({ version, items }, see platform.getReleaseNotes), and the
  // version whose notes the player dismissed (saved with the settings).
  releaseNotes: null,
  seenReleaseNotes: null,
  // Whether the player opened the dismissed notes again from the rail (not saved).
  releaseNotesReopened: false,
  // The C++ compiler the runtime is built with (see platform.getCompilerStatus), or null while it is
  // first checked; and what the launcher is doing about it: "" (nothing), "checking", "installing"
  // (the package manager runs) or "waitingForApple" (Apple's install window is open).
  compiler: null,
  compilerAction: "",
  // Graphics card chosen by the player (its UUID), or null for the game's own choice.
  gpu: null,
  // Whether the launcher minimizes itself while the game runs (minimize_while_playing).
  minimizeWhilePlaying: true,
  // Whether the launcher prepares the game's shaders while it is open (prepare_shaders).
  prepareShaders: true,
  // That preparation: whether the installed game can, what prepare.rs last said, and how far its
  // bar has come.
  prepare: { supported: false, view: null, place: 0 },
  // The key that opens the Alboria overlay in the game (bind_alboria_overlay).
  overlayKey: "F1",
  // Testing builds (testing_builds): whether the player wants the next release's test builds. It
  // counts only for an account with the tester flag.
  testingBuilds: false,
  // Whether the signed-in account has the tester flag, as the service last said (settings.rs keeps
  // it; account.js updates it from each sign-in). Shows the Testing builds setting.
  tester: false,
  // The graphics cards the runtime lists (see src-tauri/src/gpus.rs), once asked for.
  gpus: { devices: [], automatic: null },
};

/** Builds the settings object platform.saveSettings stores (see src-tauri/src/settings.rs). */
const currentSettings = () => ({
  gameFolder: state.savedGameFolder,
  userName: state.userName.trimEnd() || null,
  fullscreen: state.fullscreen,
  graphics: { renderResolution: state.renderResolution },
  uiLanguage: getPreference(),
  gameLanguage: state.gameLanguage,
  gameLanguageChosen: state.gameLanguageChosen,
  achievementsView: state.achievementsView,
  seenReleaseNotes: state.seenReleaseNotes,
  gpu: state.gpu,
  savesFolder: state.savesFolder,
  minimizeWhilePlaying: state.minimizeWhilePlaying,
  prepareShaders: state.prepareShaders,
  account: state.account,
  overlayKey: state.overlayKey,
  testingBuilds: state.testingBuilds,
});

/** Pending save timer; null when everything is saved. */
let saveTimer = null;

/**
 * Saves the settings at once, instead of SAVE_DELAY_MS later: for a change the native side reads
 * right after (the update channel). Rejects when saving fails.
 */
const persistNow = async () => {
  clearTimeout(saveTimer);
  saveTimer = null;
  await saveSettings(currentSettings());
};

/** Saves the settings SAVE_DELAY_MS after the last call. */
const persist = () => {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(async () => {
    saveTimer = null;
    try {
      await saveSettings(currentSettings());
    } catch (error) {
      console.error("Saving settings failed:", error);
      toast(t("toast.saveFailed", { detail: String(error) }));
    }
  }, SAVE_DELAY_MS);
};

/** Shows a short message in the bottom-right corner. */
const toast = (() => {
  const el = document.getElementById("toast");
  let timer;
  return (message) => {
    el.textContent = message;
    el.classList.add("is-visible");
    clearTimeout(timer);
    // A long message, such as why this computer cannot play online, stays long enough to be read.
    timer = setTimeout(() => el.classList.remove("is-visible"), Math.max(2600, message.length * 60));
  };
})();

/** Fills the backdrop with glowing spores, each with a random size, speed and path. */
const createSpores = () => {
  const container = document.querySelector(".spores");
  const random = (min, max) => min + Math.random() * (max - min);
  for (let i = 0; i < SPORE_COUNT; i++) {
    const spore = document.createElement("span");
    spore.className = "spore";
    spore.style.left = `${random(0, 100)}%`;
    spore.style.setProperty("--size", `${random(2, 4.5)}px`);
    spore.style.setProperty("--dur", `${random(12, 26)}s`);
    // A negative delay starts each spore mid-flight, so the screen is not empty on load.
    spore.style.setProperty("--delay", `${-random(0, 26)}s`);
    spore.style.setProperty("--dx", `${random(-80, 80)}px`);
    container.appendChild(spore);
  }
};

/** Shows the section called `name` and marks its navigation item as active. */
const showView = (name) => {
  document.querySelectorAll(".nav-item").forEach((item) => item.classList.toggle("is-active", item.dataset.view === name));
  document.querySelectorAll(".view").forEach((view) => view.classList.toggle("is-active", view.dataset.view === name));
  if (name === "saves") {
    refreshAndRenderSaves();
  }
  if (name === "achievements") {
    refreshAchievements();
  }
  // The add-ons' state follows the runtime and the game files, which can change while the launcher
  // stays open. Not while a game runs or a package installs: reading it may make RAAM's Shadow's
  // patch again, in the folder the running game reads or the install is writing.
  if (name === "install" && state.game === "idle" && !dlc.installing) {
    refreshDlc();
  }
};

const setupNavigation = () => {
  document.querySelectorAll(".nav-item").forEach((item) => {
    item.addEventListener("click", () => showView(item.dataset.view));
  });
};

/** True once the chosen folder holds a valid game executable. */
const isInstalled = () => state.gameCheck?.status === "ok";

/** True when Play has to install the runtime (or a newer build of it) before starting. */
const runtimeNeedsInstall = () => state.runtime.buildFound && (!state.runtime.installed || state.runtime.updateAvailable);

/** Translation key describing the runtime, and its status tone ("ok", "warn" or "error"). */
const runtimeState = () => {
  const { installed, buildFound, updateAvailable, source, updateKind } = state.runtime;
  if (installed && !updateAvailable) return ["install.runtimeInstalled", "ok"];
  // Built here from the kit: say what an update takes, seconds or minutes.
  if (source === "kit" && !installed) return ["install.runtimeNotBuilt", "warn"];
  if (source === "kit" && updateKind === "link") return ["install.runtimeUpdateLink", "warn"];
  if (source === "kit") return ["install.runtimeUpdateBuild", "warn"];
  if (installed) return ["install.runtimeUpdate", "warn"];
  if (buildFound) return ["install.runtimeNotInstalled", "warn"];
  return ["install.runtimeNoBuild", "error"];
};

/** Fetches the runtime state; a failure keeps the previous one. */
const refreshRuntime = async () => {
  try {
    state.runtime = await getRuntimeStatus();
  } catch (error) {
    console.error("Checking the runtime failed:", error);
  }
  state.prepare.supported = await canPrepare().catch(() => false);
};

/**
 * Writes the state-dependent parts of the Play view. Without game files the main button becomes
 * "Install", so it never offers to start a game that cannot run.
 */
/**
 * The "What's new" window: this version's notes over the launcher until the player closes them,
 * and again when they reopen them from the rail's link (shown while the window is closed). The
 * notes are in English (CHANGELOG.md); the title around them is translated. The focus
 * goes to its button when it opens, so a controller or the keyboard can close it at once.
 */
const renderReleaseNotes = () => {
  const dialog = document.getElementById("release-notes");
  const notes = state.releaseNotes;
  const dismissed = Boolean(notes) && notes.version === state.seenReleaseNotes;
  const wasOpen = !dialog.hidden;
  dialog.hidden = !notes || (dismissed && !state.releaseNotesReopened);
  document.getElementById("release-notes-show").hidden = !notes || !dialog.hidden;
  if (dialog.hidden) return;
  document.getElementById("release-notes-title").textContent = t("releaseNotes.title", { version: notes.version });
  document.getElementById("release-notes-list").replaceChildren(
    ...notes.items.map((item) => {
      const line = document.createElement("li");
      line.textContent = item;
      return line;
    }),
  );
  if (!wasOpen) {
    document.getElementById("release-notes-list").scrollTop = 0;
    document.getElementById("release-notes-dismiss").focus({ preventScroll: true });
  }
};

const setupReleaseNotes = async () => {
  const close = () => {
    state.seenReleaseNotes = state.releaseNotes?.version ?? null;
    state.releaseNotesReopened = false;
    persist();
    renderReleaseNotes();
  };
  document.getElementById("release-notes-dismiss").addEventListener("click", close);
  // Escape closes the window too (a controller's Back presses its button, data-pad-back).
  document.addEventListener("keydown", (event) => {
    // The update question, above it, answers Escape first.
    if (event.key === "Escape" && !event.defaultPrevented && !document.getElementById("release-notes").hidden && document.getElementById("update-confirm").hidden) {
      event.preventDefault();
      close();
    }
  });
  document.getElementById("release-notes-show").addEventListener("click", () => {
    state.releaseNotesReopened = true;
    renderReleaseNotes();
  });
  try {
    state.releaseNotes = await getReleaseNotes();
  } catch (error) {
    console.error("Release notes could not be read:", error);
  }
  renderReleaseNotes();
};

/**
 * The decorative animations run only while someone can see them: any of them makes WebKit redraw
 * the window every frame, about a whole CPU core, which the game needs (on a Steam Deck above all).
 * They pause while the game starts or runs and while the window is in the background or hidden,
 * and carry on from where they were when it comes back.
 */
let windowFocused = document.hasFocus();
const syncMotion = () => {
  const paused = state.game !== "idle" || !windowFocused || document.hidden;
  document.documentElement.classList.toggle("motion-paused", paused);
};
window.addEventListener("focus", () => {
  windowFocused = true;
  syncMotion();
});
window.addEventListener("blur", () => {
  windowFocused = false;
  syncMotion();
});
document.addEventListener("visibilitychange", syncMotion);

const renderPlay = () => {
  syncMotion();
  // The update button and moving the saves wait while the game runs, so they follow its state too.
  renderUpdate();
  renderSavesFolder();
  renderSavesActions();
  renderPrepare();
  // Alboria's state and the friends list follow the account, which account.js changes and then
  // draws Play again.
  renderService();
  friends?.sync();
  const status = document.getElementById("status-game");
  status.dataset.state = isInstalled() ? "ok" : "warn";
  let detail = "status.noFolder";
  if (isInstalled()) detail = "status.xexFound";
  else if (state.gameCheck) detail = `install.${state.gameCheck.status}`;
  status.querySelector(".status-detail").textContent = t(detail, state.gameCheck ?? {});

  const compilerLine = document.getElementById("status-compiler");
  compilerLine.dataset.state = state.compiler?.status === "ready" ? "ok" : "warn";
  compilerLine.querySelector(".status-detail").textContent =
    state.compiler?.status === "ready" ? state.compiler.version : t(state.compiler ? "status.compilerMissing" : "status.compilerChecking");

  const runtime = document.getElementById("status-runtime");
  const [, tone] = runtimeState();
  const building = state.installingRuntime && state.runtime.source === "kit";
  runtime.dataset.state = building ? "progress" : tone === "ok" ? "ok" : "warn";
  const system = state.system;
  // The heading names the system the launcher runs on (macOS until it is known, as in a browser).
  // Linux and Windows are both a PC: the same layout, each with its own name.
  const pc = system?.os === "linux" || system?.os === "windows";
  const pcName = system?.os === "windows" ? "Windows" : "Linux";
  document.getElementById("play-eyebrow").textContent = t("play.eyebrow", { platform: pc ? pcName : "macOS" });
  document.getElementById("play-lede").textContent = t("play.lede", { target: pc ? pcName : "Apple Silicon" });
  const platformName = pc
    ? `${pcName} ${system.arch}`
    : system?.os === "macos"
      ? `macOS ${system.arch}`
      : system?.arch ? `mac-${system.arch}` : "mac-arm64";
  let runtimeDetail = `ReXGlue ${RUNTIME_VERSION} · ${platformName}`;
  if (!state.runtime.buildFound && !state.runtime.installed) runtimeDetail = t("status.runtimeMissing");
  else if (!state.runtime.installed) runtimeDetail = t("status.runtimeNotInstalled");
  else if (state.runtime.updateAvailable) runtimeDetail = t("status.runtimeUpdate");
  if (state.runtime.source === "kit" && !state.runtime.installed) runtimeDetail = t("status.runtimeNotBuilt");
  else if (state.runtime.source === "kit" && state.runtime.updateAvailable) runtimeDetail = t("status.runtimeUpdateKit");
  if (building) runtimeDetail = t("status.runtimeBuilding");
  runtime.querySelector(".status-detail").textContent = runtimeDetail;

  const player = document.getElementById("status-player");
  if (player) {
    document.getElementById("status-player-detail").textContent = account.playerLine();
  }
  // The line at the top of every page: who plays, once the player chose an account. Its light
  // follows Alboria's state (renderService); a local account has a steady grey one.
  const playerLine = document.getElementById("player-line");
  playerLine.hidden = !state.account;
  document.getElementById("player-line-text").textContent = account.playerLine();
  if (state.account !== "alboria") playerLine.dataset.state = "local";

  const button = document.getElementById("launch");
  button.classList.toggle("is-install", !isInstalled());
  const upscaling = state.levelImages.status === "running";
  button.disabled = state.game !== "idle" || state.installingRuntime || upscaling;
  let label = "play.install";
  let sub = "play.installSub";
  const fromKit = state.runtime.source === "kit";
  let subValues = {};
  if (isInstalled() && building) {
    label = "play.building";
    sub = "play.buildingSub";
  } else if (isInstalled() && upscaling) {
    label = "play.levelImages";
    sub = state.levelImages.total ? "play.levelImagesSub" : "play.levelImagesStarting";
    subValues = { done: state.levelImages.done, total: state.levelImages.total };
  } else if (isInstalled() && fromKit && state.game === "idle" && !state.runtime.installed) {
    // From the kit the button installs first, and says so; it turns to Play once installed.
    label = "play.installRuntime";
    sub = "play.installRuntimeSub";
  } else if (isInstalled() && fromKit && state.game === "idle" && state.runtime.updateAvailable) {
    label = "play.update";
    sub = state.runtime.updateKind === "link" ? "play.updateLinkSub" : "play.updateBuildSub";
  } else if (isInstalled()) {
    label = { idle: "play.launch", starting: "play.launching", running: "play.running" }[state.game];
    // The game itself offers every mode, so a button that only plays needs no line under it: the
    // line is there only for something that happens first.
    sub = state.game === "idle" && runtimeNeedsInstall() ? "play.runtimeWillInstall" : null;
  }
  button.querySelector(".btn-launch-label").textContent = t(label);
  const subLine = document.getElementById("launch-sub");
  subLine.hidden = !sub;
  subLine.textContent = sub ? t(sub, subValues) : "";
  document.getElementById("level-images-cancel").hidden = !(isInstalled() && upscaling);
  renderLogState();

  // macOS: the chip is the GPU too, "Apple M4 · 24 GB · Metal". Linux and Windows: the processor
  // and memory ("AMD Ryzen 7 · 32 GB") and the graphics cards apart. A browser cannot tell, so it
  // names the platform only.
  const { chip, memoryGb, gpus = [] } = state.system ?? {};
  const memory = memoryGb ? `${memoryGb} GB` : null;
  document.getElementById("status-cpu").hidden = !pc;
  if (pc) {
    document.getElementById("status-cpu-detail").textContent = [chip ?? `${pcName} PC`, memory].filter(Boolean).join(" · ");
    document.getElementById("status-gpu-detail").textContent = gpus.length
      ? t("status.gpuValueLinux", { gpu: gpus.join(" + ") })
      : t("status.gpuUnknown");
  } else {
    const machine = [chip ?? "Apple Silicon", memory].filter(Boolean).join(" · ");
    document.getElementById("status-gpu-detail").textContent = t("status.gpuValue", { machine });
  }

  renderReleaseNotes();
  renderBuildCard();

  document.getElementById("launcher-version").textContent = t("rail.launcherVersion", { version: state.launcherVersion });
  document.getElementById("runtime-version").textContent = t("rail.runtimeVersion", { version: RUNTIME_VERSION });
};

/** Writes the log header message (kept as a key, so it follows language changes). */
const renderLogState = () => {
  const el = document.getElementById("game-log-state");
  const log = state.logState;
  el.textContent = log ? t(log.key, log.vars) : "";
  el.dataset.state = log?.tone ?? "";
};

/** Sets the log header message and shows the panel. */
const setLogState = (key, tone = "", vars = {}) => {
  state.logState = { key, tone, vars };
  document.getElementById("game-log").hidden = false;
  renderLogState();
};

/**
 * Lines of game output not drawn yet. The game prints many lines while it runs, and drawing each
 * as it arrives makes the web view lay the page out again every time: they are drawn together, once
 * per frame while the window is in front, once a second while it is behind another window, and not
 * at all while it is minimized or hidden, until it comes back (flushLogLines).
 */
let pendingLogLines = [];
let logFlushScheduled = false;

/** Draws the pending lines in one go, dropping the oldest beyond MAX_LOG_LINES. */
const flushLogLines = () => {
  logFlushScheduled = false;
  if (!pendingLogLines.length || document.hidden) return;
  const body = document.getElementById("game-log-body");
  // Follow the end only if the user has not scrolled up to read something.
  const atEnd = body.scrollTop + body.clientHeight >= body.scrollHeight - 4;
  const rows = document.createDocumentFragment();
  for (const { stream, line } of pendingLogLines) {
    const row = document.createElement("span");
    row.className = stream;
    row.textContent = `${line}\n`;
    rows.appendChild(row);
  }
  pendingLogLines = [];
  body.appendChild(rows);
  while (body.childElementCount > MAX_LOG_LINES) body.firstElementChild.remove();
  if (atEnd) body.scrollTop = body.scrollHeight;
};

/** Schedules drawing the pending lines, as soon as the window can show them (see pendingLogLines). */
const scheduleLogFlush = () => {
  if (logFlushScheduled || !pendingLogLines.length || document.hidden) return;
  logFlushScheduled = true;
  if (windowFocused) requestAnimationFrame(flushLogLines);
  else setTimeout(flushLogLines, 1000);
};
document.addEventListener("visibilitychange", scheduleLogFlush);
window.addEventListener("focus", scheduleLogFlush);

/** Appends one line of game output; it is drawn with the others pending (scheduleLogFlush). */
const appendLogLine = ({ stream, line }) => {
  pendingLogLines.push({ stream, line });
  // Only the newest lines would be kept once drawn.
  if (pendingLogLines.length > MAX_LOG_LINES) pendingLogLines.splice(0, pendingLogLines.length - MAX_LOG_LINES);
  scheduleLogFlush();
};

/** Translation key and values for a launch error from platform.launchGame. */
const launchErrorMessage = (error) => {
  switch (error?.kind) {
    case "runtimeMissing":
      return ["log.runtimeMissing", {}];
    case "alreadyRunning":
      return ["log.alreadyRunning", {}];
    case "savesUnavailable":
      return ["log.savesUnavailable", { detail: error?.detail ?? "" }];
    case "dlcPatch":
      return ["log.dlcPatch", { detail: error?.detail ?? "" }];
    default:
      return ["log.startFailed", { detail: error?.detail ?? String(error) }];
  }
};

/** Whether the game may open: when files of its save are missing the player is told, and says it. */
const playsAnyway = async (otherSave) => {
  const missing = await saveFilesMissing(otherSave).catch((error) => {
    console.warn("Whether files of the save are missing could not be known:", error?.detail ?? error);
    return false;
  });
  return !missing || notices.ask({ title: () => t("progress.bad.title"), text: () => [t("progress.bad.lost")] });
};

/**
 * The main button either opens the Installation view (no game files yet) or starts the game. The
 * game's output fills the log panel; its end re-enables the button.
 */
/**
 * Starts the game as the Play button does, installing the runtime first when needed. With
 * `joinCode` (a friend's room or an invitation's, friends.js) the game joins that room once its
 * main menu is up; the result is whether the game started. With `otherSave` it opens the save here that
 * the account does not use (accountProgress.js), once and without online; the next Play is the account's.
 */
const startGame = async (joinCode = null, otherSave = false) => {
  // A newer launcher is downloading: it restarts the launcher, so the game does not start now.
  if (state.updateProgress !== null) return false;
  // A newer launcher was found and the player has not answered yet: Play asks first. Joining a
  // room needs online, which an old launcher does not have, so it asks even after "Later".
  const offline = playsOffline(state.update);
  if (updateBlocksPlay(state.update, state.updateFailed, state.updateDeferred) || (offline && joinCode)) {
    console.info(`Play waits for the update ${state.update.version}: asking the player.`);
    askForUpdate();
    return false;
  }
  if (!isInstalled()) {
    showView("install");
    document.getElementById("pick-game").focus();
    return false;
  }
  // Building from the kit takes minutes: the button then only builds, and turns to Play once the
  // build is done, so the game does not start while the player may have stepped away. A project
  // build installs in a second, and Play goes on to start the game.
  if (runtimeNeedsInstall() && state.runtime.source === "kit") {
    await runRuntimeInstall();
    return false;
  }
  document.getElementById("game-log-body").replaceChildren();
  pendingLogLines = [];
  state.game = "starting";
  renderPlay();
  if (runtimeNeedsInstall() && !(await runRuntimeInstall())) {
    state.game = "idle";
    renderPlay();
    return false;
  }
  setLogState("log.starting");
  renderPlay();
  try {
    // The native side reads whose save it is from the saved settings.
    if (saveTimer) await persistNow();
    if (!(await playsAnyway(otherSave))) {
      state.game = "idle";
      setLogState("progress.bad.lost", "error");
      renderPlay();
      return false;
    }
    // With an update pending the game starts without online (system link), see update.js.
    if (offline) console.info(`Starting the game offline: launcher update ${state.update.version} pending.`);
    await launchGame(joinCode, offline, otherSave);
    state.game = "running";
    setLogState("log.running");
  } catch (error) {
    state.game = "idle";
    const [key, vars] = launchErrorMessage(error);
    setLogState(key, "error", vars);
  }
  renderPlay();
  return state.game === "running";
};

const setupLaunch = () => {
  document.getElementById("launch").addEventListener("click", () => startGame());

  onGameOutput((output) => appendLogLine(output));
  onGameRestart(() => {
    state.game = "running";
    setLogState("log.restarting");
    renderPlay();
  });
  onGameExit(({ code, success }) => {
    state.game = "idle";
    if (success) setLogState("log.exitOk", "ok");
    else if (code == null) setLogState("log.exitSignal", "error");
    else if (SAVE_EXIT_TEXTS[code]) {
      setLogState(SAVE_EXIT_TEXTS[code], "error");
      toast(t(SAVE_EXIT_TEXTS[code]));
    } else setLogState("log.exitError", "error", { code });
    renderPlay();
    // The game may have unlocked achievements, and sent what was earned.
    refreshAchievements();
    lookAtProgress();
    // Starting the game prepares the add-ons' patch: their state may have changed.
    refreshDlc();
  });

  document.getElementById("game-log-hide").addEventListener("click", () => {
    document.getElementById("game-log").hidden = true;
  });
};

/**
 * Installs or updates the runtime, reporting progress in the log panel. Resolves to whether it
 * succeeded.
 */
const runRuntimeInstall = async () => {
  const fromKit = state.runtime.source === "kit";
  let installed = false;
  state.installingRuntime = true;
  state.runtimeInstallError = null;
  state.buildProgress = null;
  if (fromKit) {
    // A build from the kit shows its own card with a bar on Play, not the game log.
    state.build = { tracker: createBuildTracker(), failed: null };
    state.build.tracker.update({ phase: "preparing" }, Date.now());
    startBuildTicker();
  } else {
    setLogState("log.installingRuntime");
  }
  renderInstall();
  renderPlay();
  try {
    state.runtime = await installRuntime();
    state.build = null;
    toast(t("toast.runtimeInstalled"));
    // The runtime reads the achievements, so they can show now.
    refreshAchievements();
    refreshGpus();
    // An add-on that waited for this runtime can be prepared now.
    refreshDlc();
    installed = true;
    return true;
  } catch (error) {
    const [key, vars] = buildErrorMessage(error);
    state.runtimeInstallError = { kind: error?.kind ?? null, key, vars, log: error?.detail?.log ?? null };
    if (fromKit) state.build = { ...state.build, failed: state.runtimeInstallError };
    else setLogState(key, "error", vars);
    if (error?.kind === "noCompiler") refreshCompiler();
    return false;
  } finally {
    state.installingRuntime = false;
    state.buildProgress = null;
    renderInstall();
    renderPlay();
    // An update found during the build was waiting for it.
    renderUpdate();
    // The runtime exports the level images, so their upscale comes right after it, once the
    // install no longer holds it back.
    if (installed) {
      runLevelImages();
      lookAtProgress();
    }
  }
};

/** localStorage key set while a level images' upscale has pictures left to make. */
const LEVEL_IMAGES_PENDING_KEY = "azura.levelImagesPending";

/**
 * The installation step that upscales the game's level images for the loading screen
 * (level_images.rs): after the runtime is installed or updated, after a new pack, and at start-up
 * when an earlier step was cancelled or cut short. Play waits for it; a cancelled step lets the
 * game play with the runtime's softened pictures and goes on at the next start.
 */
const runLevelImages = async () => {
  // Marked first: a step that cannot run now (the game is open, the runtime is being built or is
  // older than the launcher's, an update prepares the game) runs at the next chance instead.
  localStorage.setItem(LEVEL_IMAGES_PENDING_KEY, "1");
  const hold = levelImagesHold({
    status: state.levelImages.status,
    game: state.game,
    runtime: state.runtime,
    installingRuntime: state.installingRuntime,
    updatePreparing: state.updatePreparing,
  });
  if (hold) {
    console.info(`Level images: not started now (${hold}); kept for later.`);
    return;
  }
  let available = false;
  try {
    available = (await levelImagesState()).available;
  } catch (error) {
    console.warn("Reading the level images' state failed:", error);
  }
  if (!available) return;
  state.levelImages = { status: "running", done: 0, total: 0 };
  renderPlay();
  try {
    const outcome = await upscaleLevelImages();
    console.info(
      `Level images: ${outcome.done} of ${outcome.total} ready (${outcome.made} made, ${outcome.failed} failed) in ${outcome.seconds.toFixed(1)} s`,
    );
    if (!outcome.cancelled && outcome.failed === 0) localStorage.removeItem(LEVEL_IMAGES_PENDING_KEY);
  } catch (error) {
    console.warn("The level images' upscale failed:", error);
  } finally {
    state.levelImages = { status: "idle", done: 0, total: 0 };
    renderPlay();
  }
};

/**
 * Starts the level images' upscale when it is due (levelImagesDue): at this window's start, and
 * after an update's Game step, which holds back the start's one while it prepares the game.
 */
const resumeLevelImages = () =>
  levelImagesState()
    .then((step) => {
      if (levelImagesDue(step, Boolean(localStorage.getItem(LEVEL_IMAGES_PENDING_KEY)))) runLevelImages();
    })
    .catch((error) => console.warn("Reading the level images' state failed:", error));

/** Redraws the build's bar and time left every second while a build runs (the time moves on even
 * when no file finishes). */
let buildTicker = null;
const startBuildTicker = () => {
  clearInterval(buildTicker);
  buildTicker = setInterval(() => {
    if (!state.installingRuntime) {
      clearInterval(buildTicker);
      buildTicker = null;
    }
    renderBuildCard();
  }, 1000);
};

/** "1 min 10 s", "45 s": a duration in the reader's language. */
const formatDuration = (ms) => {
  const seconds = Math.max(1, Math.round(ms / 1000));
  const unit = (value, name) => new Intl.NumberFormat(getLocale(), { style: "unit", unit: name, unitDisplay: "short" }).format(value);
  if (seconds < 60) return unit(seconds, "second");
  const minutes = Math.floor(seconds / 60);
  const rest = seconds % 60;
  return rest ? `${unit(minutes, "minute")} ${unit(rest, "second")}` : unit(minutes, "minute");
};

/**
 * Writes the build card on Play (the step, the bar, the percentage and the time left, or why it
 * failed with a retry and the log) and the bar in the Installation view.
 */
const renderBuildCard = () => {
  const build = state.build;
  const card = document.getElementById("build-card");
  const installBar = document.getElementById("install-build-bar");
  card.hidden = !build;
  installBar.hidden = !build || Boolean(build.failed);
  if (!build) return;
  const now = Date.now();
  const tracker = build.tracker;
  const failed = build.failed;
  const percent = tracker.percent(now);
  card.classList.toggle("is-failed", Boolean(failed));
  document.getElementById("build-card-title").textContent = t(failed ? "build.failedTitle" : "build.title");
  document.getElementById("build-card-percent").textContent = failed
    ? ""
    : new Intl.NumberFormat(getLocale(), { style: "percent" }).format(percent / 100);
  document.getElementById("build-card-bar").style.width = `${percent}%`;
  installBar.firstElementChild.style.width = `${percent}%`;
  let detail;
  if (failed) {
    detail = t(failed.key, failed.vars);
  } else {
    const progress = state.buildProgress ?? { phase: tracker.phase, done: 0, total: 0 };
    const step = t(BUILD_PHASE_KEYS[progress.phase] ?? "log.buildPreparing", { done: progress.done, total: progress.total });
    const remaining = tracker.remainingMs(now);
    detail = `${step} · ${remaining === null ? t("build.estimating") : t("build.remaining", { time: formatDuration(remaining) })}`;
  }
  document.getElementById("build-card-detail").textContent = detail;
  document.getElementById("build-card-actions").hidden = !failed;
  document.getElementById("build-card-log").hidden = !failed?.log;
};

/** Translation key of each step of a kit build, for the log header and the Installation view. */
const BUILD_PHASE_KEYS = {
  preparing: "log.buildPreparing",
  translating: "log.buildTranslating",
  compiling: "log.buildCompiling",
  linking: "log.buildLinking",
  installing: "log.buildInstalling",
};

/** Translation key and values for a failed runtime install or build (see platform.installRuntime). */
const buildErrorMessage = (error) => {
  const detail = error?.detail;
  switch (error?.kind) {
    case "noCompiler":
      return ["log.buildNoCompiler", {}];
    case "noKit":
      return ["log.buildNoKit", {}];
    case "wrongKit":
      return ["log.buildWrongKit", { detail: detail?.reason ?? "" }];
    case "unsupportedGame":
      return ["log.buildUnsupportedGame", {}];
    case "notEnoughSpace":
      return ["log.buildNoSpace", { needed: detail?.neededMb ?? 0, free: detail?.freeMb ?? 0 }];
    case "stepFailed":
      return ["log.buildStepFailed", {
        step: t(`log.buildStep.${detail?.phase ?? "preparing"}`),
        summary: detail?.summary ?? "",
        log: detail?.log ?? "",
      }];
    case "alreadyRunning":
      return ["log.buildBusy", {}];
    default:
      return ["log.installFailed", { detail: typeof detail === "string" ? detail : String(error) }];
  }
};

/** Shows a kit build's progress in the log header and the Installation view. */
const setupBuildProgress = () => {
  onRuntimeBuildProgress?.((progress) => {
    state.buildProgress = progress;
    state.build?.tracker.update(progress, Date.now());
    renderBuildCard();
    renderInstall();
  });
  document.getElementById("build-card-retry").addEventListener("click", () => {
    state.build = null;
    renderBuildCard();
    runRuntimeInstall();
  });
  document.getElementById("build-card-log").addEventListener("click", () => {
    if (state.build?.failed?.log) showBuildLog(state.build.failed.log).catch((error) => console.error(error));
  });
  document.getElementById("install-runtime-log").addEventListener("click", () => {
    if (state.runtimeInstallError?.log) showBuildLog(state.runtimeInstallError.log).catch((error) => console.error(error));
  });
  // The details stay selectable in their box, so a failed copy still leaves a way to take them.
  const copyReport = document.getElementById("edition-report-copy");
  copyReport.addEventListener("click", async () => {
    const report = editionReport(state.gameCheck);
    if (!report) return;
    try {
      await navigator.clipboard.writeText(report);
      copyReport.textContent = t("install.editionReportCopied");
      setTimeout(() => (copyReport.textContent = t("install.editionReportCopy")), EDITION_REPORT_COPIED_MS);
    } catch (error) {
      // Without clipboard access the details are selected instead, ready for Cmd/Ctrl+C.
      console.error("Could not copy the edition report:", error);
      window.getSelection()?.selectAllChildren(document.getElementById("edition-report-details"));
    }
  });
  // Unsupported editions are reported on Alboria's official Discord, where the details are pasted.
  document.getElementById("edition-report-open").addEventListener("click", () => {
    openAlboriaDiscord().catch((error) => console.error(error));
  });
};

/** How often the status is checked while Apple's install window is open, and for how long. */
const APPLE_TOOLS_POLL_MS = 5000;
const APPLE_TOOLS_POLL_LIMIT_MS = 60 * 60 * 1000;

/** Writes the compiler's state into its Installation panel: what was found, and how to install it. */
const renderCompiler = () => {
  const status = state.compiler;
  const line = document.getElementById("compiler-check");
  const install = document.getElementById("install-compiler");
  const manual = document.getElementById("compiler-manual");
  const action = state.compilerAction;
  const ready = status?.status === "ready";
  line.dataset.state = ready ? "ok" : status ? "error" : "";
  if (action === "waitingForApple") line.textContent = t("install.compilerWaitingApple");
  else if (action === "installing") line.textContent = t("install.compilerInstalling");
  else if (!status || action === "checking") line.textContent = t("install.compilerChecking");
  else if (ready) line.textContent = t("install.compilerReady", { version: status.version });
  else if (status.found) line.textContent = t("install.compilerUnusable", { found: status.found, problem: status.problem ?? "" });
  else line.textContent = t("install.compilerMissing");

  const kind = status?.install?.kind;
  install.hidden = ready || !status || kind === "manual";
  install.disabled = action !== "";
  const installLabel = {
    appleCommandLineTools: "install.compilerInstallApple",
    winget: "install.compilerInstallWindows",
  }[kind] ?? "install.compilerInstallPackage";
  install.textContent = t(installLabel);
  document.getElementById("recheck-compiler").disabled = action !== "";
  manual.hidden = ready || !status?.manual;
  document.getElementById("compiler-manual-command").textContent = status?.manual ?? "";
  // Where and how to run the manual command on systems that need more than the command itself.
  const note = document.getElementById("compiler-manual-note");
  const noteKey = { steamos: "install.compilerManualSteamOS" }[status?.manualNote];
  note.hidden = manual.hidden || !noteKey;
  note.textContent = noteKey ? t(noteKey) : "";
};

/** Checks the compiler again and redraws what shows it. */
const refreshCompiler = async () => {
  try {
    state.compiler = await getCompilerStatus();
  } catch (error) {
    console.error("Checking the compiler failed:", error);
  }
  renderCompiler();
  // A failure for want of a compiler no longer applies once there is one.
  if (state.compiler?.status === "ready" && state.runtimeInstallError?.kind === "noCompiler") {
    state.runtimeInstallError = null;
  }
  // Install waits for a working compiler (renderInstall).
  renderInstall();
  renderPlay();
};

/**
 * Wires the compiler panel. Installing on macOS opens Apple's window and returns at once, so the
 * status is checked every few seconds until the tools are there or Apple's installer is closed
 * without installing them; on Linux the package manager runs to the end first.
 */
const setupCompiler = () => {
  document.getElementById("recheck-compiler").addEventListener("click", async () => {
    state.compilerAction = "checking";
    renderCompiler();
    await refreshCompiler();
    state.compilerAction = "";
    renderCompiler();
  });

  document.getElementById("install-compiler").addEventListener("click", async () => {
    const apple = state.compiler?.install?.kind === "appleCommandLineTools";
    state.compilerAction = apple ? "waitingForApple" : "installing";
    renderCompiler();
    try {
      await installCompiler();
      if (apple) {
        // Until the tools are there, or Apple's installer has closed without installing them.
        const start = Date.now();
        while (Date.now() - start < APPLE_TOOLS_POLL_LIMIT_MS) {
          await new Promise((resolve) => setTimeout(resolve, APPLE_TOOLS_POLL_MS));
          state.compiler = await getCompilerStatus();
          if (state.compiler.status === "ready" || !state.compiler.installerRunning) break;
        }
      } else {
        state.compiler = await getCompilerStatus();
      }
      if (state.compiler?.status === "ready") toast(t("toast.compilerInstalled", { version: state.compiler.version }));
    } catch (error) {
      toast(t("toast.compilerInstallFailed", { detail: String(error) }));
      await refreshCompiler();
    } finally {
      state.compilerAction = "";
      renderCompiler();
      renderPlay();
    }
  });
};

/** Downloadable content panel: what is installed, and whether RAAM's Shadow can be played. */
const dlc = { state: null, installing: null };
/** One row of the downloadable content list: a light (its state), the name and a line under it. */
const dlcRow = (name, detail, rowState, onRemove = null) => {
  const row = document.createElement("div");
  row.className = "status";
  row.dataset.state = rowState;
  const dot = document.createElement("span");
  dot.className = "dot";
  const text = document.createElement("div");
  const title = document.createElement("strong");
  title.textContent = name;
  const line = document.createElement("span");
  line.className = "status-detail";
  line.textContent = detail;
  text.append(title, line);
  row.append(dot, text);
  if (onRemove) {
    const remove = document.createElement("button");
    remove.className = "btn btn-small";
    remove.textContent = t("install.dlcRemove");
    remove.disabled = dlc.installing;
    remove.addEventListener("click", onRemove);
    row.append(remove);
  }
  return row;
};

/** Removes an installed downloadable content and shows the result. */
const removeDlcEntry = async (id) => {
  try {
    await removeDlc(id);
    toast(t("install.dlcRemoved", { name: t(`install.dlcNames.${id}`) }));
  } catch (error) {
    toast(t("install.dlcRemoveFailed", { detail: String(error) }));
  }
  await refreshDlc();
};

/**
 * The downloadable content list: each of Gears of War 3's, with a green light when it is ready, an
 * amber one while a package installs, a steady amber one when it is installed and only waits for the
 * runtime to be updated, and a red one otherwise (not installed, or not playable yet), then the installed packages the list does not identify.
 */
const renderDlc = () => {
  const list = document.getElementById("dlc-list");
  const button = document.getElementById("add-dlc");
  if (!list || !button) return;
  button.disabled = dlc.installing;
  const rows = [];
  if (dlc.installing) rows.push(dlcRow(dlc.installing, t("install.dlcStatus.installing"), "progress"));
  for (const entry of dlc.state?.entries ?? []) {
    const rowState =
      entry.status === "ready" || entry.status === "installed" ? "ok" : entry.status === "needsRuntime" ? "pending" : "warn";
    const installed = entry.status !== "notInstalled";
    rows.push(
      dlcRow(
        t(`install.dlcNames.${entry.id}`),
        // Why the patch could not be made, when the launcher knows it.
        entry.detail
          ? t("install.dlcStatus.unsupportedDetail", { detail: entry.detail })
          : t(`install.dlcStatus.${entry.status}`),
        rowState,
        installed ? () => removeDlcEntry(entry.id) : null,
      ),
    );
  }
  if (dlc.state?.otherPackages) {
    rows.push(dlcRow(t("install.dlcOthers"), t("install.dlcOthersCount", { count: dlc.state.otherPackages }), "ok"));
  }
  list.replaceChildren(...rows);
  list.hidden = rows.length === 0;
};
const refreshDlc = async () => {
  try {
    dlc.state = await dlcState();
  } catch {
    dlc.state = null;
  }
  renderDlc();
};

/** Writes the folder path and the result of its check into the Installation view. */
const renderInstall = () => {
  const check = state.gameCheck;
  const pathField = document.getElementById("game-path");
  pathField.value = check?.folder ?? "";
  // Long paths are cut off in the field; the tooltip shows them whole.
  pathField.title = pathField.value;

  const [runtimeKey, runtimeTone] = runtimeState();
  const runtimeLine = document.getElementById("runtime-check");
  const progress = state.buildProgress;
  // A build from the kit needs a working compiler: without one, Install cannot work, so it waits
  // for the compiler (whose panel below is highlighted) instead of failing at once.
  const needsCompiler =
    state.runtime.source === "kit" && runtimeNeedsInstall() && Boolean(state.compiler) && state.compiler.status !== "ready";
  const failure = state.installingRuntime ? null : state.runtimeInstallError;
  if (state.installingRuntime && progress) {
    runtimeLine.dataset.state = runtimeTone;
    runtimeLine.textContent = t(BUILD_PHASE_KEYS[progress.phase] ?? "log.buildPreparing", { done: progress.done, total: progress.total });
  } else if (failure) {
    // The failure is shown here too, not only on the Play view's build card.
    runtimeLine.dataset.state = "error";
    runtimeLine.textContent = t(failure.key, failure.vars);
  } else if (needsCompiler) {
    runtimeLine.dataset.state = "warn";
    runtimeLine.textContent = t("install.runtimeNeedsCompiler");
  } else {
    runtimeLine.dataset.state = runtimeTone;
    runtimeLine.textContent = t(runtimeKey);
  }
  document.getElementById("install-runtime-log").hidden = !failure?.log;
  document.getElementById("compiler-panel").classList.toggle("is-attention", needsCompiler);
  const runtimeButton = document.getElementById("install-runtime");
  runtimeButton.hidden = !state.runtime.buildFound;
  runtimeButton.disabled =
    state.installingRuntime || state.game !== "idle" || !runtimeNeedsInstall() || needsCompiler;
  runtimeButton.textContent = t(
    state.installingRuntime ? "install.installingRuntime" : state.runtime.installed ? "install.updateRuntime" : "install.installRuntime",
  );

  const line = document.getElementById("game-check");
  line.hidden = !check;
  const report = editionReport(check);
  document.getElementById("edition-report").hidden = !report;
  document.getElementById("edition-report-details").textContent = report ?? "";
  if (!check) return;
  line.dataset.state = check.status === "ok" ? "ok" : "error";
  // Every check field (titleId, mediaId, versionName, ...) is available to the message.
  line.textContent = t(`install.${check.status}`, check);
};

/**
 * The details a player reports an unsupported edition with, or null for any other check. In
 * English whatever the launcher's language, since they are pasted into the project's issues.
 */
const editionReport = (check) => {
  if (check?.status !== "unsupportedVersion") return null;
  return [
    `Media ID: ${check.mediaId}`,
    `default.xex SHA-256: ${check.xexSha256}`,
    `Image SHA-256 (after the header): ${check.imageSha256}`,
    `Languages: ${check.languages.join(", ") || "none found"}`,
    `Launcher: ${state.launcherVersion}`,
  ].join("\n");
};

/** How long the copy button says the details were copied. */
const EDITION_REPORT_COPIED_MS = 2000;

/**
 * Fills the game language selector with the languages found in the game folder. Without a folder
 * (or with one that has no language files) it shows a single disabled hint instead.
 */
const renderGameLanguages = () => {
  const select = document.getElementById("game-language");
  const languages = state.gameCheck?.languages ?? [];
  select.replaceChildren();
  select.disabled = languages.length === 0;
  if (select.disabled) {
    select.add(new Option(t("install.chooseFolderFirst"), ""));
    return;
  }
  if (!state.gameLanguageChosen || !languages.includes(state.gameLanguage)) {
    state.gameLanguage = defaultGameLanguage(languages, getLocale());
    state.gameLanguageChosen = false;
  }
  for (const code of languages) {
    select.add(new Option(gameLanguageName(code), code));
  }
  select.value = state.gameLanguage;
};

/** Stores a folder check, saves the folder when it is valid and refreshes the views. */
const applyGameCheck = (check) => {
  state.gameCheck = check;
  const newGame = check.status === "ok" && check.folder !== state.savedGameFolder;
  if (newGame) {
    state.savedGameFolder = check.folder;
    persist();
  }
  renderInstall();
  renderGameLanguages();
  renderPlay();
  refreshAchievements();
  // Another copy of the game has its own pictures: the upscale goes over them (it redoes only
  // those whose source changed).
  if (newGame) runLevelImages();
};

/**
 * Wires the game pickers: a folder, a disc image (.iso), or either dropped on the Installation
 * view. A failed check keeps the previous valid game in the settings, so a wrong pick never makes
 * the launcher forget a working installation on its next start.
 */
const setupInstall = () => {
  const buttons = [document.getElementById("pick-game"), document.getElementById("pick-game-image")];
  const choose = async (pick) => {
    buttons.forEach((button) => (button.disabled = true));
    try {
      const check = await pick();
      if (!check) return; // The user cancelled the picker.
      applyGameCheck(check);
      if (!isNativeApp) toast(t("toast.pick"));
    } catch (error) {
      console.error("Game picker failed:", error);
    } finally {
      buttons.forEach((button) => (button.disabled = false));
    }
  };
  buttons[0].addEventListener("click", () => choose(pickGameFolder));
  buttons[1].addEventListener("click", () => choose(pickGameImage));
  onPathDropped((path) => {
    if (document.querySelector('.view[data-view="install"]').classList.contains("is-active")) {
      choose(() => checkGameFolder(path));
    }
  });

  document.getElementById("install-runtime").addEventListener("click", () => runRuntimeInstall());

  document.getElementById("add-dlc")?.addEventListener("click", async () => {
    const pkg = await pickDlcPackage();
    if (!pkg) return;
    // The package's file name names its row while it installs (what it is, the runtime tells after).
    dlc.installing = pkg.split(/[\\/]/).pop();
    renderDlc();
    try {
      const name = await installDlc(pkg);
      toast(t("install.dlcInstalled", { name }));
      // A pack brings its own level images: the upscale makes those (and only those).
      runLevelImages();
    } catch (error) {
      toast(t("install.dlcFailed", { detail: String(error) }));
    }
    dlc.installing = null;
    await refreshDlc();
  });
  refreshDlc();
};

/** Checks the folder saved in an earlier session, if any, and shows the result. */
const restoreGameFolder = async (folder) => {
  if (!folder) return;
  state.savedGameFolder = folder;
  try {
    applyGameCheck(await checkGameFolder(folder));
  } catch (error) {
    console.error("Folder check failed:", error);
  }
};

/** Takes the graphics settings as stored. */
const applyStoredGraphics = (settings) => {
  // A value the game's menu does not offer (set by hand) reads as Automatic, as in the runtime.
  const stored = settings.graphics?.renderResolution;
  state.renderResolution = scaleOfResolution(stored) ? stored : "auto";
  state.fullscreen = Boolean(settings.fullscreen);
  state.gpu = settings.gpu ?? null;
  state.minimizeWhilePlaying = settings.minimizeWhilePlaying ?? true;
  state.prepareShaders = settings.prepareShaders ?? true;
  state.overlayKey = settings.overlayKey ?? "F1";
};

/**
 * Text of a resolution scale: "2560 × 1440 (2×)", "1920 × 1080 (1,5×)" with the decimal separator of
 * the launcher's language, or "1280 × 720 · original" for 1.
 */
const resolutionLabel = (scale) => {
  const { width, height } = renderSize(scale);
  const size = `${width} × ${height}`;
  return scale === 1
    ? `${size} · ${t("graphics.original")}`
    : `${size} (${scale.toLocaleString(getLocale())}×)`;
};

/** Writes the current graphics state into the controls. */
const renderGraphics = () => {
  const select = document.getElementById("resolution-scale");
  select.replaceChildren();
  select.add(new Option(t("graphics.resolutionAuto", { size: resolutionLabel(resolveAutoScale()) }), "auto"));
  const scales = resolutionScalesFor(state.system?.os);
  for (const scale of scales) select.add(new Option(resolutionLabel(scale), resolutionValue(scale)));
  // A resolution this platform does not offer shows as Automatic.
  const offered = scales.some((scale) => resolutionValue(scale) === state.renderResolution);
  select.value = offered ? state.renderResolution : "auto";
  document.getElementById("display-mode").value = state.fullscreen ? "fullscreen" : "windowed";
  document.getElementById("while-playing").value = state.minimizeWhilePlaying ? "minimize" : "keepOpen";
  document.getElementById("prepare-shaders").value = state.prepareShaders ? "yes" : "no";
  document.getElementById("overlay-key").value = state.overlayKey;
  renderGpuChoice();
  syncMirrors();
};

/** The preparation of the shaders: its line on the Play page, and its setting where it can be done. */
const renderPrepare = () => {
  const { view } = state.prepare;
  // The setting is asked here too: it reaches prepare.rs when it is saved, a moment after the choice.
  const { setting, line } = prepareShown({ ...state.prepare, on: state.prepareShaders, game: state.game });
  document.getElementById("prepare-field").hidden = !setting;
  const box = document.getElementById("prepare-line");
  box.hidden = !line;
  if (!line) return;
  box.dataset.look = line.look;
  // Written only when they change: a screen reader reads them out each time.
  const write = (id, text) => {
    const element = document.getElementById(id);
    if (element.textContent !== text) element.textContent = text;
  };
  write("prepare-title", t(line.title));
  write("prepare-text", t(line.text, { size: spaceToFree(view.missingBytes ?? 0, getLocale()) }));
  const button = document.getElementById("prepare-button");
  button.hidden = !line.button;
  button.dataset.action = line.button ?? "";
  if (line.button) write("prepare-button", t(`prepare.${line.button}`));
  const progress = document.getElementById("prepare-progress");
  progress.hidden = line.bar === null;
  if (line.bar === null) return;
  const percent = wholePercent(line.bar);
  const bar = progress.querySelector(".build-bar");
  bar.setAttribute("aria-valuenow", String(Math.round(percent * 100)));
  bar.firstElementChild.style.width = `${line.bar * 100}%`;
  write("prepare-percent", new Intl.NumberFormat(getLocale(), { style: "percent" }).format(percent));
};

/** Starts the preparation of the shaders and follows it (prepare.rs decides whether there is any). */
const setupPrepare = async () => {
  const button = document.getElementById("prepare-button");
  button.addEventListener("click", () => {
    const act = { pause: pausePrepare, resume: resumePrepare, resumeNow: resumePrepare, retry: retryPrepare }[button.dataset.action];
    act?.().catch((error) => console.error("The preparation of the shaders did not take it:", error));
  });
  try {
    await openPrepare((view) => {
      const line = prepareLine(view, state.prepare.place);
      // Each piece of work has its own bar: one that ended, or was let go, starts from nothing.
      state.prepare.place = line?.bar ?? 0;
      state.prepare.view = view;
      renderPrepare();
    });
  } catch (error) {
    console.error("The preparation of the shaders cannot be followed:", error);
  }
};

/** The graphics card choice, shown only when the computer has two or more cards. */
const renderGpuChoice = () => {
  const field = document.getElementById("gpu-field");
  field.hidden = !gpuChoiceVisible(state.gpus);
  if (field.hidden) return;
  const kindLabels = { discrete: t("graphics.gpuDiscrete"), integrated: t("graphics.gpuIntegrated") };
  const gpus = choosableGpus(state.gpus);
  const automatic = gpus.find((gpu) => gpu.uuid === state.gpus.automatic);
  const select = document.getElementById("gpu-choice");
  select.replaceChildren();
  select.add(
    new Option(
      t("graphics.gpuAuto", { name: automatic ? gpuLabel(automatic, kindLabels) : "…" }),
      "auto",
    ),
  );
  for (const gpu of gpus) select.add(new Option(gpuLabel(gpu, kindLabels), gpu.uuid));
  select.value = selectedGpu(state.gpu, state.gpus);
};

/** Asks the runtime for the graphics cards (it must be installed), then shows the choice. */
const refreshGpus = async () => {
  if (!state.runtime?.installed) return;
  try {
    state.gpus = await listGpus();
  } catch (error) {
    console.error("Listing the graphics cards failed:", error);
    state.gpus = { devices: [], automatic: null };
  }
  renderGpuChoice();
};

/** Wires the graphics controls; every change is saved. */
const setupGraphics = () => {
  mirrorSelects(document.querySelector('.view[data-view="graphics"]'));
  const resolution = document.getElementById("resolution-scale");
  resolution.addEventListener("change", () => {
    state.renderResolution = resolution.value;
    persist();
  });

  const displayMode = document.getElementById("display-mode");
  displayMode.addEventListener("change", () => {
    state.fullscreen = displayMode.value === "fullscreen";
    persist();
  });

  // The keys the overlay can take (settings.rs OVERLAY_KEYS): F3, F4 and F7 are the runtime's.
  const overlayKey = document.getElementById("overlay-key");
  for (const key of ["F1", "F2", "F5", "F6", "F8", "F9", "F10", "F11", "F12"]) overlayKey.add(new Option(key, key));
  overlayKey.value = state.overlayKey;
  overlayKey.addEventListener("change", () => {
    state.overlayKey = overlayKey.value;
    persist();
  });

  const whilePlaying = document.getElementById("while-playing");
  whilePlaying.addEventListener("change", () => {
    state.minimizeWhilePlaying = whilePlaying.value === "minimize";
    persist();
  });

  const prepareShaders = document.getElementById("prepare-shaders");
  prepareShaders.addEventListener("change", () => {
    state.prepareShaders = prepareShaders.value === "yes";
    persist();
  });

  const gpu = document.getElementById("gpu-choice");
  gpu.addEventListener("change", () => {
    state.gpu = gpu.value === "auto" ? null : gpu.value;
    persist();
  });
  onGpuMissing(() => toast(t("toast.gpuMissing")));
};

/** Adds one <option> per supported language to a <select>, labelled with its own name. */
const fillLanguageOptions = (select) => {
  for (const { code, name } of SUPPORTED_LOCALES) {
    select.add(new Option(name, code));
  }
};

/**
 * Builds both language selectors. It runs before the translations load, because the language
 * change listener renders into them. The launcher selector starts with "System (...)", which
 * follows the system language.
 */
const setupLanguages = () => {
  const uiSelect = document.getElementById("ui-language");
  uiSelect.add(new Option("", "auto"));
  fillLanguageOptions(uiSelect);
  uiSelect.addEventListener("change", async () => {
    await setPreference(uiSelect.value);
    persist();
    refreshAchievements();
  });

  const gameSelect = document.getElementById("game-language");
  gameSelect.addEventListener("change", () => {
    state.gameLanguage = gameSelect.value;
    state.gameLanguageChosen = true;
    persist();
    refreshAchievements();
  });
};

/** Updates the "System (...)" option so it names the language the system resolves to. */
const renderLanguageOptions = () => {
  const systemName = SUPPORTED_LOCALES.find(({ code }) => code === systemLocale())?.name ?? "";
  document.querySelector('#ui-language option[value="auto"]').textContent = t("rail.systemLanguage", {
    name: systemName,
  });
};

/**
 * Writes the update button (hidden, "Update to X", disabled while the game runs, or the download
 * progress) and the confirmation under it.
 */
/** The game's state as the update sees it: building the game from its kit also keeps it waiting. */
const gameForUpdate = () => (state.installingRuntime ? "building" : state.game);

const renderUpdate = () => {
  const button = document.getElementById("update-button");
  const view = updateButtonState(state.update, state.updateProgress, gameForUpdate());
  // While the game runs, the update says it waits for it, and why online is off meanwhile.
  const waiting = document.getElementById("update-waiting");
  // After "Later" (or a failed install) it says the game plays without online until it updates.
  // The rail is narrow: one short line, the whole explanation in its title.
  const putOff = state.updateDeferred || state.updateFailed;
  waiting.hidden = !(state.update && (state.game !== "idle" || putOff) && state.updateProgress === null);
  if (!waiting.hidden) {
    waiting.replaceChildren();
    const lead = document.createElement("b");
    lead.textContent = state.update.version;
    waiting.append(lead, " · ", t("update.offlineShort"));
    waiting.title = `${t("update.waitingTitle", { version: state.update.version })} ${t(
      state.game !== "idle" ? "update.waitingGame" : "update.offline",
    )}`;
  }
  button.hidden = view.hidden;
  button.disabled = view.disabled;
  button.title = view.hint ? t(view.hint) : "";
  if (view.hidden) {
    state.updateConfirming = false;
  } else if (view.key === "update.downloading") {
    const percent =
      view.vars.percent < 0 ? "…" : new Intl.NumberFormat(getLocale(), { style: "percent" }).format(view.vars.percent / 100);
    button.textContent = t(view.key, { percent });
  } else {
    button.textContent = t(view.key, view.vars);
  }
  // The confirmation only stands while the update can still start.
  if (!canStartUpdate(state.update, state.updateProgress, gameForUpdate())) state.updateConfirming = false;
  const confirm = document.getElementById("update-confirm");
  confirm.hidden = !state.updateConfirming;
  if (state.updateConfirming) renderUpdateQuestion();
  // One found at start installed before this window showed (updater.rs); one found since asks once
  // it can start (at once, or when the game closes), unless the player already answered "Later".
  const game = gameForUpdate();
  if (!state.updateConfirming && shouldAskUpdate(state.update, state.updateProgress, game, state.updateFailed, state.updateDeferred)) {
    console.info(`Update ${state.update.version} found while open: asking the player.`);
    askForUpdate();
  }
};

/**
 * Fills the update question: the versions, the new version's notes (hidden when it has none), what
 * updating does, and what "Later" means.
 */
const renderUpdateQuestion = () => {
  const { version, currentVersion, items = [] } = state.update;
  document.getElementById("update-confirm-title").textContent = t("update.ready", { version });
  document.getElementById("update-confirm-from").textContent = currentVersion ?? state.launcherVersion ?? "";
  document.getElementById("update-confirm-to").textContent = version;
  document.getElementById("update-confirm-notes").hidden = items.length === 0;
  document.getElementById("update-confirm-notes-title").textContent = t("updateWindow.notes", { version });
  document.getElementById("update-confirm-list").replaceChildren(
    ...items.map((item) => {
      const line = document.createElement("li");
      line.textContent = item;
      return line;
    }),
  );
  document.getElementById("update-confirm-text").textContent = t("update.confirm", { version });
  document.getElementById("update-confirm-later").textContent = t("update.laterNote");
};

/** Opens the update question ("Update and restart" or "Later") over the launcher. */
const askForUpdate = () => {
  if (!canStartUpdate(state.update, state.updateProgress, gameForUpdate())) return;
  state.updateConfirming = true;
  renderUpdate();
  document.getElementById("update-confirm-no").focus();
};

/**
 * Downloads and installs the newer launcher, then restarts into it. It asks first, in the
 * confirmation under the button; the "launcher too old" panel calls it too. Only a failure
 * comes back here.
 */
const startLauncherUpdate = async () => {
  if (!canStartUpdate(state.update, state.updateProgress, gameForUpdate())) return;
  state.updateConfirming = false;
  state.updateProgress = -1;
  renderUpdate();
  try {
    await installUpdate();
  } catch (error) {
    console.error("Installing the update failed:", error);
    state.updateFailed = true;
    state.updateProgress = null;
    renderUpdate();
    toast(t("update.failed"));
  }
};

/**
 * Checks for a newer launcher in the background and offers it in the sidebar. An unreachable
 * endpoint is expected while the repository is private (and when offline), so it is only logged.
 * Installing restarts the launcher; only a failure comes back here.
 */
const setupUpdates = () => {
  onUpdateProgress(({ downloaded, total }) => {
    state.updateProgress = total ? Math.min(100, Math.round((downloaded / total) * 100)) : -1;
    renderUpdate();
  });

  // The button asks first: updating restarts the launcher.
  document.getElementById("update-button").addEventListener("click", () => askForUpdate());
  document.getElementById("update-confirm-yes").addEventListener("click", () => startLauncherUpdate());
  // "Later" puts it off until the launcher's next start: the player keeps playing, without online.
  const later = () => {
    console.info(`Update ${state.update?.version} put off: playing without online until the next start.`);
    state.updateConfirming = false;
    state.updateDeferred = true;
    renderUpdate();
  };
  document.getElementById("update-confirm-no").addEventListener("click", later);
  // Escape answers "Later" too (a controller's Back presses its button, data-pad-back).
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !document.getElementById("update-confirm").hidden) {
      event.preventDefault();
      later();
    }
  });

  // Looked for at start by the native side, before this window shows (updater.rs), then every
  // UPDATE_CHECK_MS while the launcher is open, and when its window comes back to the front (at most
  // every UPDATE_FOCUS_CHECK_MS). One found while open asks, after the game if it runs.
  followStartCheck();
  setInterval(lookForUpdate, UPDATE_CHECK_MS);
  window.addEventListener("focus", () => {
    if (Date.now() - lastUpdateCheck >= UPDATE_FOCUS_CHECK_MS) lookForUpdate();
  });
  // A game that closes lets a waiting update ask.
  onGameExit(() => setTimeout(renderUpdate, 0));
};

/**
 * What the start's check came to (updater.rs run_start_check). An update it found was installed
 * before this window showed, so only these reach it: nothing newer; a version that answered after
 * the launcher showed, which asks as one found while open; or a failed install, which the rail
 * offers again while the game plays without online.
 */
const followStartCheck = () => {
  lastUpdateCheck = Date.now();
  onStartCheckOutcome((outcome) => {
    console.info(`Start's update check: ${outcome.kind}${outcome.update ? ` ${outcome.update.version}` : ""}.`);
    if (outcome.kind === "nothing" || state.updateProgress !== null) return;
    state.update = outcome.update;
    state.updateFailed = outcome.kind === "failed";
    renderUpdate();
    // The "launcher too old" panel offers the update once the updater found it.
    renderService();
    if (state.updateFailed) toast(t("update.failed"));
  });
};

/** How often an open launcher looks for a newer version, and at least how long between two looks. */
const UPDATE_CHECK_MS = 15 * 60_000;
const UPDATE_FOCUS_CHECK_MS = 60_000;
let lastUpdateCheck = 0;

/**
 * Asks for a newer launcher; an unreachable endpoint (offline) is only logged. What it finds asks
 * the player (renderUpdate). Resolves to the update found, or null.
 */
const lookForUpdate = () => {
  // Nothing to look for once one is found and not failed, or while one installs.
  if ((state.update && !state.updateFailed) || state.updateProgress !== null) return Promise.resolve(null);
  lastUpdateCheck = Date.now();
  return checkForUpdate()
    .then((update) => {
      if (!update) return null;
      console.info(`Update ${update.version} found while open.`);
      state.update = update;
      state.updateFailed = false;
      renderUpdate();
      // The "launcher too old" panel offers the update once the updater found it.
      renderService();
      return update;
    })
    .catch((error) => {
      console.info("No update information:", error);
      return null;
    });
};

/**
 * Looks again after the update channel changed (Testing builds turned on or off, or the account's
 * tester flag changed): an update found on the other channel is forgotten first, so the one shown
 * and installed is the new channel's. Nothing changes while an update installs.
 */
const lookAgainForUpdate = () => {
  if (state.updateProgress !== null) return;
  state.update = null;
  state.updateFailed = false;
  renderUpdate();
  renderService();
  lookForUpdate();
};

/** Wires the Testing builds setting (shown by account.js only to testers). */
const setupTestingBuilds = () => {
  const select = document.getElementById("testing-builds");
  select.addEventListener("change", async () => {
    state.testingBuilds = select.value === "on";
    try {
      // Saved before looking: the updater reads the channel from launcher.toml.
      await persistNow();
    } catch (error) {
      console.error("Saving settings failed:", error);
      toast(t("toast.saveFailed", { detail: String(error) }));
      return;
    }
    console.info(`Testing builds ${state.testingBuilds ? "on" : "off"}: looking for an update on the new channel.`);
    lookAgainForUpdate();
  });
};

/**
 * After an update's restart, the update window prepared the game from the new kit before this
 * window showed (updater.rs resume). This window then reads the runtime again and says the update
 * is installed; a build that failed shows its error on Play, as one started from Play would.
 */
const followUpdateDone = () => {
  onUpdateDone(async (done) => {
    console.info(`Update to ${done.to} done${done.buildError ? `, preparing the game failed: ${done.buildError.kind}` : ""}.`);
    state.updatePreparing = false;
    await refreshRuntime();
    if (done.buildError) {
      const [key, vars] = buildErrorMessage(done.buildError);
      state.runtimeInstallError = { kind: done.buildError.kind ?? null, key, vars, log: done.buildError.detail?.log ?? null };
      if (state.runtime.source === "kit") state.build = { tracker: createBuildTracker(), failed: state.runtimeInstallError };
      else setLogState(key, "error", vars);
      if (done.buildError.kind === "noCompiler") refreshCompiler();
    } else {
      // The runtime reads the achievements, the cards and the add-ons, as after any build.
      refreshAchievements();
      refreshGpus();
      refreshDlc();
    }
    renderInstall();
    renderPlay();
    toast(t("update.installed", { version: done.to }));
    lookAtProgress();
    // The upscale the Game step held back starts now, over the runtime it prepared. After a failed
    // build the runtime is still older than the launcher's: it stays pending until one succeeds.
    if (isInstalled()) resumeLevelImages();
  });
};

// --- Alboria's notices and the state of the service --------------------------------------------

/** The friends list (friendsPanel.js), once wired; Play draws it with the account. */
let friends = null;

/** Gears of War 3's title ID: the game whose own notice and state the launcher asks for. */
const SERVICE_TITLE_ID = "4D5308AB";
/** How often the service's state is read again while the launcher is in front. */
const SERVICE_REFRESH_MS = 60_000;
/** Where the notices the player closed are remembered, by scope and text (noticeKey). */
const DISMISSED_KEY = "azura.dismissedNotices";

const readDismissed = () => {
  try {
    return new Set(JSON.parse(localStorage.getItem(DISMISSED_KEY) ?? "[]"));
  } catch {
    return new Set();
  }
};
const dismissed = readDismissed();
const saveDismissed = () => {
  try {
    // The last few are enough: an older notice no longer comes.
    localStorage.setItem(DISMISSED_KEY, JSON.stringify([...dismissed].slice(-20)));
  } catch {
    // Without storage a closed notice simply comes back next time.
  }
};

/** Whether the launcher is in front: the game is not starting or running, and the window is seen. */
const launcherInFront = () => state.game === "idle" && windowFocused && !document.hidden;

let serviceReading = null;
/** Reads how Alboria is now (only with an Alboria account), then draws it. */
const refreshService = async () => {
  if (state.account !== "alboria" || serviceReading) return serviceReading;
  serviceReading = (async () => {
    try {
      state.service = await alboriaStatus(state.gameCheck?.titleId ?? SERVICE_TITLE_ID);
    } catch (error) {
      console.info("Alboria's state could not be read:", error?.error ?? error);
      state.service = null;
    }
    state.serviceReadAt = Date.now();
    renderService();
  })().finally(() => (serviceReading = null));
  return serviceReading;
};

const formatClock = (ms) => new Intl.DateTimeFormat(getLocale(), { timeStyle: "short" }).format(new Date(ms));
const gameName = () => t("alboriaService.gameName");
const countdownText = (at) => {
  const minutes = minutesUntil(at);
  return minutes <= 1 ? t("alboriaService.inAMinute") : t("alboriaService.inMinutes", { minutes });
};

/**
 * Draws Alboria's state: the strip of countdowns and notices above every page, the line under the
 * Alboria chip, and the Play page's panel when new rooms cannot be made. Nothing with a local
 * account, which plays without Alboria.
 */
const renderService = () => {
  const alboria = state.account === "alboria";
  if (alboria && state.service === undefined) refreshService();
  const view = alboria && state.service !== undefined ? serviceView(state.service, state.launcherVersion) : null;
  const block = view?.block ?? null;

  // The line under the chip.
  const line = document.getElementById("alboria-state");
  line.hidden = !view;
  if (view) {
    const [kind, key, vars] = !block
      ? ["ok", "alboriaService.stateOnline", {}]
      : block.kind === "down"
        ? ["off", "alboriaService.stateDown", {}]
        : block.kind === "outdated"
          ? ["warn", "alboriaService.stateOutdated", {}]
          : block.kind === "gameOff"
            ? ["warn", "alboriaService.stateGameOff", {}]
            : block.until
              ? ["warn", "alboriaService.stateMaintenanceUntil", { time: formatClock(block.until) }]
              : ["warn", "alboriaService.stateMaintenance", {}];
    line.dataset.state = kind;
    document.getElementById("alboria-state-text").textContent = t(key, vars);
    // The player line's light says the same at a glance.
    document.getElementById("player-line").dataset.state = kind;
  }

  // The Play page's panel, with the Alborian of the case (alboria-notes:alboria-web/alborians.md):
  // the Greeter offers the update, the Night owl keeps watch while Alboria is down or in
  // maintenance.
  const panel = document.getElementById("service-panel");
  panel.hidden = !block;
  if (block) {
    const game = gameName();
    // The Greeter at the Gate offers the update; the Night owl keeps watch from its Observatory.
    const outdated = block.kind === "outdated";
    document.getElementById("service-panel-art").src = outdated ? "world/greeter.webp" : "world/night-owl.webp";
    panel.classList.toggle("place-gate", outdated);
    panel.classList.toggle("place-observatory", !outdated);
    const place = document.getElementById("service-panel-place");
    place.dataset.i18n = outdated ? "world.gate" : "world.observatory";
    place.textContent = t(place.dataset.i18n);
    const [title, text] =
      block.kind === "down"
        ? [t("alboriaService.downTitle"), t("alboriaService.downText")]
        : block.kind === "outdated"
        ? [t("alboriaService.outdatedTitle"), t("alboriaService.outdatedText", { game, min: block.min, version: state.launcherVersion })]
        : block.kind === "gameOff"
          ? [t("alboriaService.gameOffTitle", { game }), t("alboriaService.gameOffText")]
          : [
              block.scope === "all" ? t("alboriaService.maintenanceTitle") : t("alboriaService.gameMaintenanceTitle", { game }),
              block.until
                ? t("alboriaService.maintenanceUntilText", { time: formatClock(block.until) })
                : t("alboriaService.maintenanceText"),
            ];
    document.getElementById("service-panel-title").textContent = title;
    document.getElementById("service-panel-text").textContent = text;
    // An update the updater found is the way out of "too old"; without one the text says what to do.
    document.getElementById("service-panel-update").hidden = !(block.kind === "outdated" && state.update);
    document.getElementById("service-panel-retry").hidden = block.kind !== "down";
  }

  // The strip: countdowns first, then the notices the player has not closed.
  const strip = document.getElementById("alboria-notices");
  strip.replaceChildren();
  if (view) {
    for (const warning of view.warnings) {
      const item = document.createElement("div");
      item.className = "alboria-notice is-warning";
      // A clock instead of an Alborian: countdowns are short and urgent.
      const clock = document.createElement("span");
      clock.className = "alboria-notice-clock";
      clock.setAttribute("aria-hidden", "true");
      const head = document.createElement("strong");
      const when = document.createElement("span");
      when.className = "alboria-notice-when";
      when.dataset.at = String(warning.at);
      when.textContent = countdownText(warning.at);
      head.append(t(`alboriaService.${warning.key}`, { game: gameName() }), " ", when);
      const detail = document.createElement("small");
      detail.textContent = `${t("alboriaService.at", { time: formatClock(warning.at) })} ${t(`alboriaService.${warning.thenKey}`)}`;
      const text = document.createElement("div");
      text.append(head, detail);
      item.append(clock, text);
      strip.append(item);
    }
    for (const notice of view.notices) {
      const key = noticeKey(notice);
      if (dismissed.has(key)) continue;
      const item = document.createElement("div");
      item.className = "alboria-notice";
      const label = document.createElement("span");
      label.className = "alboria-notice-label";
      label.textContent = notice.scope === "all" ? t("alboriaService.forEveryone") : t("alboriaService.forGame", { game: gameName() });
      const body = document.createElement("div");
      body.className = "alboria-notice-body";
      // formatNotice() (alboriaService.js) rebuilt it from an allowlist: only formatting is left.
      body.innerHTML = notice.html;
      const close = document.createElement("button");
      close.className = "alboria-notice-close";
      close.type = "button";
      close.title = t("alboriaService.close");
      close.setAttribute("aria-label", t("alboriaService.close"));
      close.textContent = "×";
      close.addEventListener("click", () => {
        dismissed.add(key);
        saveDismissed();
        renderService();
      });
      // The Greeter brings Alboria's notices.
      const greeter = document.createElement("img");
      greeter.className = "alborian";
      greeter.src = "world/greeter.webp";
      greeter.alt = "";
      const text = document.createElement("div");
      text.className = "alboria-notice-text";
      text.append(label, body);
      item.append(greeter, text, close);
      strip.append(item);
    }
  }
  strip.hidden = strip.childElementCount === 0;
};

/**
 * Keeps Alboria's state current: read again every minute while the launcher is in front and when
 * it comes back after a while, and the countdowns ticking once a second; an action that is due reads
 * the state again. Nothing runs while the game runs or the window is in the background.
 */
const setupService = () => {
  const strip = document.getElementById("alboria-notices");
  // Links in a notice open in the system's browser, never inside the launcher.
  strip.addEventListener("click", (event) => {
    const link = event.target.closest("a[href]");
    if (!link) return;
    event.preventDefault();
    openNoticeLink(link.getAttribute("href")).catch((error) => console.warn("Opening a notice's link failed:", error));
  });
  document.getElementById("service-panel-retry").addEventListener("click", () => refreshService());
  document.getElementById("service-panel-update").addEventListener("click", () => {
    if (!state.update) return;
    askForUpdate();
  });
  const stale = () => Date.now() - state.serviceReadAt > SERVICE_REFRESH_MS;
  window.addEventListener("focus", () => {
    if (stale()) refreshService();
  });
  setInterval(() => {
    if (!launcherInFront() || state.account !== "alboria") return;
    if (stale()) {
      refreshService();
      return;
    }
    let due = false;
    for (const when of strip.querySelectorAll("[data-at]")) {
      const at = Number(when.dataset.at);
      if (at <= Date.now()) due = true;
      else when.textContent = countdownText(at);
    }
    if (due) refreshService();
  }, 1000);
};

/**
 * Azura (DEV) only: the Development options window, from the button beside Play. Its sound option
 * says whether the game starts with sound (dev_game_sound in lib.rs: off each time the launcher
 * opens); the server option chooses the Alboria server (alboria_server in lib.rs). Changing the
 * server starts the interface again, so everything about the account (the identity, the service's
 * state, the friends and their events channel) comes from the new server. The published launcher
 * keeps the button hidden.
 */
const setupDevOptions = async () => {
  const server = await alboriaServer().catch(() => null);
  if (!server?.dev) return;
  const dialog = document.getElementById("dev-options");
  const open = document.getElementById("dev-options-open");
  const close = () => {
    dialog.hidden = true;
    open.focus({ preventScroll: true });
  };
  open.hidden = false;
  open.addEventListener("click", () => {
    dialog.hidden = false;
    document.getElementById("dev-game-sound").focus({ preventScroll: true });
  });
  document.getElementById("dev-options-close").addEventListener("click", close);
  // Escape closes it too (a controller's Back presses its button, data-pad-back).
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && !dialog.hidden) close();
  });

  const sound = document.getElementById("dev-game-sound");
  sound.checked = await devGameSound().catch(() => false);
  sound.addEventListener("change", async () => {
    try {
      sound.checked = await setDevGameSound(sound.checked);
    } catch (error) {
      sound.checked = !sound.checked;
      toast(String(error));
    }
  });

  setupDevVersion();

  const choice = document.getElementById("dev-server-choice");
  const url = document.getElementById("dev-server-url");
  choice.value = server.choice;
  url.hidden = server.choice !== "other";
  if (server.choice === "other") url.value = server.url;
  const showNow = () => (document.getElementById("dev-server-now").textContent = t("devServer.now", { url: server.url }));
  showNow();
  onLocaleChange(showNow);
  choice.addEventListener("change", () => {
    url.hidden = choice.value !== "other";
    if (!url.hidden) url.focus();
  });
  document.getElementById("dev-server-apply").addEventListener("click", async () => {
    const wanted = choice.value === "other" ? url.value.trim() : choice.value;
    if (choice.value === "other" && !/^https?:\/\/\S+$/i.test(wanted)) {
      toast(t("devServer.badUrl"));
      return;
    }
    try {
      await setAlboriaServer(wanted);
      location.reload();
    } catch (error) {
      toast(String(error));
    }
  });
};

/**
 * The Development options' game build: which one is installed, and the buttons that build the
 * latest test or release here with the development tools (devInstallVersion) or go back to the
 * checkout's build (installRuntime). One build at a time: the buttons wait while one runs.
 */
const setupDevVersion = async () => {
  const now = document.getElementById("dev-version-now");
  const buttons = ["dev-version-test", "dev-version-release", "dev-version-checkout"].map((id) => document.getElementById(id));
  let shown = { key: "devVersion.nowCheckout", values: {} };
  const show = (key, values = {}) => {
    shown = { key, values };
    now.textContent = t(key, values);
  };
  onLocaleChange(() => show(shown.key, shown.values));
  const showInstalled = (installed) =>
    installed
      ? show("devVersion.nowVersion", { version: installed.version, revision: installed.revision.slice(0, 9) })
      : show("devVersion.nowCheckout");
  showInstalled((await devRuntimeVersion().catch(() => null))?.installed);
  onDevVersionProgress((step) => show("devVersion.building", { step }));
  const run = async (work) => {
    buttons.forEach((button) => (button.disabled = true));
    try {
      showInstalled(await work());
      await refreshRuntime();
      renderInstall();
      renderPlay();
    } catch (error) {
      show("devVersion.failed", { error: String(error?.kind ?? error) });
    } finally {
      buttons.forEach((button) => (button.disabled = false));
    }
  };
  buttons[0].addEventListener("click", () => run(() => devInstallVersion("test")));
  buttons[1].addEventListener("click", () => run(() => devInstallVersion("release")));
  buttons[2].addEventListener("click", () => run(async () => (await installRuntime(), null)));
};

/** "24 oct 2026, 12:05": a moment in the reader's language and time zone. */
const formatDateTime = (ms) => new Intl.DateTimeFormat(getLocale(), { dateStyle: "medium", timeStyle: "short" }).format(new Date(ms));

/** "2,5 MB", "640 kB": a size in the reader's language, in the largest unit that keeps it above 1. */
const formatSize = (bytes) => {
  const units = ["byte", "kilobyte", "megabyte", "gigabyte"];
  let value = bytes;
  let index = 0;
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024;
    index += 1;
  }
  const format = new Intl.NumberFormat(getLocale(), { style: "unit", unit: units[index], unitDisplay: "short", maximumFractionDigits: 1 });
  return format.format(value);
};

/** What the game's exit codes about its save mean: a replacement of it was cut, or it cannot be opened. */
const SAVE_EXIT_TEXTS = { 78: "progress.exit.cut", 79: "progress.exit.closed" };

/** Translation keys for why a backup was made (BackupKind in saves.rs). */
const BACKUP_KIND_KEYS = {
  manual: "saves.kindManual",
  beforeRepair: "saves.kindBeforeRepair",
  beforeReset: "saves.kindBeforeReset",
  beforeMove: "saves.kindBeforeMove",
  beforeReplace: "saves.kindBeforeReplace",
  beforeAccount: "saves.kindBeforeAccount",
};

/** The texts of the failed save operations that have one of their own, by the `kind` of SavesError. */
const SAVES_ERROR_TEXTS = {
  backupMissing: "saves.errorBackupMissing",
  backupDamaged: "saves.errorBackupDamaged",
  backupFailed: "saves.errorBackupFailed",
  gameRunning: "saves.errorGameRunning",
};

/** The message for a failed save operation, from its { kind, detail } (SavesError in saves.rs). */
const savesErrorMessage = (error) => {
  if (SAVES_ERROR_TEXTS[error?.kind]) return t(SAVES_ERROR_TEXTS[error.kind]);
  return t("saves.errorFailed", { detail: error?.detail ?? String(error) });
};

/**
 * Leaves the actions on the saves out of reach while the game starts or runs: it has the saves open,
 * and the launcher refuses to copy or change them (gameRunning).
 */
const renderSavesActions = () => {
  const busy = state.game !== "idle";
  if (busy) state.savesPending = null;
  for (const id of ["btn-repair-saves", "btn-reset-saves", "btn-backup-saves"]) document.getElementById(id).disabled = busy;
  for (const button of document.querySelectorAll(".btn-restore-backup")) button.disabled = busy;
  renderSavesConfirm();
  // What the reset card does depends on the account's progress.
  progress?.render();
  notices?.render();
};

/**
 * Writes the saves folder panel: the folder, and the confirmation when the chosen one already
 * holds saves. Moving the saves waits while the game starts or runs.
 */
const renderSavesFolder = () => {
  const savesField = document.getElementById("saves-path");
  savesField.value = state.savesFolder;
  savesField.title = state.savesFolder;
  const busy = state.game !== "idle";
  const pick = document.getElementById("pick-saves");
  pick.disabled = busy;
  pick.title = busy ? t("saves.folderCloseGame") : "";
  if (busy) state.savesConflict = null;
  document.getElementById("saves-conflict").hidden = !state.savesConflict;
  if (state.savesConflict) {
    document.getElementById("saves-conflict-text").textContent = t("install.savesConflict", { folder: state.savesConflict });
  }
  // Finder hides Library, where the default folder is on macOS (also shown in the browser preview,
  // which looks like macOS until the system is known).
  document.getElementById("reveal-saves").hidden = Boolean(state.system?.os) && state.system.os !== "macos";
  document.getElementById("saves-documents").hidden = !state.savesInDocuments || !state.savesDefaultFolder;
  const moveDefault = document.getElementById("saves-move-default");
  moveDefault.disabled = busy;
  moveDefault.title = busy ? t("saves.folderCloseGame") : "";
};

/**
 * Renders the save manager: the status, its metrics and detail, the folder, the backups and, when
 * the player asked for an action that replaces saves, the confirmation waiting for an answer.
 */
const renderSaves = () => {
  renderSavesFolder();
  renderSavesActions();
  const s = state.saveStatus;
  if (!s) return;

  document.getElementById("save-unknown-owner").hidden = !s.unknownOwner;
  const badgeState = s.status === "ok" ? "ok" : s.status === "corrupted" ? "warn" : "";
  document.getElementById("save-status-badge").dataset.state = badgeState;
  const statusKey = s.status === "ok" ? "Ok" : s.status === "corrupted" ? "Corrupted" : "Empty";
  document.getElementById("save-status-text").textContent = t(`saves.state${statusKey}`);
  document.getElementById("save-detail-msg").textContent = t(`saves.detail${statusKey}`);
  document.getElementById("save-checkpoints-count").textContent = new Intl.NumberFormat(getLocale()).format(s.checkpointCount);
  document.getElementById("save-last-modified").textContent = s.lastSavedMs ? formatDateTime(s.lastSavedMs) : "—";
  document.getElementById("save-path").value = s.savePath;

  const backups = document.getElementById("backups-list");
  backups.replaceChildren();
  if (!s.backups?.length) {
    const empty = document.createElement("p");
    empty.className = "help";
    empty.textContent = t("saves.noBackups");
    backups.append(empty);
  }
  for (const backup of s.backups ?? []) {
    const item = document.createElement("div");
    item.className = "backup-item";
    const info = document.createElement("div");
    const title = document.createElement("div");
    title.className = "backup-item-title";
    title.textContent = t(BACKUP_KIND_KEYS[backup.kind] ?? "saves.kindOther");
    const meta = document.createElement("div");
    meta.className = "backup-item-meta";
    meta.textContent = [backup.createdMs ? formatDateTime(backup.createdMs) : backup.id, formatSize(backup.sizeBytes)].join(" · ");
    info.append(title, meta);
    if (backup.complete === false && s.perAccount) {
      const partial = document.createElement("div");
      partial.className = "backup-item-meta";
      partial.textContent = t("saves.backupOld");
      info.append(partial);
    }
    const restore = document.createElement("button");
    restore.className = "btn btn-sm btn-restore-backup";
    restore.dataset.id = backup.id;
    restore.textContent = t("saves.restore");
    restore.disabled = state.game !== "idle";
    item.append(info, restore);
    backups.append(item);
  }

  renderSavesConfirm();
};

/** The account's progress in Saves and its windows (accountProgress.js), once wired. */
let progress = null;
/** The general screen of notices (noticeScreen.js), once wired. */
let notices = null;

/**
 * Asks how the account's progress is, and shows the save again when another one is played since. It
 * waits while the runtime is being made or the game is open: the runtime is what reads the save.
 */
const lookAtProgress = async () => {
  if (await progress?.read()) {
    await refreshAndRenderSaves();
    refreshAchievements();
  }
};

/** Shows the confirmation of the action in state.savesPending, or hides it when there is none. */
const renderSavesConfirm = () => {
  const pending = state.savesPending;
  const box = document.getElementById("saves-confirm");
  box.hidden = !pending;
  if (!pending) return;
  const backup = pending.backup;
  const when = backup?.createdMs ? formatDateTime(backup.createdMs) : backup?.id;
  document.getElementById("saves-confirm-text").textContent =
    pending.action === "reset" ? t("saves.confirmReset") : t(restoreQuestion(state.saveStatus), { date: when });
  document.getElementById("saves-confirm-yes").textContent = t(pending.action === "reset" ? "saves.resetConfirm" : "saves.restore");
};

const refreshAndRenderSaves = async () => {
  try {
    state.saveStatus = await getSaveStatus();
    renderSaves();
  } catch (error) {
    console.error("Failed to load save status:", error);
  }
};

/**
 * Wires the save manager. Resetting and restoring replace the player's saves, so they first ask
 * for confirmation inside the view (state.savesPending), which the gamepad can answer too: its
 * Back button presses the cancel button (data-pad-back).
 */
const setupSaves = () => {
  /** Runs a save operation, then shows `success` (or why it failed) and the new state. */
  const run = async (operation, success) => {
    try {
      const result = await operation();
      toast(success(result));
    } catch (error) {
      console.error("Save operation failed:", error);
      toast(savesErrorMessage(error));
    }
    await refreshAndRenderSaves();
    lookAtProgress();
  };

  /** Asks for confirmation of `pending` and moves the focus to its safe answer. */
  const ask = (pending) => {
    state.savesPending = pending;
    renderSavesConfirm();
    document.getElementById("saves-confirm-no").focus();
  };

  document.getElementById("btn-repair-saves").addEventListener("click", () =>
    run(repairSaves, (removed) => (removed > 0 ? t("saves.repairedToast", { count: removed }) : t("saves.repairedNone"))),
  );
  document.getElementById("btn-reset-saves").addEventListener("click", () => {
    // With an Alboria account it erases the account's progress too, and asks in a window of its own.
    if (!progress?.askErase()) ask({ action: "reset" });
  });
  document.getElementById("btn-backup-saves").addEventListener("click", () => run(createSaveBackup, (made) => t(made ? "saves.backupToast" : "saves.stateEmpty")));
  document.getElementById("open-saves-dir").addEventListener("click", () =>
    openSavesFolder().catch((error) => console.error("Open folder failed:", error)),
  );
  document.getElementById("backups-list").addEventListener("click", (event) => {
    const button = event.target.closest(".btn-restore-backup");
    if (!button) return;
    const backup = state.saveStatus?.backups?.find((b) => b.id === button.dataset.id);
    ask({ action: "restore", backup: backup ?? { id: button.dataset.id } });
  });

  // Moving the saves: a folder that already holds saves needs a second, explicit confirmation.
  // The launcher backs them up first (BeforeMove, and BeforeReplace for the ones overwritten), so
  // the list of backups is read again afterwards.
  const moveSaves = async (folder, replace) => {
    try {
      state.savesFolder = await changeSavesFolder(folder, replace);
      state.savesInDocuments = false;
      state.savesConflict = null;
      toast(t("toast.savesMoved"));
    } catch (error) {
      state.savesConflict = null;
      if (error?.kind === "destinationHasSaves") state.savesConflict = folder;
      else if (error?.kind === "nestedFolders") toast(t("toast.savesNested"));
      else if (SAVES_ERROR_TEXTS[error?.kind]) toast(savesErrorMessage(error));
      else toast(t("toast.savesFailed", { detail: error?.detail ?? String(error) }));
    }
    renderSavesFolder();
    await refreshAndRenderSaves();
  };
  document.getElementById("pick-saves").addEventListener("click", async () => {
    const folder = await pickSavesFolder();
    if (folder && folder !== state.savesFolder) await moveSaves(folder, false);
  });
  document.getElementById("saves-replace").addEventListener("click", () => moveSaves(state.savesConflict, true));
  document.getElementById("saves-move-default").addEventListener("click", () => moveSaves(state.savesDefaultFolder, false));
  document.getElementById("reveal-saves").addEventListener("click", () =>
    revealSavesFolder().catch((error) => console.error("Show in Finder failed:", error)),
  );
  document.getElementById("saves-cancel").addEventListener("click", () => {
    state.savesConflict = null;
    renderSavesFolder();
  });

  document.getElementById("saves-confirm-no").addEventListener("click", () => {
    state.savesPending = null;
    renderSavesConfirm();
  });
  document.getElementById("saves-confirm-yes").addEventListener("click", () => {
    const pending = state.savesPending;
    state.savesPending = null;
    renderSavesConfirm();
    if (pending?.action === "reset") run(resetSaves, () => t("saves.resetToast"));
    else if (pending?.action === "restore") run(() => restoreSaveBackup(pending.backup.id), () => t("saves.restoreToast"));
  });
};

/** True while the Achievements section is the one on screen. */
const achievementsShown = () => document.querySelector('.view[data-view="achievements"]')?.classList.contains("is-active");

/**
 * Writes the Achievements section, the lock mark of its navigation entry (until the achievements
 * can be read) and the view selector, which shows only with the achievements.
 */
const renderAchievements = () => {
  const data = state.achievements;
  const ok = renderAchievementsPage(
    document.getElementById("achievements-body"),
    data,
    state.achievementsView,
    state.achievementsFilter,
    {
      t,
      locale: getLocale(),
      onFilter: (filter) => {
        state.achievementsFilter = filter;
        renderAchievements();
      },
      onGoToInstall: () => showView("install"),
    },
  );
  const banner = completedBanner(data, { t, locale: getLocale() });
  document.getElementById("achievements-banner").replaceChildren(...(banner ? [banner] : []));
  document.querySelector(".view-achievements").classList.toggle("is-earned", Boolean(banner));

  const views = document.getElementById("achievements-views");
  views.hidden = !ok;
  views.querySelectorAll("button").forEach((button) => {
    const on = button.dataset.mode === state.achievementsView;
    button.classList.toggle("is-on", on);
    button.setAttribute("aria-pressed", String(on));
  });
  const eyebrow = ok ? `achievements.view${state.achievementsView[0].toUpperCase()}${state.achievementsView.slice(1)}` : "achievements.locked";
  document.getElementById("achievements-eyebrow").textContent = t(eyebrow);

  const nav = document.getElementById("nav-achievements");
  nav.classList.toggle("is-locked", !ok);
  nav.querySelector(".lock")?.remove();
  if (!ok) nav.insertAdjacentHTML("beforeend", LOCK_ICON);
};

/** Achievements request in flight, and whether another was asked for meanwhile. */
let achievementsRequest = null;
let achievementsAgain = false;

/**
 * Reads the achievements again (the unlocks change while the game runs, and the game folder or
 * language may have changed) and redraws the section. A call while a read is in flight reads once
 * more after it, so the last change always shows. The first read of a game build has the runtime
 * read them from the game, so a loading card shows until then.
 */
const refreshAchievements = () => {
  if (achievementsRequest) {
    achievementsAgain = true;
    return achievementsRequest;
  }
  achievementsRequest = (async () => {
    do {
      achievementsAgain = false;
      if (state.achievements?.status !== "ok") {
        state.achievements = { status: "loading" };
        renderAchievements();
      }
      try {
        state.achievements = await getAchievements({
          gameFolder: isInstalled() ? state.savedGameFolder : null,
          gameLanguage: state.gameLanguage,
          uiLocale: getLocale(),
        });
      } catch (error) {
        console.error("Reading the achievements failed:", error);
        state.achievements = { status: "unavailable", detail: String(error) };
      }
      renderAchievements();
    } while (achievementsAgain);
    achievementsRequest = null;
  })();
  return achievementsRequest;
};

/** Wires the view selector; the chosen view is saved with the settings. */
const setupAchievements = () => {
  document.querySelectorAll("#achievements-views button").forEach((button) => {
    button.addEventListener("click", () => {
      state.achievementsView = button.dataset.mode;
      renderAchievements();
      persist();
    });
  });
};

// The "Report a problem" panel (diagnostics.js), set up once the window is ready.
let diagnostics = null;

const renderAll = () => {
  renderPlay();
  renderInstall();
  renderDlc();
  renderGameLanguages();
  renderGraphics();
  renderLanguageOptions();
  renderUpdate();
  renderSaves();
  renderAchievements();
  renderCompiler();
  progress.renderAll();
  account.render();
  diagnostics?.render();
};

/** The game output the launcher showed this session, oldest first, for the diagnostic file. */
const shownGameOutput = () => [
  ...[...document.getElementById("game-log-body").children].map((row) => row.textContent.replace(/\n$/, "")),
  ...pendingLogLines.map(({ line }) => line),
];

/**
 * Refreshes the runtime status and reloads the settings when the window regains focus, to show
 * what the game changed (full screen, in its Options menu). Settings are not reloaded while a save is pending, so an
 * edit that is about to be written is never replaced.
 */
const setupReloadOnFocus = () => {
  window.addEventListener("focus", async () => {
    try {
      // The runtime may have been rebuilt or removed while the window was in the background.
      await refreshRuntime();
      renderInstall();
      renderPlay();
      if (document.querySelector('.view[data-view="saves"]')?.classList.contains("is-active")) {
        await refreshAndRenderSaves();
        // The connection may be back.
        if (!progress.known()) lookAtProgress();
      }
      if (achievementsShown()) await refreshAchievements();
      if (saveTimer) return;
      const settings = await loadSettings();
      if (!settings) return;
      applyStoredGraphics(settings);
      state.userName = TEXT_RULES.gamertag.clean(settings.userName ?? "");
      renderGraphics();
      renderInstall();
      renderPlay();
    } catch (error) {
      console.error("Reloading settings failed:", error);
    }
  });
};

/** Loads the saved settings; a failure (for example a hand-edited, invalid file) starts empty. */
const loadSavedSettings = async () => {
  try {
    return (await loadSettings()) ?? {};
  } catch (error) {
    console.error("Loading settings failed:", error);
    return {};
  }
};

createSpores();
// The welcome screen and the Account section; renderPlay reads its player line, so it comes first.
// A change of the tester flag changes the update channel only while Testing builds is on. The
// settings are written first: the channel also needs the account choice, which may be unsaved yet.
const onTesterChange = async () => {
  if (!state.testingBuilds) return;
  await persistNow().catch((error) => console.error("Saving settings failed:", error));
  lookAgainForUpdate();
};
/**
 * Another player plays, or the same one is signed in again: shows their save and achievements, once
 * it is settled which save is theirs. What the account chose is saved first, as the native side
 * reads it from there.
 */
const onPlayerChange = async ({ signedIn = false } = {}) => {
  if (state.account !== "alboria") progress.forget();
  await persistNow().catch((error) => console.error("Saving settings failed:", error));
  // With no answer about the progress the save stays as it was, and it is settled another time.
  if (state.account === "alboria") await progress.read();
  await refreshAndRenderSaves();
  if (signedIn && state.saveStatus?.ownSave && state.saveStatus.otherAccounts) toast(t("progress.second"));
  refreshAchievements();
};
const formatDay = (when) => dayText(when, getLocale());
const openText = (document) =>
  openAlboriaText(document, getLocale()).catch((error) => console.warn(`Opening Alboria's ${document} failed:`, error));
const progressErrorText = (error) => {
  if (error?.error === "network") return t("accountErrors.network");
  if (SAVES_ERROR_TEXTS[error?.error]) return t(SAVES_ERROR_TEXTS[error.error]);
  return t("saves.errorFailed", { detail: error?.message || error?.error || String(error) });
};
const canAskNow = () => state.game === "idle" && !state.updatePreparing && !state.installingRuntime;
notices = setupNoticeScreen({ t, toast, ready: canAskNow, errorText: progressErrorText });
progress = setupAccountProgress({
  state,
  t,
  toast,
  formatWhen: formatDateTime,
  formatDay,
  formatNumber: (number) => new Intl.NumberFormat(getLocale()).format(number),
  look: accountProgress,
  account: alboriaAccount,
  playOther: () => startGame(null, true),
  refresh: async () => {
    await refreshAndRenderSaves();
    refreshAchievements();
  },
  ready: canAskNow,
  showBackups: () => {
    showView("saves");
    document.getElementById("backups-list").scrollIntoView({ block: "center" });
    document.querySelector(".btn-restore-backup")?.focus({ preventScroll: true });
  },
  notices,
  readNotice: () => openText("privacy"),
  write: (address) => openNoticeLink(`mailto:${address}`).catch((error) => console.warn("Opening the mail failed:", error)),
  errorText: progressErrorText,
});
const account = setupAccount({ state, persist, renderPlay, toast, t, getLocale, onTesterChange, onPlayerChange });
setupNavigation();
// The controller belongs to the game while it runs.
setupGamepad({ showView, blocked: () => state.game !== "idle", t, onLocaleChange, onInput: onGamepadInput });
setupLaunch();
setupInstall();
setupGraphics();
setupTestingBuilds();
setupLanguages();
setupSaves();
setupAchievements();
setupCompiler();
setupBuildProgress();
setupReloadOnFocus();

/**
 * Detects this Mac and the launcher version; a failure leaves them unknown, and "Automatic"
 * then resolves to the console's resolution.
 */
const detectSystem = async () => {
  try {
    state.system = await getSystemInfo();
    state.launcherVersion = await getAppVersion(BROWSER_LAUNCHER_VERSION);
  } catch (error) {
    console.error("Detecting the system failed:", error);
  }
  setDetectedSystem(state.system);
};

// The machine is detected before the settings load, because "Automatic" resolves from it.
await detectSystem();
await refreshRuntime();
// After an update's restart the update window prepares the game from the new kit while this
// window loads hidden (updater.rs resume): until update-done, nothing here may run the runtime.
try {
  state.updatePreparing = (await getUpdateUnderWay())?.phase === "game";
} catch (error) {
  console.warn("Reading the update under way failed:", error);
}
// In the background: it compiles a small program, and nothing below waits for it.
refreshCompiler();
onLevelImagesProgress(({ done, total }) => {
  if (state.levelImages.status !== "running") return;
  state.levelImages = { status: "running", done, total };
  renderPlay();
});
const settings = await loadSavedSettings();
state.savesFolder = settings.savesFolder ?? "";
state.savesDefaultFolder = settings.savesDefaultFolder ?? "";
state.savesInDocuments = Boolean(settings.savesInDocuments);
applyStoredGraphics(settings);
state.userName = TEXT_RULES.gamertag.clean(settings.userName ?? "");
state.gameLanguage = settings.gameLanguage ?? null;
state.gameLanguageChosen = Boolean(settings.gameLanguageChosen);
state.achievementsView = achievementView(settings.achievementsView);
state.seenReleaseNotes = settings.seenReleaseNotes ?? null;
state.account = settings.account ?? null;
state.testingBuilds = Boolean(settings.testingBuilds);
state.tester = Boolean(settings.tester);
onLocaleChange(renderAll);
await initI18n(settings.uiLanguage);
document.getElementById("ui-language").value = getPreference();
// Before anything else the player sees: the welcome screen when they have not chosen an account.
account.start();
await restoreGameFolder(settings.gameFolder);
// A level images' upscale cancelled, cut short or waiting goes on where it stopped; with no picture
// made yet (a launcher that has just brought its upscaler to an installed game) it starts. During an
// update's Game step it is only marked, and followUpdateDone starts it once the game is prepared.
if (isInstalled()) resumeLevelImages();
document.getElementById("level-images-cancel").addEventListener("click", () => cancelLevelImages());
setupPrepare();
// Without a valid folder restoreGameFolder reads nothing; the section still needs its locked page.
if (!state.achievements) refreshAchievements();
await refreshAndRenderSaves();
setupUpdates();
followUpdateDone();
setupService();
friends = setupFriends({
  state,
  t,
  toast,
  inFront: launcherInFront,
  serviceBlock: () =>
    state.account === "alboria" && state.service !== undefined ? serviceView(state.service, state.launcherVersion).block : null,
  startGame,
  formatWhen: formatDateTime,
});
friends.sync();
setupDevOptions();
setupReleaseNotes();
setupLegalNotice({ screen: notices, changes: legalChanges, seen: legalSeen, t, formatDay, openPage: openText });
diagnostics = setupDiagnostics({ t, formatSize, gameOutput: shownGameOutput });
// Running the runtime to list the cards takes a moment: the rest of the window is ready first.
refreshGpus();
