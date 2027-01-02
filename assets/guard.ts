// Decides what the agent's tools may do. Huli starts no work before this reports "ready".
import type { ExtensionAPI, ExtensionContext, ToolCallEvent } from "@earendil-works/pi-coding-agent";
import { createHash } from "node:crypto";
import { constants, copyFileSync, existsSync, lstatSync, mkdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve } from "node:path";
import { type TSchema, Type } from "typebox";
import { Watch } from "./check.ts";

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

/** Where the copies for "undo" of this turn go. Commands do not need to know. */
const copies = process.env.HULI_UNDO ?? "";
delete process.env.HULI_UNDO;

function copy(from: string, to: string) {
  if (existsSync(from)) copyFileSync(from, to, constants.COPYFILE_FICLONE);
  else rmSync(to, { force: true });
}

/** The folders that a new file needs, the innermost first. */
function missing(path: string): string[] {
  const parent = dirname(path);
  return existsSync(parent) ? [] : [parent, ...missing(parent)];
}

/** Keeps a file as it was before its first change of this turn, and as it is now. */
function keep(path: string, first: boolean) {
  if (!copies) return;
  const name = join(copies, createHash("sha256").update(path).digest("hex").slice(0, 24));
  try {
    if (!existsSync(`${name}.json`)) {
      if (!first) return;
      mkdirSync(copies, { recursive: true, mode: 0o700 });
      copy(path, `${name}.before`);
      copy(path, `${name}.after`);
      writeFileSync(`${name}.json`, JSON.stringify({ path, folders: missing(path) }));
    } else if (!first) copy(path, `${name}.after`);
  } catch (e) {
    console.error(`no copy of ${path} for undo: ${e}`);
  }
}

/** What hides the files of the user: arguments from before the project is put in its place, and from after it. */
const [hide, hidden]: string[][] = JSON.parse(process.env.HULI_SANDBOX ?? "[[], []]");
delete process.env.HULI_SANDBOX;

/**
 * Runs a program where it can only write into the project, and reaches neither the internet
 * nor other programs and files of the user. With `apart`, it has a session of its own already. Another one would only
 * keep it from being stopped in its first moment.
 */
