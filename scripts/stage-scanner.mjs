// Builds the Scanner and puts it where the installer build looks for it. Tauri wants the
// target's name in the file name; the installed file is plain shifttree-scan.exe again.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const run = (...args) => execFileSync("cargo", args, { cwd: root, stdio: ["ignore", "pipe", "inherit"], encoding: "utf8" });

run("build", "--release", "-p", "shifttree-scan");
const target = JSON.parse(run("metadata", "--no-deps", "--format-version", "1")).target_directory;
const triple = execFileSync("rustc", ["-vV"], { cwd: root, encoding: "utf8" }).match(/^host: (.+)$/m)[1].trim();
const to = join(root, "app", "src-tauri", "binaries");
mkdirSync(to, { recursive: true });
copyFileSync(join(target, "release", "shifttree-scan.exe"), join(to, `shifttree-scan-${triple}.exe`));
