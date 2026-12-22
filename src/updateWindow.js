/*
 * The update window (update.html, src-tauri/src/updater.rs): what an update is doing while the
 * launcher is closed. It reads the update under way (update_state) and follows its events: the
 * download's progress, each step, and the game's build in the new launcher. The native side closes
 * it once the game is ready (updater.rs resume); this window only shows.
 */

import { initI18n, t, translatePage } from "./i18n.js";
import { loadSettings } from "./platform.js";
import { stepFill, stepIndex, UPDATE_STEPS, updateBarValue } from "./updateSteps.js";

const tauri = globalThis.__TAURI__;

/** What the window shows: the step, the download's percent and the build's (null while unknown). */
const view = { phase: "download", download: null, build: null };

/** The steps along the bottom, done, under way or still to come. */
const renderSteps = () => {
  // While it only looks for a newer version, the window says so: no versions, notes or steps yet.
  const checking = view.phase === "check";
  document.querySelector(".update").classList.toggle("checking", checking);
  document.querySelector("h1").textContent = t(checking ? "updateWindow.checking" : "updateWindow.title");
  const now = stepIndex(view.phase);
  const state = (index) => (index < now ? "done" : index === now ? "now" : "");
  // One piece of bar per step, and its name under it.
  document.getElementById("update-pieces").replaceChildren(
    ...UPDATE_STEPS.map((_, index) => {
      const piece = document.createElement("div");
      const fill = document.createElement("i");
      const value = stepFill(view.phase, index, view.download, view.build);
      piece.className = `update-piece ${state(index)}`;
      if (index === now && value === null) piece.classList.add("busy");
      else fill.style.width = `${value}%`;
      piece.append(fill);
      return piece;
    }),
  );
  document.getElementById("update-steps").replaceChildren(
    ...UPDATE_STEPS.map((step, index) => {
      const item = document.createElement("li");
      item.textContent = t(`updateWindow.step.${step}`);
      item.className = state(index);
      return item;
    }),
  );
  // "Step 3 of 5 · Installing…"; while it only looks, what it does alone.
  const doing = document.getElementById("update-step-now");
  if (checking) {
    doing.textContent = t(`updateWindow.doing.${view.phase}`);
  } else {
    const count = document.createElement("b");
    count.textContent = t("updateWindow.stepOf", { step: now + 1, total: UPDATE_STEPS.length });
    doing.replaceChildren(count, ` · ${t(`updateWindow.doing.${view.phase}`)}`);
  }
  // The whole update's progress, for assistive technology.
  const value = updateBarValue(view.phase, view.download, view.build);
  const pieces = document.getElementById("update-pieces");
  if (value !== null) pieces.setAttribute("aria-valuenow", String(Math.round(value)));
  else pieces.removeAttribute("aria-valuenow");
};

/** The versions and the notes of the update. */
const renderUpdate = (update) => {
  document.getElementById("update-from").textContent = update.from;
  document.getElementById("update-to").textContent = update.to;
  document.querySelector(".update-versions").classList.toggle("only-from", !update.to);
  document.getElementById("update-notes-title").textContent = t("updateWindow.notes", { version: update.to });
  const list = document.getElementById("update-notes-list");
  list.replaceChildren(
    ...update.notes.map((note) => {
      const item = document.createElement("li");
      item.textContent = note;
      return item;
    }),
  );
  document.querySelector(".update-notes").hidden = update.notes.length === 0;
};

const start = async () => {
  const settings = await loadSettings().catch(() => null);
  await initI18n(settings?.uiLanguage);
  translatePage();
  const update = await tauri.core.invoke("update_state");
  if (update) {
    renderUpdate(update);
    view.phase = update.phase;
  }
  renderSteps();
  tauri.event.listen("update-phase", async (event) => {
    // The start's check found a version and its download begins: the update now has its versions
    // and notes, which the window reads again.
    if (view.phase === "check" && event.payload !== "check") {
      const found = await tauri.core.invoke("update_state");
      if (found) renderUpdate(found);
    }
    view.phase = event.payload;
    renderSteps();
  });
  tauri.event.listen("update-progress", ({ payload }) => {
    view.download = payload.total ? Math.min(100, (payload.downloaded / payload.total) * 100) : null;
    renderSteps();
  });
  // The game's build in the new launcher (builder.rs): its own count of steps, when it has one.
  tauri.event.listen("runtime-build-progress", ({ payload }) => {
    view.build = payload?.total ? Math.min(100, (payload.done / payload.total) * 100) : null;
    renderSteps();
  });
};

start().catch((error) => console.error("The update window could not start:", error));