function sandbox(command: string[], folder: string, apart = false): string[] {
  const git = join(project, ".git");
  return [
    ["bwrap", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--tmpfs", "/run"],
    hide,
    ["--bind", project, project, "--ro-bind-try", git, git, "--chdir", folder],
    hidden,
    ["--unshare-net", "--unshare-pid", "--unshare-ipc", "--die-with-parent", ...(apart ? [] : ["--new-session"]), "--"],
    command,
  ].flat();
}

/** Finds new errors after a change, if the user wants that: "sandbox", or "plain" where there is none. */
const watch = process.env.HULI_CHECK ? new Watch(project, process.env.HULI_CHECK === "sandbox" ? sandbox : undefined) : undefined;
delete process.env.HULI_CHECK;

/** The same for a command of the model. */
function sandboxed(command: string): string {
  const quote = (s: string) => `'${s.replaceAll("'", "'\\''")}'`;
  const note = "[This ran without internet, could only write into the project, and saw no other files of the user. If it failed because of that, "
    + (alone ? "find another way, or go on without it and say so in your report.]" : "run exactly the same command again: then the user is asked to allow it.]");
  return `${sandbox(["bash", "-c", command], project, true).map(quote).join(" ")}\ncode=$?\n[ $code -eq 0 ] || echo ${quote(note)}\nexit $code`;
}

/** The same text without the numbers that `numbered` puts before each line. */
function bare(text: string): string {
  const lines = text.split("\n");
  const all = lines.every((l) => l === "" || /^ *\d+\t/.test(l));
  return all ? lines.map((l) => l.replace(/^ *\d+\t/, "")).join("\n") : text;
}

/** Puts its number before each line of a file, so that the model does not have to count. */
function numbered(text: string, first: number): string {
  // The notice about what was left out is not a part of the file.
  const cut = text.search(/\n\n\[(Showing lines \d+-\d+ of|\d+ more lines in file)[^\n]*\]$/);
  const lines = (cut < 0 ? text : text.slice(0, cut)).split("\n");
  const end = lines.length > 1 && lines.at(-1) === "" ? lines.length - 1 : lines.length;
  return lines.map((l, i) => (i < end ? `${first + i}\t${l}` : l)).join("\n") + (cut < 0 ? "" : text.slice(cut));
}

/** Nobody can answer: this is a task from the queue, in a copy of the project. */
const alone = Boolean(process.env.HULI_ALONE);
delete process.env.HULI_ALONE;
const nobody = "This is not allowed for a task, and nobody is there to allow it. Find a way that stays in the project folder "
  + "and needs no internet, or go on without it and say so in your report.";

const denied = alone ? nobody : "The user denied this, and nothing was done. Do not try it again or reach the same in another way. Say what you wanted to do, and wait.";

/** Tools of extensions, which Huli asks for. */
const given: { name: string, about: string, input: object }[] = JSON.parse(process.env.HULI_TOOLS ?? "[]");
delete process.env.HULI_TOOLS;

/** A tool that Huli does: it asks the user if it has to, and hands back the text. */
function huli(pi: ExtensionAPI, name: string, description: string, parameters: TSchema) {
  pi.registerTool({
    name, label: name, description, parameters,
    async execute(call, input, signal, _onUpdate, ctx) {
      const answer = await ctx.ui.input(JSON.stringify({ huli: "ask", tool: name, call, input }), undefined, { signal });
      if (answer === undefined || answer === "deny") throw new Error(denied);
      const { text, error } = JSON.parse(answer);
      if (text === undefined) throw new Error(error);
      return { content: [{ type: "text", text }], details: {} };
    },
  });
}

/** Commands use the Python environment of the project, also one that was made a moment ago. */
function activate() {
  const env = [".venv", "venv"].map((name) => join(project, name)).find((e) => existsSync(join(e, "bin/python")));
  if (!env || process.env.VIRTUAL_ENV === env) return;
  process.env.VIRTUAL_ENV = env;
  process.env.PATH = `${join(env, "bin")}:${process.env.PATH ?? ""}`;
  delete process.env.PYTHONHOME;
}

const block = (reason: string) => ({ block: true, reason });

/** A step is one use of a tool. After this many equal results, or uses in total, it is not done again. */
const mostEqual = 3;
const mostUses = 10;
/** So many refused repeats are fine. After them the model is stuck, and Huli stops it. */
const mostRefused = 2;
const repeated = "This was not done again, because you did exactly this several times already. Use what it gave you, "
  + "do it in another way, or say what is missing, and stop.";
const steps = new Map<string, { writes: boolean, result: string, equal: number, uses: number }>();
const running = new Map<string, string>();
let refused = 0;

/** While the model shall only read and then write, so many changes and commands are refused. They count together, also when each is another one. */
const mostEarly = 4;
let early = 0;
const notYet = ["Nothing is changed or run now. Only read the files you need, and then write what was asked for.",
  "This does not work in this step, also not with another command. You know enough: write your answer now, in the form that was asked for, "
  + "and use no tool before it. Where you are not sure, take the simplest."];

function remember(step: string, tool: string, result: string, failed: boolean) {
  const writes = writing.has(tool);
  // After a new change the same command or search can bring something else.
  if (writes && !failed && !steps.has(step)) {
    for (const [s, { writes }] of steps) if (!writes) steps.delete(s);
    refused = 0;
  }
  const old = steps.get(step);
  steps.set(step, { writes, result, equal: old?.result === result ? old.equal + 1 : 1, uses: (old?.uses ?? 0) + 1 });
}

export default function (pi: ExtensionAPI) {
  pi.on("session_start", async (_event, ctx) => ctx.ui.setStatus("huli", "ready"));
  huli(pi, "helper", "Give one task to a helper: another agent that starts fresh, can only read the project, and gives back "
    + "a short answer. Use it to search many files, or to review work, so that this conversation stays small. Do not use it "
    + "for what one or two reads can answer.", Type.Object({
    task: Type.String({ description: "all it needs to know, because it knows nothing of this conversation: what to find or review, where, and what to give back" }),
    changes: Type.Optional(Type.Boolean({ description: "true hands it the changes that are not committed (git diff), for a review of them. You do not need to look at them first" })),
  }));
  huli(pi, "ask_user", "Ask the user one question and wait for the answer. Use it when a decision is theirs, changes what you do, and "
    + "cannot be found in the project. The user picks one of your choices or writes another answer.", Type.Object({
    question: Type.String({ description: "one short question, with what the user has to know to decide" }),
    choices: Type.Array(Type.String(), { description: "2 to 5 short answers, the one you would take first. None for \"other\": the user always has that" }),
  }));
  huli(pi, "web_search", "Search the web. Gives the best pages with their address and the parts that fit.", Type.Object({
    query: Type.String({ description: "what to look for, in a few words or a sentence" }),
  }));
  huli(pi, "web_read", "Read a page of the web as text.", Type.Object({
    url: Type.String({ description: "the full address, usually from a search" }),
    offset: Type.Optional(Type.Integer({ description: "the character to go on from, for a long page" })),
  }));
  for (const t of given) huli(pi, t.name, t.about, Type.Unsafe(t.input));
  pi.on("message_start", async (event) => {
    if (event.message.role === "assistant") watch?.reset();
    // The user may want something done again.
    if (event.message.role !== "user") return;
    steps.clear();
    [refused, early] = [0, 0];
  });
  pi.on("tool_call", async (event, ctx) => {
    if (event.toolName === "bash") activate();
    // Before anything changes the input.
    const step = JSON.stringify([event.toolName, event.input]);
    const old = steps.get(step);
    if (old && (old.equal >= mostEqual || old.uses >= mostUses)) {
      refused += 1;
      if (early) early += 1;
      if (refused > mostRefused || (alone && early >= mostEarly)) ctx.ui.setStatus("huli", "stuck");
      return block(repeated);
    }
    const no = await check(event, ctx);
    if (no) remember(step, event.toolName, no.reason, true);
    else running.set(event.toolCallId, step);
    return no;
  });
  const check = async (event: ToolCallEvent, ctx: ExtensionContext) => {
    const tool = event.toolName;
    const input = event.input as Record<string, unknown>;
    const question = { huli: "ask", tool, call: event.toolCallId, input, path: "", name: "", exists: false, outside: false, git: false, before: null as string | null, at: [] as number[] };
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
      if (tool === "edit" && Array.isArray(input.edits)) {
        const now = text(question.path);
        input.edits = input.edits.map((e) => {
          const [from, to] = [String(e.oldText), String(e.newText)];
          const copied = now !== null && !now.includes(from) && now.includes(bare(from));
          return copied ? { ...e, oldText: bare(from), newText: bare(to) } : e;
        });
        // The line where each change starts, or 0.
        question.at = (input.edits as { oldText: string }[]).map((e) => {
          const place = now === null ? -1 : now.indexOf(e.oldText);
          return place < 0 ? 0 : now!.slice(0, place).split("\n").length;
        });
      }
    } else if (["web_search", "web_read", "helper", "ask_user"].includes(tool) || given.some((t) => t.name === tool)) {
      return undefined;
    } else if (tool !== "bash") {
      return block("Huli does not know this tool.");
    }
    // The errors from before are collected while the user decides.
    if (writing.has(tool)) activate();
    const prepared = writing.has(tool) && !question.outside ? watch?.prepare(question.path) : undefined;
    const answer = await ctx.ui.select(JSON.stringify(question), ["allow", "sandbox", "deny", "plan"], { signal: ctx.signal });
    if (answer === "sandbox" && tool === "bash") {
      input.command = sandboxed(String(input.command));
      return undefined;
    }
    if (answer === "plan") {
      early += 1;
      // For a plan the user is there, and can stop it.
      if (alone && early >= mostEarly) ctx.ui.setStatus("huli", "stuck");
      return block(notYet[early > 1 ? 1 : 0]);
    }
    if (answer !== "allow") {
      return block(denied);
    }
    // A link that changed while the question was open leads somewhere else now.
    if (question.path && real(question.path) !== question.path) return block("This path has changed in the meantime.");
    if (writing.has(tool)) {
      await prepared;
      keep(question.path, true);
      watch?.begin();
    }
    return undefined;
  };
  pi.on("tool_result", async (event) => {
    if (writing.has(event.toolName)) keep(String((event.input as { path?: string }).path), false);
    const step = running.get(event.toolCallId);
    running.delete(event.toolCallId);
    if (step) remember(step, event.toolName, JSON.stringify(event.content), event.isError);
    if (writing.has(event.toolName)) {
      const found = await watch?.end(String((event.input as { path?: string }).path), event.isError);
      if (!found) return undefined;
      const details = { ...(event.details as object | undefined), check: found.text, errors: found.count };
      return { content: [...event.content, { type: "text" as const, text: found.text }], details };
    }
    const [part] = event.content;
    if (event.toolName !== "read" || event.isError || event.content.length !== 1 || part.type !== "text" || part.text === "") return undefined;
    const details = event.details as { truncation?: { firstLineExceedsLimit?: boolean } } | undefined;
    if (details?.truncation?.firstLineExceedsLimit) return undefined;
    const from = Number((event.input as { offset?: number }).offset ?? 1);
    return { content: [{ ...part, text: numbered(part.text, Math.max(1, Math.floor(from))) }] };
  });
}
