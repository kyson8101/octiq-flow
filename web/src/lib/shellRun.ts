/** The fences labelled as shell. A `text` or unlabelled one is judged by its
 *  lines instead (`looksLikeShell`); any other label never runs. */
export function isShellFence(language: string): boolean {
  return ["bash", "sh", "zsh", "shell", "console"].includes(language);
}

/** What a closed fence's Run would send, or `""` for no Run. `className` is the
 *  code element's own: a label this app cannot read is still a label. */
export function runnableCommand(className: string, text: string): string {
  const label = /(?:^|\s)language-(\S*)/.exec(className)?.[1] ?? "";
  if (isShellFence(label)) return shellCommand(label, text);
  return (label === "" || label === "text") && looksLikeShell(text) ? shellCommand(label, text) : "";
}

/** Check the parser's own source range, not the whole Markdown block. The
 * parser already handles container boundaries; the last line must still be a
 * real closer in the original reply, never closeFence's synthetic suffix. */
export function fencedCodeClosed(source: string, content: string, start?: number, end?: number): boolean {
  if (start === undefined || end === undefined || end > source.length) return false;
  const block = source.slice(start, end);
  const opener = /^(`{3,}|~{3,})/.exec(block);
  if (!opener || !block.includes("\n")) return false;
  // hast adds one newline per code-content line. A true closer contributes
  // another source line break; a fence-looking line still inside the code
  // (for example an extra quote marker) must not count as a closer.
  if ((block.match(/\n/g)?.length ?? 0) <= (content.match(/\n/g)?.length ?? 0)) return false;
  const last = block.slice(block.lastIndexOf("\n") + 1).replace(/\r$/, "");
  const closer = /^[ \t]*(?:>[ \t]*)*(`{3,}|~{3,})[ \t]*$/.exec(last);
  return !!closer && closer[1][0] === opener[1][0] && closer[1].length >= opener[1].length;
}

/** Only a trailing escape or open quote justifies a console continuation.
 * Multiline substitutions/heredocs need a shell parser: decline those rather
 * than risk mistaking their output for code. */
function continuation(command: string): boolean | null {
  let quote = "";
  let escaped = false;
  for (let i = 0; i < command.length; i++) {
    const c = command[i];
    if (escaped) { escaped = false; continue; }
    if (quote === "'") { if (c === "'") quote = ""; continue; }
    if (c === "\\") { escaped = true; continue; }
    if (c === "`" || (c === "$" && command[i + 1] === "(") ||
        (!quote && c === "<" && command[i + 1] === "<")) return null;
    if (quote === '"') { if (c === '"') quote = ""; continue; }
    if (c === "'" || c === '"') quote = c;
    // Comments cannot open a quote or continue a command.
    else if (c === "#" && (i === 0 || /\s/.test(command[i - 1]))) {
      const newline = command.indexOf("\n", i);
      if (newline < 0) break;
      i = newline;
    }
  }
  return !!quote || escaped;
}

const COMMAND_WORDS = new Set((
  "apt apt-get awk brew bun cargo cat cd chmod chown claude code codex cp curl cut " +
  "deno df diff docker docker-compose dotnet du echo export find gh git go gradle " +
  "grep gunzip gzip head helm java kill kubectl launchctl ln ls make mkdir mv mvn " +
  "node npm npx open pip pip3 pkill pnpm printf ps pwd python python3 rg rm rmdir rsync " +
  "rustc rustup scp sed sleep sort source ssh sudo systemctl tail tar tee terraform " +
  "touch unzip uv wc wget which xargs yarn zip"
).split(" "));

/** `VAR=value ` in front of a command. */
const ASSIGNMENTS = /^(?:[A-Za-z_]\w*=(?:"(?:\\.|[^"\\])*"|'[^']*'|[^\s"']*)\s+)+/;

/** Words a sentence has and a command, outside its quotes, almost never does:
 *  "make sure the server is up" starts with a command word too. */
const PROSE_WORDS = /(?:^|\s)(?:the|an|and|or|of|is|are|was|be|to|it|we|you|your|our|my|this|that|then|with|from|how|why|what|can|should|will|please|sure)(?=\s|$)/i;

/** One logical command that reads as a command, not as a sentence, a line of a
 *  tool's output or a line of code that happens to start with a command word. */
function readsAsCommand(command: string): boolean {
  const line = command.trim().replace(ASSIGNMENTS, "");
  const word = line.split(/\s/, 1)[0];
  if (!COMMAND_WORDS.has(word) && !/^\.\.?\/\S/.test(word)) return false;
  // A listing of files (`./src/app.ts`) is output, not a script to start.
  if (line === word && /^\.\.?\/.*\.(?!(?:sh|command|py|ps1|cmd|bat|exe)$)\w+$/.test(word)) return false;
  // `export default App` is JavaScript.
  if (word === "export" && !/^export(?:\s+-\w+)*(?:\s+[A-Za-z_]\w*(?:=.*)?)?$/s.test(line)) return false;
  // `git version 2.39.5`, `cargo 1.80.0`, `npm ERR! code ENOENT`.
  if (/^\S+\s+(?:version\s+)?v?\d+\.\d+\.\d+(?![.\d])/.test(line)) return false;
  if (/^npm\s+(?:ERR!|WARN\b|warn\b|error\b|notice\b)/.test(line)) return false;
  const bare = line.replace(/"(?:\\.|[^"\\])*"|'[^']*'/g, '""').replace(/(^|\s)#.*/g, "$1").trimEnd();
  return !PROSE_WORDS.test(bare)
    // A sentence's end, an assignment with spaces, a call, or code left open.
    && !/[A-Za-z]{2}[.?!:]$/.test(bare)
    && !/\s=\s/.test(bare)
    && !/\w\(/.test(bare)
    && !/(?:^|[^\\])[;{(]$/.test(bare);
}

/** For a fence nobody labelled as shell (`text`, or no label): true only when
 *  every command in it is plainly one. One line of anything else, a heredoc, a
 *  substitution or something left open declines the whole block. */
export function looksLikeShell(text: string): boolean {
  let current = "";
  let last = "";
  for (const line of text.replace(/\r\n/g, "\n").split("\n")) {
    if (!current && /^\s*(?:#|$)/.test(line)) continue;
    current = current ? `${current}\n${line}` : line;
    const open = continuation(current);
    if (open === null) return false;
    if (open) continue;
    if (!readsAsCommand(current)) return false;
    last = current;
    current = "";
  }
  return !current && !!last && !/(?:&&|\|)\s*$/.test(last);
}

/** console is a transcript, not an unlabelled script: require a recognizable
 * prompt, keep its commands and justified PS2 continuations, drop all output.
 * Ambiguous/incomplete transcripts get no Run. bash/sh/zsh/shell stay verbatim. */
export function shellCommand(language: string, text: string): string {
  const source = text.replace(/\r\n/g, "\n").replace(/\n$/, "");
  if (language !== "console") return source;
  const prompt = /^(?:[\w.-]+@[\w.-]+(?::[^\s]*)?\s*)?[$#] /;
  const commands: string[] = [];
  let current = "";
  let continuing = false;
  for (const line of source.split("\n")) {
    if (continuing) {
      if (!line.startsWith("> ")) return "";
      current += "\n" + line.slice(2);
    } else if (prompt.test(line)) {
      current = line.replace(prompt, "");
    } else {
      continue;
    }
    const next = continuation(current);
    if (next === null) return "";
    continuing = next;
    if (!continuing) { commands.push(current); current = ""; }
  }
  return continuing ? "" : commands.join("\n");
}
