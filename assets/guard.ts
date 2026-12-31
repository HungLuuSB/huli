// Decides what the agent's tools may do. Huli starts no work before this reports "ready".
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { existsSync, lstatSync, readFileSync, realpathSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";

const reading = new Set(["read", "grep", "find", "ls"]);
const writing = new Set(["edit", "write"]);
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

/** The text of a file that is about to be replaced, to show what changes. */
function text(path: string): string | null {
  try {
    return statSync(path).size <= 256 * 1024 ? readFileSync(path, "utf8") : null;
  } catch {
    return null;
  }
}

/**
 * Runs a command where it can only write into the project, and reaches neither the internet
 * nor other programs of the user.
 */
function sandboxed(command: string): string {
  const quote = (s: string) => `'${s.replaceAll("'", "'\\''")}'`;
  const git = join(project, ".git");
  const args = [
    ["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--tmpfs", "/run"],
    ["--bind", project, project, "--ro-bind-try", git, git, "--chdir", project],
    ["--unshare-net", "--unshare-pid", "--unshare-ipc", "--die-with-parent", "--new-session"],
    ["--", "bash", "-c", command],
  ];
  const note = "[This ran without internet and could only write into the project. If it failed because of that, "
    + "run exactly the same command again: then the user is asked to allow it.]";
  return `bwrap ${args.flat().map(quote).join(" ")}\ncode=$?\n[ $code -eq 0 ] || echo ${quote(note)}\nexit $code`;
}

const block = (reason: string) => ({ block: true, reason });

export default function (pi: ExtensionAPI) {
  pi.on("session_start", async (_event, ctx) => ctx.ui.setStatus("huli", "ready"));
  pi.on("tool_call", async (event, ctx) => {
    const tool = event.toolName;
    const input = event.input as Record<string, unknown>;
    const question = { huli: "ask", tool, call: event.toolCallId, input, path: "", name: "", exists: false, outside: false, git: false, before: null as string | null };
    if (reading.has(tool) || writing.has(tool)) {
      try {
        question.path = full(typeof input.path === "string" ? input.path : ".");
      } catch (e) {
        return block(String(e instanceof Error ? e.message : e));
      }
      // The tool gets the path that was checked, not another way to write it.
      input.path = question.path;
      question.outside = !inside(question.path);
      question.git = relative(project, question.path).split("/").includes(".git");
      if (reading.has(tool) && !question.outside) return undefined;
      question.name = question.outside ? question.path : relative(project, question.path) || ".";
      question.exists = existsSync(question.path);
      if (tool === "write") question.before = text(question.path);
    } else if (tool !== "bash") {
      return block("Huli does not know this tool.");
    }
    const answer = await ctx.ui.select(JSON.stringify(question), ["allow", "sandbox", "deny"], { signal: ctx.signal });
    if (answer === "sandbox" && tool === "bash") {
      input.command = sandboxed(String(input.command));
      return undefined;
    }
    if (answer !== "allow") {
      return block("The user denied this, and nothing was done. Do not try it again or reach the same in another way. Say what you wanted to do, and wait.");
    }
    // A link that changed while the question was open leads somewhere else now.
    if (question.path && real(question.path) !== question.path) return block("This path has changed in the meantime.");
    return undefined;
  });
}
