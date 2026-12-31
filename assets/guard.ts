// Decides what the agent's tools may do. Huli starts no work before this reports "ready".
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { lstatSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";

const reading = new Set(["read", "grep", "find", "ls"]);
const project = realpathSync(process.cwd());

/** Where a path really leads, with all links followed, also when it does not exist. */
function real(path: string): string {
  try {
    return realpathSync(path);
  } catch {
    const link = lstatSync(path, { throwIfNoEntry: false });
    if (link || dirname(path) === path) throw new Error("This path cannot be followed.");
    return join(real(dirname(path)), basename(path));
  }
}

function full(path: string): string {
  const plain = path.replace(/^@/, "").replace(/^~(?=\/|$)/, homedir());
  return real(resolve(project, plain));
}

function inside(path: string): boolean {
  const way = relative(project, path);
  return way !== ".." && !way.startsWith("../") && !isAbsolute(way);
}

export default function (pi: ExtensionAPI) {
  pi.on("session_start", async (_event, ctx) => ctx.ui.setStatus("huli", "ready"));
  pi.on("tool_call", async (event) => {
    if (!reading.has(event.toolName)) {
      return { block: true, reason: "Huli allows only reading for now. Do not try this again." };
    }
    const input = event.input as { path?: unknown };
    let path: string;
    try {
      path = full(typeof input.path === "string" ? input.path : ".");
    } catch (e) {
      return { block: true, reason: String(e instanceof Error ? e.message : e) };
    }
    if (!inside(path)) {
      return { block: true, reason: "This is outside the project folder, which Huli does not allow. Do not try it again." };
    }
    // The tool gets the path that was checked, not another way to write it.
    input.path = path;
  });
}
