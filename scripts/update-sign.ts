#!/usr/bin/env bun
import {
  createPrivateKey,
  createPublicKey,
  generateKeyPairSync,
  sign as edSign,
  verify as edVerify,
  type KeyObject,
} from "node:crypto";
import { readFileSync } from "node:fs";

const DOMAIN = "baleen-update-v1";
// Ed25519 PKCS#8 DER prefix: ends with the raw 32-byte seed.
const PKCS8_ED25519_PREFIX = Buffer.from("302e020100300506032b657004220420", "hex");
// Ed25519 SPKI DER prefix: ends with the raw 32-byte public key.
const SPKI_ED25519_PREFIX = Buffer.from("302a300506032b6570032100", "hex");

function usage(): never {
  console.error(`Usage:
  bun scripts/update-sign.ts keygen
  bun scripts/update-sign.ts sign --version <v> --sha256 <hex> --url <url> [--key-file <path>]
  bun scripts/update-sign.ts verify --version <v> --sha256 <hex> --url <url> --signature <b64> --pubkey <b64>`);
  process.exit(2);
}

function buildMessage(version: string, sha256: string, url: string): Buffer {
  if (!version) throw new Error("--version must be non-empty");
  if (!/^[0-9a-f]{64}$/.test(sha256)) {
    throw new Error("--sha256 must be 64 lowercase hex characters");
  }
  return Buffer.from(`${DOMAIN}\n${version}\n${sha256}\n${url}`, "utf8");
}

function parseBase64Key(raw: string, label: string): Buffer {
  const trimmed = raw.trim();
  const bytes = Buffer.from(trimmed, "base64");
  if (bytes.length !== 32 || bytes.toString("base64") !== trimmed) {
    throw new Error(`${label} must be standard base64 of 32 raw bytes`);
  }
  return bytes;
}

function privateKeyFromSeed(seed: Buffer): KeyObject {
  return createPrivateKey({
    key: Buffer.concat([PKCS8_ED25519_PREFIX, seed]),
    format: "der",
    type: "pkcs8",
  });
}

function publicKeyFromRaw(raw: Buffer): KeyObject {
  return createPublicKey({
    key: Buffer.concat([SPKI_ED25519_PREFIX, raw]),
    format: "der",
    type: "spki",
  });
}

function parseOptions(args: string[]): Record<string, string> {
  const options: Record<string, string> = {};
  for (let i = 0; i < args.length; i++) {
    const arg = args[i];
    if (!arg.startsWith("--")) throw new Error(`Unexpected argument: ${arg}`);
    const name = arg.slice(2);
    const value = args[i + 1];
    if (value === undefined || value.startsWith("--")) {
      throw new Error(`Missing value for --${name}`);
    }
    options[name] = value;
    i++;
  }
  return options;
}

function readPrivateKeyRaw(options: Record<string, string>): string {
  const keyFile = options["key-file"];
  if (keyFile) return readFileSync(keyFile, "utf8").trim();
  const envKey = process.env.BALEEN_UPDATE_PRIVATE_KEY;
  if (envKey) return envKey.trim();
  throw new Error("Set BALEEN_UPDATE_PRIVATE_KEY or pass --key-file <path>");
}

function requireOption(options: Record<string, string>, name: string): string {
  const value = options[name];
  if (value === undefined) throw new Error(`Missing --${name}`);
  return value;
}

function keygen(): void {
  const { privateKey, publicKey } = generateKeyPairSync("ed25519");
  const pkcs8 = privateKey.export({ type: "pkcs8", format: "der" }) as Buffer;
  const spki = publicKey.export({ type: "spki", format: "der" }) as Buffer;
  const seed = pkcs8.subarray(pkcs8.length - 32);
  const rawPublic = spki.subarray(spki.length - 32);
  console.log(`BALEEN_UPDATE_PUBKEY=${rawPublic.toString("base64")}`);
  console.log(`BALEEN_UPDATE_PRIVATE_KEY=${seed.toString("base64")}`);
  console.error(
    "Store BALEEN_UPDATE_PRIVATE_KEY in GCP Secret Manager and never commit it to the repository.",
  );
}

function sign(options: Record<string, string>): void {
  const version = requireOption(options, "version");
  const sha256 = requireOption(options, "sha256");
  const url = requireOption(options, "url");
  const message = buildMessage(version, sha256, url);
  const seed = parseBase64Key(readPrivateKeyRaw(options), "BALEEN_UPDATE_PRIVATE_KEY");
  const signature = edSign(null, message, privateKeyFromSeed(seed));
  console.log(signature.toString("base64"));
}

function verify(options: Record<string, string>): void {
  const version = requireOption(options, "version");
  const sha256 = requireOption(options, "sha256");
  const url = requireOption(options, "url");
  const signatureB64 = requireOption(options, "signature");
  const pubkeyB64 = requireOption(options, "pubkey");
  const message = buildMessage(version, sha256, url);
  const signature = Buffer.from(signatureB64.trim(), "base64");
  const rawPublic = parseBase64Key(pubkeyB64, "--pubkey");
  let valid = false;
  if (signature.length === 64 && signature.toString("base64") === signatureB64.trim()) {
    try {
      valid = edVerify(null, message, publicKeyFromRaw(rawPublic), signature);
    } catch {
      valid = false;
    }
  }
  if (valid) {
    console.log("valid");
    process.exit(0);
  }
  console.error("invalid");
  process.exit(1);
}

function pubkey(options: Record<string, string>): void {
  const seed = parseBase64Key(readPrivateKeyRaw(options), "BALEEN_UPDATE_PRIVATE_KEY");
  const spki = createPublicKey(privateKeyFromSeed(seed)).export({
    type: "spki",
    format: "der",
  }) as Buffer;
  console.log(spki.subarray(spki.length - 32).toString("base64"));
}

function main(): void {
  const [command, ...rest] = process.argv.slice(2);
  switch (command) {
    case "keygen":
      keygen();
      return;
    case "sign":
      sign(parseOptions(rest));
      return;
    case "verify":
      verify(parseOptions(rest));
      return;
    case "pubkey":
      pubkey(parseOptions(rest));
      return;
    default:
      usage();
  }
}

try {
  main();
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exit(1);
}
