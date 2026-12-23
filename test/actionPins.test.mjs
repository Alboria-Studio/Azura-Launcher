/*
 * The workflows run only pinned code (scripts/check-action-pins.sh): an action, a reusable workflow
 * or an image named by a tag or a branch can change under a release. The check's every rule is
 * tested in Alboria-Studio/release-tools, which keeps the same file; here, that this repository
 * passes it and that it does refuse.
 *
 * Like the release scripts' tests, on macOS and Linux only (on Windows `bash` may be WSL's).
 *
 * Run with: npm test
 */

import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const REPO = join(dirname(fileURLToPath(import.meta.url)), "..");
const skip = process.platform === "win32" ? "the scripts' tests run on macOS and Linux" : false;
const COMMIT = "0123456789abcdef0123456789abcdef01234567";
const TOOLS = "Alboria-Studio/release-tools/.github/workflows/channel-status.yml";

/** Runs the check on a repository folder. */
const check = (root) => spawnSync("bash", [join(REPO, "scripts/check-action-pins.sh"), root], { encoding: "utf8" });

/** Runs the check on a repository whose one workflow has these lines. */
function checkWorkflow(...lines) {
  const root = mkdtempSync(join(tmpdir(), "azura-pins-"));
  mkdirSync(join(root, ".github/workflows"), { recursive: true });
  writeFileSync(join(root, ".github/workflows/example.yml"), `${lines.join("\n")}\n`);
  const result = check(root);
  rmSync(root, { recursive: true });
  return result;
}

test("every action, workflow and image is pinned to a commit or a digest", { skip }, () => {
  const result = check(REPO);
  assert.equal(result.status, 0, result.stderr);
});

test("a workflow with an action by tag is refused, by commit it is not", { skip }, () => {
  const tag = checkWorkflow("jobs:", "  a:", "    steps:", "      - uses: actions/checkout@v7");
  assert.equal(tag.status, 1);
  assert.match(tag.stderr, /example\.yml:4: not pinned to a full commit: actions\/checkout@v7/);
  const commit = checkWorkflow("jobs:", "  a:", "    steps:", `      - uses: actions/checkout@${COMMIT} # v7.0.1`);
  assert.equal(commit.status, 0, commit.stderr);
});

test("release-tools runs the scripts of the commit it is called at", { skip }, () => {
  const call = (toolsRef) =>
    checkWorkflow("jobs:", "  a:", `    uses: ${TOOLS}@${COMMIT} # v1.2.0`, "    with:", `      tools_ref: ${toolsRef}`);
  assert.equal(call(COMMIT).status, 0);
  const moving = call("v1");
  assert.equal(moving.status, 1);
  assert.match(moving.stderr, /tools_ref is not the commit of its uses:/);
});
