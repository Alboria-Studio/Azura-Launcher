/*
 * Tests for the release scripts' own logic: the launcher's version and its forms (a release x.y.z,
 * a test build x.y.z-test.N), a test build's notes, setting a test build's version in a checkout
 * (scripts/set-launcher-version.sh), a kit's record (scripts/kit-record.sh), getting a kit by its
 * published version (scripts/fetch-kit.sh --version) and signing the built launchers
 * (scripts/sign-launcher.sh), with a stand-in for Tauri's signer.
 *
 * Each test copies the scripts into a temporary folder with small stand-ins for the files they
 * read, and runs them with bash; the download host is a local HTTP server. Building and publishing
 * are not tested here: they need Tauri and the real download host.
 *
 * The scripts run in Git Bash on Windows, but these tests do not: there `bash` may be WSL's, which
 * cannot run the Windows Node the scripts call. They run on macOS and Linux.
 *
 * Run with: npm test
 */

import { test } from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createHash, generateKeyPairSync } from "node:crypto";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const REPO = join(dirname(fileURLToPath(import.meta.url)), "..");
const SCRIPTS = [
  "release-common.sh",
  "release-launcher.sh",
  "sign-launcher.sh",
  "verify-update-signature.mjs",
  "set-launcher-version.sh",
  "fetch-kit.sh",
  "kit-record.sh",
];
const skip = process.platform === "win32" ? "the release scripts' tests run on macOS and Linux" : false;

const CHANGELOG = `# Changelog

Intro.

## 0.7.5

- Testers can get builds before they are released.
- A longer item
  that continues.

## 0.7.4

- Older.
`;

/** A temporary launcher repository with the release scripts and the files holding `version`. */
function makeRepo(version = "0.7.5", { crlf = false } = {}) {
  const root = mkdtempSync(join(tmpdir(), "azura-release-"));
  mkdirSync(join(root, "scripts"));
  mkdirSync(join(root, "src-tauri"));
  for (const script of SCRIPTS) {
    cpSync(join(REPO, "scripts", script), join(root, "scripts", script));
  }
  const eol = (text) => (crlf ? text.replace(/\n/g, "\r\n") : text);
  writeFileSync(
    join(root, "src-tauri/tauri.conf.json"),
    eol(`{\n  "productName": "Azura Launcher",\n  "version": "${version}",\n  "identifier": "com.example"\n}\n`),
  );
  writeFileSync(
    join(root, "package.json"),
    eol(`{\n  "name": "azura-launcher",\n  "version": "${version}",\n  "private": true\n}\n`),
  );
  writeFileSync(
    join(root, "src-tauri/Cargo.toml"),
    eol(`[package]\nname = "azura-launcher"\nversion = "${version}"\nedition = "2021"\n\n[dependencies]\nserde = { version = "1" }\n`),
  );
  writeFileSync(
    join(root, "src-tauri/Cargo.lock"),
    eol(`[[package]]\nname = "aho-corasick"\nversion = "${version}"\n\n[[package]]\nname = "azura-launcher"\nversion = "${version}"\ndependencies = [\n "serde",\n]\n`),
  );
  writeFileSync(join(root, "CHANGELOG.md"), CHANGELOG);
  writeFileSync(join(root, "kit.toml"), `# Header.\nversion = ""\nrevision = ""\n\n[sha256]\n`);
  return root;
}

/** Runs a command in bash in `root`; resolves with its exit code and output, never rejects. */
function bash(root, args, env = {}) {
  return new Promise((resolve) => {
    // The machine's own signing key and kit never reach the scripts; a test passes its own in `env`.
    const childEnv = { ...process.env };
    delete childEnv.TAURI_SIGNING_PRIVATE_KEY;
    delete childEnv.TAURI_SIGNING_PRIVATE_KEY_PASSWORD;
    delete childEnv.AZURA_RELEASE_KIT;
    Object.assign(childEnv, env);
    execFile("bash", args, { cwd: root, env: childEnv }, (error, stdout, stderr) => {
      resolve({ code: error ? (error.code ?? 1) : 0, stdout, stderr });
    });
  });
}

/** Runs release-common.sh's functions: `source scripts/release-common.sh; <command>`. */
function common(root, command, env) {
  return bash(root, ["-c", `set -euo pipefail; source scripts/release-common.sh; ${command}`], env);
}

