import { copyFileSync, existsSync, mkdirSync, watch as fsWatch } from "node:fs";
import { join } from "node:path";

const ROOT = join(import.meta.dir, "..");
const UI_DIR = join(ROOT, "UI");
const DIST_DIR = join(ROOT, "dist");
const COPIED_FILES = ["index.html", "app.css"];

function timestamp(): string {
  return new Date().toLocaleTimeString("ja-JP", { hour12: false });
}

async function build(): Promise<void> {
  mkdirSync(DIST_DIR, { recursive: true });
  const result = await Bun.build({
    entrypoints: [join(UI_DIR, "main.ts")],
    target: "browser",
    outdir: DIST_DIR,
    minify: false,
  });
  if (!result.success) {
    for (const log of result.logs) console.error(log);
    throw new Error("UI build failed");
  }
  for (const file of COPIED_FILES) {
    const src = join(UI_DIR, file);
    if (existsSync(src)) copyFileSync(src, join(DIST_DIR, file));
  }
}

let building = false;
let pendingReason: string | null = null;

async function rebuild(reason: string): Promise<void> {
  if (building) {
    pendingReason = reason;
    return;
  }
  building = true;
  try {
    await build();
    console.log(`[${timestamp()}] rebuilt (${reason})`);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    console.error(`[${timestamp()}] build failed: ${message}`);
  } finally {
    building = false;
    if (pendingReason !== null) {
      const next = pendingReason;
      pendingReason = null;
      void rebuild(next);
    }
  }
}

try {
  await build();
  console.log(`[${timestamp()}] initial build complete`);
} catch (error) {
  const message = error instanceof Error ? error.message : String(error);
  console.error(`[${timestamp()}] initial build failed: ${message}`);
}

let timer: ReturnType<typeof setTimeout> | undefined;
const watcher = fsWatch(UI_DIR, { recursive: true }, (_event, filename) => {
  if (filename) {
    const name = String(filename);
    if (name.startsWith(".") || name.includes("/.")) return;
  }
  if (timer !== undefined) clearTimeout(timer);
  timer = setTimeout(() => {
    timer = undefined;
    void rebuild(filename ? String(filename) : "UI");
  }, 100);
});

console.log(`[${timestamp()}] watching ${UI_DIR}`);

function shutdown(): void {
  if (timer !== undefined) clearTimeout(timer);
  watcher.close();
  process.exit(0);
}

process.on("SIGINT", shutdown);
process.on("SIGTERM", shutdown);
