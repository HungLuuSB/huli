// Looks for errors that came with a change of the model, right after it.
import { execFile } from "node:child_process";
import { accessSync, constants, existsSync, readFileSync } from "node:fs";
import { basename, delimiter, dirname, extname, join, relative } from "node:path";

interface Check {
  /** What the model and the user read. */
  name: string;
  /** Two changes with the same key need it only once. */
  key: string;
  cwd: string;
  command: string[];
  /** It can run code of the project, so it only runs in the sandbox. */
  trusted: boolean;
  /** The errors in its output, each with its place. */
  errors: (output: string) => string[];
}

/** Longer than this, nobody wants to wait for after every change. */
const longest = 15_000;
const mostShown = 8;
const mostText = 2_000;

const lines = (pattern: RegExp) => (output: string) => output.split("\n").map((l) => l.trim()).filter((l) => pattern.test(l));

function program(name: string): string | undefined {
  return (process.env.PATH ?? "").split(delimiter).map((dir) => join(dir, name)).find((path) => {
    try {
      accessSync(path, constants.X_OK);
      return true;
    } catch {
      return false;
    }
  });
}

/** The closest folder above a file that has this in it, but not outside of the project. */
function above(file: string, project: string, name: string): string | undefined {
  for (let dir = dirname(file); ; dir = dirname(dir)) {
    if (existsSync(join(dir, name))) return dir;
    if (dir === project || dir === dirname(dir)) return undefined;
  }
}

const python = `
import sys
try:
    compile(open(sys.argv[1], "rb").read(), sys.argv[1], "exec", dont_inherit=True)
except SyntaxError as e:
    print(f"{sys.argv[2]}:{e.lineno}: {type(e).__name__}: {e.msg}")
`;

/** How a file is checked, or nothing when Huli does not know it or the program is not there. */
function find(file: string, project: string): Check | undefined {
  const [end, name] = [extname(file), basename(file)];
  const short = relative(project, file);
  const one = (what: string, command: string[], errors: Check["errors"]): Check => ({ name: what, key: `${what} ${file}`, cwd: project, command, trusted: true, errors });
  if (end === ".rs" || name === "Cargo.toml") {
    const cwd = above(file, project, "Cargo.toml");
    if (!cwd || !program("cargo")) return undefined;
    const command = ["cargo", "check", "--offline", "--quiet", "--all-targets", "--message-format=short"];
    // A broken Cargo.toml has no place in front of its error.
    const errors = (output: string) => {
      const all = lines(/^\S.*:\d+:\d+: error(\[\w+\])?: /)(output);
      return all.length > 0 ? [...new Set(all)] : lines(/^error: (?!could not compile)/)(output);
    };
    return { name: "cargo check", key: `cargo ${cwd}`, cwd, command, trusted: false, errors };
  }
  if ([".ts", ".tsx", ".mts", ".cts"].includes(end)) {
    const cwd = above(file, project, "tsconfig.json");
    const tools = above(file, project, "node_modules/.bin/tsc");
    if (!cwd || !tools) return undefined;
    const command = [join(tools, "node_modules/.bin/tsc"), "--noEmit", "--pretty", "false"];
    return { name: "tsc", key: `tsc ${cwd}`, cwd, command, trusted: false, errors: lines(/^\S.*\(\d+,\d+\): error TS\d+: /) };
  }
  if ([".js", ".mjs", ".cjs"].includes(end) && program("node")) {
    const errors = (output: string) => {
      const error = output.split("\n").find((l) => /^SyntaxError: /.test(l));
      const line = /:(\d+)\n/.exec(output)?.[1];
      // Older versions do not know whether a file is a module.
      return error && !/outside a module|Unexpected token 'export'|import\.meta/.test(error) ? [`${short}:${line ?? "?"}: ${error}`] : [];
    };
    return one("node --check", ["node", "--check", file], errors);
  }
  if (end === ".py") {
    if (program("ruff")) {
      const command = ["ruff", "check", "--isolated", "--no-cache", "--quiet", "--select", "E9,F63,F7,F82", "--output-format", "concise", file];
      return one("ruff", command, lines(/^\S.*:\d+:\d+: /));
    }
    const run = program("python3") ?? program("python");
    return run ? one("python", [run, "-I", "-c", python, file, short], lines(/:\d+: \w+: /)) : undefined;
  }
  if (end === ".sh" || end === ".bash") return one("bash -n", ["bash", "-n", file], (o) => lines(/: line \d+: /)(o).map((l) => l.replace(file, short)));
  if (end === ".go" && program("gofmt")) {
    return one("gofmt", ["gofmt", "-e", "-l", file], (o) => lines(/:\d+:\d+: /)(o).map((l) => l.replace(file, short)));
  }
  return undefined;
}

