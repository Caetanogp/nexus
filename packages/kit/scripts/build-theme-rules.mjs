#!/usr/bin/env node
// Builds the colour theme rules (crates/nexus-theme-rules, through crates/nexus-theme-rules-wasm) into the kit:
// src/theme-rules/glue.js and glue.d.ts (wasm-bindgen's), bytes.ts (the WebAssembly, as base64) and source-hash.txt
// (which sources it came from; crates/nexus-theme-rules-wasm/tests/kit.rs fails when they change without a rebuild).
//
// Needs: the wasm32-unknown-unknown target (`rustup target add wasm32-unknown-unknown`) and wasm-bindgen's CLI at the
// version Cargo.lock pins (`cargo install wasm-bindgen-cli --version <it> --locked`), on PATH or in $WASM_BINDGEN.
// wasm-opt (binaryen, e.g. `npm install binaryen`), on PATH or in $WASM_OPT, shrinks the module further.
//
//   node packages/kit/scripts/build-theme-rules.mjs

import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../../..");
const OUT = join(ROOT, "packages/kit/src/theme-rules");
const run = (cmd, args, options = {}) => execFileSync(cmd, args, { cwd: ROOT, encoding: "utf8", ...options });

// The sources, as tests/kit.rs lists them: path from the repository root with `/`, sorted.
function sources() {
  const out = [];
  const walk = (dir) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) walk(path);
      else out.push(relative(ROOT, path).replaceAll("\\", "/"));
    }
  };
  for (const dir of ["crates/nexus-theme-rules/src", "crates/nexus-theme-rules/fixtures", "crates/nexus-theme-rules-wasm/src"]) walk(join(ROOT, dir));
  out.push("crates/nexus-theme-rules/Cargo.toml", "crates/nexus-theme-rules-wasm/Cargo.toml");
  return out.sort();
}

// FNV-1a (64 bits) over each source's path, a newline, its text without carriage returns, and a newline.
function sourceHash() {
  const mask = (1n << 64n) - 1n;
  let hash = 0xcbf29ce484222325n;
  const encoder = new TextEncoder();
  for (const path of sources()) {
    const text = readFileSync(join(ROOT, path), "utf8").replaceAll("\r", "");
    for (const byte of encoder.encode(`${path}\n${text}\n`)) {
      hash ^= BigInt(byte);
      hash = (hash * 0x100000001b3n) & mask;
    }
  }
  return hash.toString(16).padStart(16, "0");
}

function pinnedBindgen() {
  const lock = readFileSync(join(ROOT, "Cargo.lock"), "utf8");
  const match = lock.match(/name = "wasm-bindgen"\nversion = "([^"]+)"/);
  if (!match) throw new Error("Cargo.lock has no wasm-bindgen");
  return match[1];
}

const bindgen = process.env.WASM_BINDGEN || "wasm-bindgen";
const want = pinnedBindgen();
const have = run(bindgen, ["--version"]).trim().split(" ").pop();
if (have !== want) throw new Error(`wasm-bindgen ${have} on PATH; Cargo.lock pins ${want}: cargo install wasm-bindgen-cli --version ${want} --locked`);

// Panic messages carry source paths: name them from the repository and cargo's home, not from this machine, so the
// committed module holds no local folder.
const cargoHome = process.env.CARGO_HOME || join(homedir(), ".cargo");
const local = [
  [ROOT, "/src"],
  [cargoHome, "/cargo"],
  [join(homedir(), ".cargo"), "/cargo"],
  [homedir(), "/home"],
];
const remap = local.map(([from, to]) => `--remap-path-prefix=${from}=${to}`);
const rustflags = [process.env.CARGO_ENCODED_RUSTFLAGS, ...remap].filter(Boolean).join("\x1f");
run("cargo", ["build", "--locked", "-p", "nexus-theme-rules-wasm", "--target", "wasm32-unknown-unknown", "--profile", "wasm"], {
  stdio: "inherit",
  env: { ...process.env, CARGO_ENCODED_RUSTFLAGS: rustflags },
});
const targetDir = JSON.parse(run("cargo", ["metadata", "--format-version", "1", "--no-deps"])).target_directory;
const built = join(targetDir, "wasm32-unknown-unknown", "wasm", "nexus_theme_rules_wasm.wasm");

// Work beside cargo's own output, not in the system's temp folder.
const tmp = join(targetDir, "theme-rules-kit");
rmSync(tmp, { recursive: true, force: true });
mkdirSync(tmp, { recursive: true });
try {
  run(bindgen, ["--target", "web", "--out-dir", tmp, "--out-name", "glue", "--no-typescript", built]);
  run(bindgen, ["--target", "web", "--out-dir", join(tmp, "types"), "--out-name", "glue", built]);
  let wasm = join(tmp, "glue_bg.wasm");
  try {
    const opt = process.env.WASM_OPT || "wasm-opt";
    // An npm-installed wasm-opt is a .cmd shim on Windows, which only a shell runs.
    run(opt, ["-Oz", "--enable-bulk-memory", "--enable-nontrapping-float-to-int", wasm, "-o", join(tmp, "opt.wasm")], { shell: opt.endsWith(".cmd") });
    wasm = join(tmp, "opt.wasm");
  } catch {
    console.warn("wasm-opt not found: the module is left as wasm-bindgen wrote it");
  }
  const bytes = readFileSync(wasm);
  const text = bytes.toString("latin1");
  for (const [from] of local) {
    for (const path of new Set([from, from.replaceAll("\\", "/")])) {
      if (text.includes(path)) throw new Error(`the module still names a local folder (${path}): not written`);
    }
  }
  // The module is always passed in (bytes.ts). wasm-bindgen's fallback to a `glue_bg.wasm` beside the glue names a file
  // that does not exist, which a bundler resolving `new URL(…, import.meta.url)` would fail on.
  const fallback = "module_or_path = new URL('glue_bg.wasm', import.meta.url);";
  const glue = readFileSync(join(tmp, "glue.js"), "utf8");
  if (glue.split(fallback).length !== 2) throw new Error(`wasm-bindgen ${want}'s glue no longer has one \`${fallback}\``);
  const noFallback = glue.replace(fallback, 'throw new Error("pass the theme rules\' module in");');
  writeFileSync(join(OUT, "glue.js"), `// Generated by packages/kit/scripts/build-theme-rules.mjs (wasm-bindgen ${want}). Do not edit.\n${noFallback}`);
  writeFileSync(join(OUT, "glue.d.ts"), `// Generated by packages/kit/scripts/build-theme-rules.mjs (wasm-bindgen ${want}). Do not edit.\n${readFileSync(join(tmp, "types", "glue.d.ts"), "utf8")}`);
  writeFileSync(
    join(OUT, "bytes.ts"),
    `// Generated by packages/kit/scripts/build-theme-rules.mjs from crates/nexus-theme-rules-wasm. Do not edit.\n// ${bytes.length} bytes.\nexport const WASM_BASE64 =\n  "${bytes.toString("base64")}";\n`,
  );
  writeFileSync(join(OUT, "source-hash.txt"), `${sourceHash()}\n`);
  console.log(`theme rules: ${bytes.length} bytes of WebAssembly into packages/kit/src/theme-rules`);
} finally {
  if (existsSync(tmp)) rmSync(tmp, { recursive: true, force: true });
}