/** Serves `files` (path → Buffer or string) on a local port; 404 for anything else. */
async function serve(files) {
  const server = createServer((request, response) => {
    const body = files[request.url];
    if (body === undefined) {
      response.writeHead(404).end();
    } else {
      response.writeHead(200).end(body);
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  return { url: `http://127.0.0.1:${server.address().port}`, close: () => server.close() };
}

/** A kit archive as Publish kit packs one: a kit/ folder with its kit.json. */
async function makeKit(root, platform) {
  const folder = join(root, "kit-source");
  mkdirSync(join(folder, "kit"), { recursive: true });
  writeFileSync(join(folder, "kit/kit.json"), JSON.stringify({ platform, revision: "abc1234" }));
  const archive = join(root, "kit-source.tar.gz");
  const result = await bash(root, ["-c", `tar -czf "${archive}" -C "${folder}" kit`]);
  assert.equal(result.code, 0, result.stderr);
  const bytes = readFileSync(archive);
  rmSync(folder, { recursive: true });
  rmSync(archive);
  return { bytes, sha256: createHash("sha256").update(bytes).digest("hex") };
}

test("the launcher version is the one the three files agree on", { skip }, async () => {
  const root = makeRepo("0.7.5");
  const result = await common(root, "launcher_version");
  assert.equal(result.code, 0, result.stderr);
  assert.equal(result.stdout, "0.7.5");
  rmSync(root, { recursive: true });
});

test("three files that disagree stop the release with each one's version", { skip }, async () => {
  const root = makeRepo("0.7.5");
  writeFileSync(join(root, "package.json"), `{\n  "version": "0.7.4"\n}\n`);
  const result = await common(root, "launcher_version");
  assert.notEqual(result.code, 0);
  assert.match(result.stderr, /tauri\.conf\.json 0\.7\.5, package\.json 0\.7\.4, Cargo\.toml 0\.7\.5/);
  rmSync(root, { recursive: true });
});

test("a test build's version is accepted, other suffixes are not", { skip }, async () => {
  for (const version of ["0.7.5-test.1", "0.7.5-test.12"]) {
    const root = makeRepo(version);
    const result = await common(root, "launcher_version");
    assert.equal(result.code, 0, `${version}: ${result.stderr}`);
    assert.equal(result.stdout, version);
    rmSync(root, { recursive: true });
  }
  for (const version of ["0.7.5-2", "0.7.5-test.0", "0.7.5-beta.1", "0.7"]) {
    const root = makeRepo(version);
    const result = await common(root, "launcher_version");
    assert.notEqual(result.code, 0, `${version} was accepted`);
    assert.match(result.stderr, /must be x\.y\.z \(or x\.y\.z-test\.N in a test build\)/);
    rmSync(root, { recursive: true });
  }
});

test("version forms and the release a version belongs to", { skip }, async () => {
  const root = makeRepo();
  const result = await common(
    root,
    [
      'is_release_version 0.7.5 && echo "release 0.7.5"',
      'is_release_version 0.7.5-test.1 || echo "not release 0.7.5-test.1"',
      'is_test_version 0.7.5-test.3 && echo "test 0.7.5-test.3"',
      'is_test_version 0.7.5-3 || echo "not test 0.7.5-3"',
      'echo "$(release_of 0.7.5-test.3) $(release_of 0.7.5)"',
    ].join("; "),
  );
  assert.equal(result.code, 0, result.stderr);
  assert.equal(
    result.stdout,
    "release 0.7.5\nnot release 0.7.5-test.1\ntest 0.7.5-test.3\nnot test 0.7.5-3\n0.7.5 0.7.5\n",
  );
  rmSync(root, { recursive: true });
});

test("a test build's notes are its release's section", { skip }, async () => {
  const root = makeRepo();
  const release = await common(root, "release_notes 0.7.5");
  const testBuild = await common(root, "release_notes 0.7.5-test.4");
  assert.equal(release.code, 0, release.stderr);
  assert.equal(release.stdout, "- Testers can get builds before they are released.\n- A longer item\n  that continues.\n");
  assert.equal(testBuild.stdout, release.stdout);
  const missing = await common(root, "release_notes 0.7.6-test.1");
  assert.notEqual(missing.code, 0);
  assert.match(missing.stderr, /no notes for version 0\.7\.6/);
  rmSync(root, { recursive: true });
});

test("a version's files are under launcher-v<version> on the download host", { skip }, async () => {
  const root = makeRepo();
  const result = await common(root, "version_download_url 0.7.5-test.2");
  assert.equal(result.stdout, "https://updates.alboria.org/launcher-v0.7.5-test.2");
  rmSync(root, { recursive: true });
});

test("setting a test build's version changes only the version lines", { skip }, async () => {
  for (const crlf of [false, true]) {
    const root = makeRepo("0.7.5", { crlf });
    const files = ["src-tauri/tauri.conf.json", "package.json", "src-tauri/Cargo.toml", "src-tauri/Cargo.lock"];
    const before = Object.fromEntries(files.map((file) => [file, readFileSync(join(root, file), "utf8")]));
    const result = await bash(root, ["scripts/set-launcher-version.sh", "0.7.5-test.3"]);
    assert.equal(result.code, 0, result.stderr);
    for (const file of files) {
      const after = readFileSync(join(root, file), "utf8");
      // Only the launcher's own version line changes: in Cargo.lock, not the other package's.
      const changed = after.split("\n").filter((line, index) => line !== before[file].split("\n")[index]);
      assert.equal(changed.length, 1, `${file}: ${changed.join(" | ")}`);
      assert.match(changed[0], /0\.7\.5-test\.3/);
      assert.equal(after.includes("\r\n"), crlf, `${file} kept its line endings`);
    }
    assert.match(readFileSync(join(root, "src-tauri/Cargo.lock"), "utf8"), /name = "aho-corasick"\r?\nversion = "0\.7\.5"/);
    const version = await common(root, "launcher_version");
    assert.equal(version.stdout, "0.7.5-test.3");
    rmSync(root, { recursive: true });
  }
});

test("only a test build of the checkout's release can be set, and only once", { skip }, async () => {
  const root = makeRepo("0.7.5");
  for (const wanted of ["0.7.5", "0.7.5-2", "0.7.6-test.1", "0.7.5-test.0"]) {
    const result = await bash(root, ["scripts/set-launcher-version.sh", wanted]);
    assert.notEqual(result.code, 0, `${wanted} was set`);
    assert.match(result.stderr, /is no test build of 0\.7\.5/);
  }
  assert.equal((await common(root, "launcher_version")).stdout, "0.7.5");
  assert.equal((await bash(root, ["scripts/set-launcher-version.sh", "0.7.5-test.1"])).code, 0);
  const again = await bash(root, ["scripts/set-launcher-version.sh", "0.7.5-test.2"]);
  assert.notEqual(again.code, 0);
  assert.match(again.stderr, /carries 0\.7\.5-test\.1, not a release/);
  rmSync(root, { recursive: true });
});

test("a release build checks its version and notes before anything else", { skip }, async () => {
  // Past those checks it stops at the missing kit, before building.
  const root = makeRepo("0.7.5-test.2");
  const result = await bash(root, ["scripts/release-launcher.sh"]);
  assert.notEqual(result.code, 0);
  assert.match(result.stderr, /No player kit in/);

  const noNotes = makeRepo("0.7.6-test.1");
  const missing = await bash(noNotes, ["scripts/release-launcher.sh"]);
  assert.match(missing.stderr, /no notes for version 0\.7\.6/);

  const publish = await bash(root, ["scripts/release-launcher.sh", "--publish"]);
  assert.notEqual(publish.code, 0);
  assert.match(publish.stderr, /takes no arguments/);
  rmSync(root, { recursive: true });
  rmSync(noNotes, { recursive: true });
});

test("a release build refuses to run with the signing key", { skip }, async () => {
  // Every package's build code would inherit it.
  const root = makeRepo("0.7.5");
  for (const name of ["TAURI_SIGNING_PRIVATE_KEY", "TAURI_SIGNING_PRIVATE_KEY_PASSWORD"]) {
    const result = await bash(root, ["scripts/release-launcher.sh"], { [name]: "secret-value" });
    assert.notEqual(result.code, 0);
    assert.match(result.stderr, /The build must not see the signing key/);
    assert.doesNotMatch(result.stdout + result.stderr, /secret-value/);
  }
  rmSync(root, { recursive: true });
});

test("a release build stops when the level images' upscaler is missing", { skip }, async () => {
  // Past the kit, a release without scripts/build-upscaler.sh's output stops before
  // building: the launcher would otherwise skip the upscale for every player.
  const root = makeRepo("0.7.5-test.2");
  const kitPlatform = process.platform === "darwin" ? "mac-arm64" : "linux-amd64";
  mkdirSync(join(root, "kit", kitPlatform), { recursive: true });
  writeFileSync(join(root, "kit", kitPlatform, "kit.json"), JSON.stringify({ platform: kitPlatform, revision: "abc1234" }));
  const result = await bash(root, ["scripts/release-launcher.sh"]);
  assert.notEqual(result.code, 0);
  assert.match(result.stderr, /No level images' upscaler in .*upscaler-build\/(macos|linux)\. Make it with scripts\/build-upscaler\.sh/);
  rmSync(root, { recursive: true });
});

const ARCHIVES = {
  "darwin-aarch64": (version) => `Azura-Launcher_${version}_aarch64.app.tar.gz`,
  "linux-x86_64": (version) => `Azura-Launcher_${version}_amd64.AppImage`,
  "windows-x86_64": (version) => `Azura-Launcher_${version}_x64-setup.exe`,
};

/**
 * A stand-in for Tauri's command line that signs as its `signer sign` does (minisign's format, see
 * scripts/verify-update-signature.mjs), with the key in base64 PKCS#8 instead of minisign's
 * encrypted one. FAKE_SIGNED_VERSION writes another version than the one asked for.
 */
const FAKE_TAURI = `
const { createHash, createPrivateKey, sign } = require("node:crypto");
const { readFileSync, writeFileSync } = require("node:fs");
const { basename } = require("node:path");
const [signer, command, option, version, file] = process.argv.slice(2);
if (signer !== "signer" || command !== "sign" || option !== "--app-version") process.exit(2);
if (process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD !== "the password") process.exit(3);
const key = createPrivateKey({ key: Buffer.from(process.env.TAURI_SIGNING_PRIVATE_KEY, "base64"), format: "der", type: "pkcs8" });
const first = sign(null, createHash("blake2b512").update(readFileSync(file)).digest(), key);
const comment = "timestamp:1\\tfile:" + basename(file) + "\\tversion:" + (process.env.FAKE_SIGNED_VERSION || version);
const second = sign(null, Buffer.concat([first, Buffer.from(comment)]), key);
const line = Buffer.concat([Buffer.from("ED"), Buffer.from("key-id-1"), first]).toString("base64");
const box = "untrusted comment: test\\n" + line + "\\ntrusted comment: " + comment + "\\n" + second.toString("base64") + "\\n";
writeFileSync(file + ".sig", Buffer.from(box).toString("base64"));
console.log("Public signature: printed");
`.replaceAll("\\\\", "\\");

/** A key pair: the private half for the stand-in signer, the public one as tauri.conf.json has it. */
function makeKey() {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  const raw = Buffer.from(publicKey.export({ format: "jwk" }).x, "base64url");
  const line = Buffer.concat([Buffer.from("Ed"), Buffer.from("key-id-1"), raw]).toString("base64");
  return {
    secret: privateKey.export({ format: "der", type: "pkcs8" }).toString("base64"),
    pubkey: Buffer.from(`untrusted comment: test\n${line}\n`).toString("base64"),
  };
}

/** A repository with the stand-in signer, its public key and dist/<version>/ as the builds leave it. */
function makeBuilt(version, platforms = Object.keys(ARCHIVES)) {
  const root = makeRepo(version.split("-")[0]);
  const key = makeKey();
  const config = JSON.parse(readFileSync(join(root, "src-tauri/tauri.conf.json"), "utf8"));
  writeFileSync(join(root, "src-tauri/tauri.conf.json"), JSON.stringify({ ...config, plugins: { updater: { pubkey: key.pubkey } } }));
  mkdirSync(join(root, "node_modules/@tauri-apps/cli"), { recursive: true });
  // The repository's package.json makes .js files ES modules; the real CLI has its own.
  writeFileSync(join(root, "node_modules/@tauri-apps/cli/package.json"), "{}");
  writeFileSync(join(root, "node_modules/@tauri-apps/cli/tauri.js"), FAKE_TAURI);
  const dist = join(root, "dist", version);
  mkdirSync(dist, { recursive: true });
  for (const platform of platforms) {
    writeFileSync(join(dist, ARCHIVES[platform](version)), `the ${platform} launcher`);
  }
  if (platforms.includes("darwin-aarch64")) {
    writeFileSync(join(dist, `Azura-Launcher_${version}_aarch64.dmg`), "the disk image");
  }
  const env = { TAURI_SIGNING_PRIVATE_KEY: key.secret, TAURI_SIGNING_PRIVATE_KEY_PASSWORD: "the password" };
  return { root, dist, env, sign: (extra) => bash(root, ["scripts/sign-launcher.sh", version], { ...env, ...extra }) };
}

test("the built launchers are signed and get their manifest entries", { skip }, async () => {
  // A test build: its version is not the checkout's, which stays at the release's.
  const version = "0.7.5-test.3";
  const { root, dist, env, sign } = makeBuilt(version);
  const result = await sign();
  assert.equal(result.code, 0, result.stderr);
  for (const [platform, archive] of Object.entries(ARCHIVES)) {
    const entry = JSON.parse(readFileSync(join(dist, `latest-${platform}.json`), "utf8"));
    assert.deepEqual(entry, {
      [platform]: {
        signature: readFileSync(join(dist, `${archive(version)}.sig`), "utf8"),
        url: `https://updates.alboria.org/launcher-v${version}/${archive(version)}`,
      },
    });
    assert.equal(readFileSync(join(dist, archive(version)), "utf8"), `the ${platform} launcher`, "the archive is as built");
  }
  assert.equal(existsSync(join(dist, `Azura-Launcher_${version}_aarch64.dmg.sig`)), false, "the .dmg is not signed");
  assert.equal((result.stdout + result.stderr).includes(env.TAURI_SIGNING_PRIVATE_KEY), false);
  assert.doesNotMatch(result.stdout, /Public signature/);

  // Signing again (the run's failed jobs run once more) starts over.
  assert.equal((await sign()).code, 0);
  // The key may be a file, as when releasing by hand.
  writeFileSync(join(root, "azura.key"), env.TAURI_SIGNING_PRIVATE_KEY);
  assert.equal((await sign({ TAURI_SIGNING_PRIVATE_KEY: join(root, "azura.key") })).code, 0);
  rmSync(root, { recursive: true });
});

test("a platform that did not build is left out; with none, signing fails", { skip }, async () => {
  const some = makeBuilt("0.7.5", ["linux-x86_64"]);
  const result = await some.sign();
  assert.equal(result.code, 0, result.stderr);
  assert.deepEqual(readdirSync(some.dist).sort(), [
    "Azura-Launcher_0.7.5_amd64.AppImage",
    "Azura-Launcher_0.7.5_amd64.AppImage.sig",
    "latest-linux-x86_64.json",
  ]);
  const none = makeBuilt("0.7.5", []);
  assert.match((await none.sign()).stderr, /no platform was built/);
  rmSync(some.root, { recursive: true });
  rmSync(none.root, { recursive: true });
});

test("signing stops at a file no build leaves", { skip }, async () => {
  for (const name of ["Azura-Launcher_0.7.4_amd64.AppImage", "extra.exe", "folder/latest-linux-x86_64.json"]) {
    const { root, dist, sign } = makeBuilt("0.7.5");
    mkdirSync(dirname(join(dist, name)), { recursive: true });
    writeFileSync(join(dist, name), "planted");
    const result = await sign();
    assert.notEqual(result.code, 0, name);
    assert.match(result.stderr, /Nothing is signed/);
    assert.equal(existsSync(join(dist, "Azura-Launcher_0.7.5_amd64.AppImage.sig")), false);
    rmSync(root, { recursive: true });
  }
});

test("a signature no launcher would accept stops the release", { skip }, async () => {
  // Another key than the launchers' own, with the same key id, and another version.
  const { root, sign } = makeBuilt("0.7.5");
  const otherKey = await sign({ TAURI_SIGNING_PRIVATE_KEY: makeKey().secret });
  assert.notEqual(otherKey.code, 0);
  assert.match(otherKey.stderr, /The signature is not of this/);
  const otherVersion = await sign({ FAKE_SIGNED_VERSION: "0.7.4" });
  assert.notEqual(otherVersion.code, 0);
  assert.match(otherVersion.stderr, /is not signed for version 0\.7\.5/);
  const noKey = await sign({ TAURI_SIGNING_PRIVATE_KEY: "" });
  assert.match(noKey.stderr, /TAURI_SIGNING_PRIVATE_KEY is not set/);
  rmSync(root, { recursive: true });
});

test("a kit is fetched by its published version without kit.toml", { skip }, async () => {
  const root = makeRepo();
  const kit = await makeKit(root, "linux-amd64");
  const versionFile = `version = "0.7.5-test.3"\nrevision = "abc1234"\n\n[sha256]\nlinux-amd64 = "${kit.sha256}"\n`;
  const host = await serve({
    "/kits/versions/0.7.5-test.3.toml": versionFile,
    "/kits/versions/0.7.5-test.9.toml": versionFile,
    "/kits/abc1234/azura-kit-linux-amd64.tar.gz": kit.bytes,
  });
  try {
    const env = { AZURA_DOWNLOADS_URL: host.url };
    const fetched = await bash(root, ["scripts/fetch-kit.sh", "linux-amd64", "--version", "0.7.5-test.3"], env);
    assert.equal(fetched.code, 0, fetched.stderr);
    assert.equal(JSON.parse(readFileSync(join(root, "kit/linux-amd64/kit.json"), "utf8")).revision, "abc1234");
    assert.equal(existsSync(join(root, "kit/.version-linux-amd64.toml")), false, "the version file is not left behind");
    assert.match(readFileSync(join(root, "kit.toml"), "utf8"), /^revision = ""$/m, "kit.toml is untouched");

    // A version file of another version, a version that is not published, or a platform it does
    // not list, stop before anything is unpacked.
    const wrong = await bash(root, ["scripts/fetch-kit.sh", "linux-amd64", "--version", "0.7.5-test.9"], env);
    assert.notEqual(wrong.code, 0);
    assert.match(wrong.stderr, /is for version '0\.7\.5-test\.3'/);
    const unpublished = await bash(root, ["scripts/fetch-kit.sh", "linux-amd64", "--version", "0.7.5-test.4"], env);
    assert.notEqual(unpublished.code, 0);
    const otherPlatform = await bash(root, ["scripts/fetch-kit.sh", "win-amd64", "--version", "0.7.5-test.3"], env);
    assert.notEqual(otherPlatform.code, 0);
    assert.match(otherPlatform.stderr, /names no kit for win-amd64/);
  } finally {
    host.close();
    rmSync(root, { recursive: true });
  }
});

test("the kit kit.toml pins is fetched and checked against its hash", { skip }, async () => {
  const root = makeRepo();
  const kit = await makeKit(root, "mac-arm64");
  const host = await serve({ "/kits/abc1234/azura-kit-mac-arm64.tar.gz": kit.bytes });
  try {
    const env = { AZURA_DOWNLOADS_URL: host.url };
    const pin = (sha256) =>
      writeFileSync(join(root, "kit.toml"), `# Header.\nversion = "0.7.5-test.3"\nrevision = "abc1234"\n\n[sha256]\nmac-arm64 = "${sha256}"\n`);
    pin(kit.sha256);
    const fetched = await bash(root, ["scripts/fetch-kit.sh", "mac-arm64"], env);
    assert.equal(fetched.code, 0, fetched.stderr);
    assert.equal(existsSync(join(root, "kit/mac-arm64/kit.json")), true);

    pin("0".repeat(64));
    const mismatch = await bash(root, ["scripts/fetch-kit.sh", "mac-arm64"], env);
    assert.notEqual(mismatch.code, 0);
    assert.match(mismatch.stderr, /not the 0{64} that kit\.toml names/);
  } finally {
    host.close();
    rmSync(root, { recursive: true });
  }
});

test("a kit record is kit.toml's header and the kit version file's lines", { skip }, async () => {
  const root = makeRepo();
  writeFileSync(join(root, "kit.toml"), `# First line.\n# Second line.\nversion = "0.7.4"\nrevision = "old1234"\n`);
  const versionFile = `version = "0.7.5-test.2"\nrevision = "abc1234"\n\n[sha256]\nmac-arm64 = "${"a".repeat(64)}"\n`;
  const host = await serve({
    "/kits/versions/0.7.5-test.2.toml": versionFile,
    "/kits/versions/0.7.5-test.5.toml": versionFile,
  });
  try {
    const env = { AZURA_DOWNLOADS_URL: host.url };
    const written = await bash(root, ["scripts/kit-record.sh", "0.7.5-test.2", "record/kit.toml"], env);
    assert.equal(written.code, 0, written.stderr);
    assert.equal(readFileSync(join(root, "record/kit.toml"), "utf8"), `# First line.\n# Second line.\n${versionFile}`);

    const wrong = await bash(root, ["scripts/kit-record.sh", "0.7.5-test.5", "record/other.toml"], env);
    assert.notEqual(wrong.code, 0);
    assert.match(wrong.stderr, /is for version '0\.7\.5-test\.2'/);
    assert.equal(existsSync(join(root, "record/other.toml")), false);
    const missing = await bash(root, ["scripts/kit-record.sh", "0.7.5-test.9", "record/missing.toml"], env);
    assert.notEqual(missing.code, 0);
  } finally {
    host.close();
    rmSync(root, { recursive: true });
  }
});
