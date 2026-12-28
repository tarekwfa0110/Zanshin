import { mkdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const sourceDir = path.join(repoRoot, "extension");
const targetDir = path.join(repoRoot, "extension-firefox");

export const FIREFOX_ADDON_ID = "zanshin-focus-guard@zanshin.local";
const COPIED_FILES = [
  "rules.js",
  "tabs.js",
  "service-worker.js",
  "popup.html",
  "popup.js",
  "popup.css",
];

async function buildFirefoxManifest() {
  const sourceManifest = JSON.parse(
    await readFile(path.join(sourceDir, "manifest.json"), "utf8"),
  );
  return {
    manifest_version: 3,
    name: sourceManifest.name,
    version: sourceManifest.version,
    description: sourceManifest.description,
    // `favicon` is a Chromium-only API; Firefox exposes icons through
    // tabs.Tab.favIconUrl instead.
    permissions: sourceManifest.permissions.filter((permission) => permission !== "favicon"),
    background: {
      scripts: ["service-worker.js"],
      type: "module",
    },
    action: sourceManifest.action,
    browser_specific_settings: {
      gecko: {
        id: FIREFOX_ADDON_ID,
        strict_min_version: "113.0",
      },
    },
  };
}

async function expectedFiles() {
  const files = new Map();
  for (const file of COPIED_FILES) {
    files.set(file, await readFile(path.join(sourceDir, file), "utf8"));
  }
  const manifest = await buildFirefoxManifest();
  files.set("manifest.json", `${JSON.stringify(manifest, null, 2)}\n`);
  return files;
}

async function build() {
  const files = await expectedFiles();
  await mkdir(targetDir, { recursive: true });
  for (const [file, contents] of files) {
    await writeFile(path.join(targetDir, file), contents, "utf8");
  }
  console.log(`Built Firefox extension in ${path.relative(repoRoot, targetDir)}.`);
}

async function check() {
  const files = await expectedFiles();
  const drift = [];
  for (const [file, expected] of files) {
    let actual = null;
    try {
      actual = await readFile(path.join(targetDir, file), "utf8");
    } catch {
      actual = null;
    }
    if (actual !== expected) {
      drift.push(file);
    }
  }
  if (drift.length > 0) {
    console.error(
      `Firefox extension is out of date (${drift.join(", ")}). Run \`npm run build:firefox-extension\`.`,
    );
    process.exitCode = 1;
    return;
  }
  console.log("Firefox extension is up to date.");
}

const isMain =
  process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href;

if (isMain) {
  if (process.argv.includes("--check")) {
    await check();
  } else {
    await build();
  }
}