/** A JSON file needs no program. Some are allowed to have comments. */
function json(file: string, project: string): string[] | undefined {
  if (extname(file) !== ".json" || /^(tsconfig|jsconfig)/.test(basename(file)) || file.includes("/.vscode/")) return undefined;
  try {
    JSON.parse(readFileSync(file, "utf8"));
  } catch (e) {
    if (e instanceof SyntaxError) return [`${relative(project, file)}: ${e.message}`];
  }
  return [];
}

/** The same error a few lines further down is still the same. */
const plain = (error: string) => error.replace(/:\d+(:\d+)?: /, ": ").replace(/\(\d+,\d+\): /, ": ").replace(/: line \d+: /, ": ");

/** The errors that are not in the ones from before. */
function added(before: string[], now: string[]): string[] {
  const known = new Map<string, number>();
  for (const e of before) known.set(plain(e), (known.get(plain(e)) ?? 0) + 1);
  return now.filter((e) => {
    const left = known.get(plain(e)) ?? 0;
    known.set(plain(e), left - 1);
    return left <= 0;
  });
}

export class Watch {
  private project: string;
  /** Puts a command into the sandbox, if there is one. */
  private sandbox: ((command: string[], cwd: string) => string[]) | undefined;
  /** What was there before the first change. Nothing for a check that takes too long. */
  private before = new Map<string, Promise<string[] | undefined>>();
  private changed = new Map<string, { name: string, run: () => Promise<string[] | undefined> }>();
  /** Checks whose last answer had new errors. */
  private told = new Set<string>();
  private open = 0;

  constructor(project: string, sandbox?: (command: string[], cwd: string) => string[]) {
    this.project = project;
    this.sandbox = sandbox;
  }

  private of(file: string) {
    const check = find(file, this.project);
    if (check && (check.trusted || this.sandbox)) return { name: check.name, key: check.key, run: () => this.run(check) };
    if (json(file, this.project) !== undefined) return { name: "JSON", key: `json ${file}`, run: async () => json(file, this.project) };
    return undefined;
  }

  private run(check: Check): Promise<string[] | undefined> {
    const [first, ...args] = check.trusted ? check.command : this.sandbox!(check.command, check.cwd);
    return new Promise((done) => {
      const options = { cwd: check.cwd, timeout: longest, killSignal: "SIGKILL" as const, maxBuffer: 16 << 20, encoding: "utf8" as const };
      execFile(first, args, options, (error, out, err) => {
        const failed = error !== null && (error.killed || typeof error.code !== "number");
        done(failed ? undefined : check.errors(`${out}\n${err}`));
      });
    });
  }

  /** Has to be done before this file changes. */
  async prepare(file: string) {
    const check = this.of(file);
    if (!check) return;
    if (!this.before.has(check.key)) this.before.set(check.key, check.run());
    await this.before.get(check.key);
  }

  /** The model answers several at once, and the last one of them checks all. */
  begin() {
    this.open += 1;
  }

  reset() {
    this.open = 0;
  }

  /** Gives what the model has to know after a change, if there is something. */
  async end(file: string, failed: boolean): Promise<{ text: string, count: number } | undefined> {
    this.open = Math.max(0, this.open - 1);
    const check = this.of(file);
    if (check && !failed) this.changed.set(check.key, check);
    if (this.open > 0 || this.changed.size === 0) return undefined;
    const all = [...this.changed];
    this.changed.clear();
    const parts: string[] = [];
    let count = 0;
    for (const [key, { name, run }] of all) {
      const before = await this.before.get(key);
      if (before === undefined) continue;
      const now = await run();
      if (now === undefined) {
        // It has become too slow.
        this.before.set(key, Promise.resolve(undefined));
        continue;
      }
      const errors = added(before, now);
      if (errors.length > 0) {
        this.told.add(key);
        count += errors.length;
        const more = errors.length > mostShown ? `\nand ${errors.length - mostShown} more` : "";
        const list = errors.slice(0, mostShown).join("\n").slice(0, mostText) + more;
        parts.push(`${name} has ${errors.length === 1 ? "1 new error" : `${errors.length} new errors`} since you began:\n${list}`);
      } else if (this.told.delete(key)) parts.push(`${name} has no new errors any more.`);
    }
    if (parts.length === 0) return undefined;
    const hint = count > 0 ? "\nIf this change has more parts, go on with them. Before you end, repair what is left." : "";
    return { text: `[${parts.join("\n")}${hint}]`, count };
  }
}
