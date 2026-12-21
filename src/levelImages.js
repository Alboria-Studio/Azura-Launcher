/*
 * When the launcher may start the installation step that upscales the game's level images
 * (level_images.rs). Kept apart from main.js so it can be tested without a window.
 *
 * The step runs the installed runtime with --export_level_images, so it must only run a runtime
 * that is installed and current: never while the game runs, while a runtime is built or installed,
 * while an update's Game step prepares the game from the new kit (updater.rs resume), or over a
 * runtime older than the launcher's, which may not know the option and would start the game. A step
 * held back stays marked as pending (main.js), and the next chance picks it up.
 */

/**
 * Why the level images' upscale cannot start now, or null when it can.
 *
 * @param {object} now
 * @param {string} now.status  The step's own state: "running" while it runs, else "idle".
 * @param {string} now.game  The game's state: "idle", or anything else while it starts or runs.
 * @param {{ installed: boolean, updateAvailable: boolean }} now.runtime
 *   The runtime as platform.getRuntimeStatus reports it.
 * @param {boolean} now.installingRuntime  A runtime install or build started from this window runs.
 * @param {boolean} now.updatePreparing  The update window's Game step prepares the game.
 * @returns {string | null} What holds it back, for the log.
 */
export const levelImagesHold = ({ status, game, runtime, installingRuntime, updatePreparing }) => {
  if (status === "running") return "already running";
  if (game !== "idle") return "the game is open";
  if (updatePreparing) return "the update is preparing the game";
  if (installingRuntime) return "the runtime is being installed";
  if (!runtime.installed) return "the runtime is not installed";
  if (runtime.updateAvailable) return "the runtime is older than the launcher's";
  return null;
};

/**
 * Whether a level images' upscale is due when the launcher starts or an update has prepared the
 * game: one cancelled, cut short or held back goes on, and one that made no picture yet (a launcher
 * that has just brought its upscaler to an installed game) starts.
 *
 * @param {{ available: boolean, made: number }} step  What level_images_state reports.
 * @param {boolean} pending  The pending mark main.js keeps in localStorage.
 */
export const levelImagesDue = ({ available, made }, pending) => available && (made === 0 || pending);
