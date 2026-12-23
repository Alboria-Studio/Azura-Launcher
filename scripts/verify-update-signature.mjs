/*
 * Checks an update archive's signature as an installed launcher will: against the public key in
 * src-tauri/tauri.conf.json (plugins.updater.pubkey), for the archive as it is now and for one
 * version. The launchers players have can never take an update signed with another key, and Tauri's
 * CLI only warns about it, so scripts/sign-launcher.sh stops here instead.
 *
 * The formats are minisign's (https://jedisct1.github.io/minisign/), each kept by Tauri in base64
 * as a whole. Public key: a comment line, then base64 of "Ed", the key's 8-byte id and the 32-byte
 * Ed25519 key. Signature: a comment line; base64 of "ED", the key's id and the signature of the
 * file's BLAKE2b-512 hash; the line "trusted comment: ..." (where Tauri writes the version); and
 * base64 of a second signature, over the first one and the trusted comment.
 *
 * Usage: node scripts/verify-update-signature.mjs <tauri.conf.json> <archive> <signature file> <version>
 */

import { createHash, createPublicKey, verify } from "node:crypto";
import { createReadStream, readFileSync } from "node:fs";
import { pipeline } from "node:stream/promises";

const TRUSTED = "trusted comment: ";

function fail(message) {
  console.error(message);
  process.exit(1);
}

const [config, archive, signatureFile, version] = process.argv.slice(2);
if (!version) {
  fail("Usage: node scripts/verify-update-signature.mjs <tauri.conf.json> <archive> <signature file> <version>");
}

/** The lines of a minisign text that Tauri keeps in base64. */
const lines = (text) => Buffer.from(text, "base64").toString("utf8").split(/\r?\n/);

const key = Buffer.from(lines(JSON.parse(readFileSync(config, "utf8")).plugins.updater.pubkey)[1] ?? "", "base64");
if (key.length !== 42 || key.toString("latin1", 0, 2) !== "Ed") {
  fail(`${config} holds no minisign public key.`);
}
const publicKey = createPublicKey({
  key: { kty: "OKP", crv: "Ed25519", x: key.subarray(10).toString("base64url") },
  format: "jwk",
});

const [, signed = "", trusted = "", global = ""] = lines(readFileSync(signatureFile, "utf8"));
const signature = Buffer.from(signed, "base64");
if (signature.length !== 74 || signature.toString("latin1", 0, 2) !== "ED" || !trusted.startsWith(TRUSTED)) {
  fail(`${signatureFile} is no signature of Tauri's.`);
}
if (!signature.subarray(2, 10).equals(key.subarray(2, 10))) {
  fail(`${archive} is signed with another key than the launchers' (plugins.updater.pubkey).`);
}

// The archives are hundreds of megabytes: hashed as they are read.
const hash = createHash("blake2b512");
await pipeline(createReadStream(archive), hash);
if (!verify(null, hash.digest(), publicKey, signature.subarray(10))) {
  fail(`The signature is not of this ${archive}.`);
}
const comment = trusted.slice(TRUSTED.length);
if (!verify(null, Buffer.concat([signature.subarray(10), Buffer.from(comment)]), publicKey, Buffer.from(global, "base64"))) {
  fail(`The trusted comment of ${signatureFile} is not the signed one.`);
}
if (!comment.split("\t").includes(`version:${version}`)) {
  fail(`${archive} is not signed for version ${version} (${comment}).`);
}
