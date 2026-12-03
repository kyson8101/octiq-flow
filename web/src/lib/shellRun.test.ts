import { describe, expect, it } from "vitest";
import { isShellFence, looksLikeShell, runnableCommand, shellCommand } from "./shellRun";

const REPRO = [
  "cd /Users/me/projects/app",
  "git push origin development",
  "git checkout main && git pull origin main",
  "git merge development",
  "git push origin main",
  "git checkout development",
].join("\n");

describe("a fence not labelled as shell", () => {
  it("runs a plain script whole, as it was written", () => {
    for (const label of ["", "language-text"])
      expect(runnableCommand(label, `${REPRO}\n`)).toBe(REPRO);
    expect(runnableCommand("language-text", "pwd\r\nls\r\n")).toBe("pwd\nls");
  });
  it("keeps comments, assignments and continued lines inside a script", () => {
    for (const text of [
      "# publish\nVAR=1 git push\n\n./scripts/check.sh --all",
      "git log \\\n  --oneline",
      "git commit -m 'fix the thing\n\nand why it is needed'",
      "git commit -m \"this is the fix\" # to be pushed",
    ]) expect(looksLikeShell(text)).toBe(true);
  });
  it("declines a block when any part of it is not plainly a command", () => {
    for (const text of [
      `${REPRO}\nThen wait for CI.`,
      "make sure the server is running",
      "find out why it fails.",
      "open settings and save",
      "./src/app.ts\n./src/main.ts",
      "export default App",
      "go handle(conn)",
      "$ git status\nOn branch main",
      "git version 2.39.5",
      "npm ERR! code ENOENT",
      '{\n  "name": "app"\n}',
      "node = Node()",
      "cat <<'EOF'\nrm -rf /\nEOF",
      "echo $(date)",
      "echo 'unfinished",
      "git fetch &&",
      "git push \\",
      "# nothing to run",
      "\n\n",
    ]) expect(looksLikeShell(text), text).toBe(false);
  });
  it("is not offered under any other label", () => {
    for (const label of ["language-json", "language-javascript", "language-c++", "language-powershell"])
      expect(runnableCommand(label, "git status")).toBe("");
  });
});

describe("shell code blocks", () => {
  it("offers Run only for the five explicit shell languages", () => {
    for (const lang of ["bash", "sh", "zsh", "shell", "console"]) expect(isShellFence(lang)).toBe(true);
    for (const lang of ["", "text", "javascript", "powershell", "BASH", "bash-script"]) expect(isShellFence(lang)).toBe(false);
  });
  it("preserves a script's indentation, multiline content and prompt-like data", () => {
    const command = "  cat <<'END'\n$ literal\n> literal\nEND\n";
    expect(shellCommand("bash", command)).toBe(command.slice(0, -1));
    expect(shellCommand("bash", "# a script comment\npwd\n")).toBe("# a script comment\npwd");
  });
  it("strips console prompts and leaves output out of the command", () => {
    expect(shellCommand("console", "$ pwd\n/tmp\n$ printf '%s' \\\n> hello\nhello\nuser@host:~/work$ ls\nfile.txt\n# whoami\nroot\n"))
      .toBe("pwd\nprintf '%s' \\\nhello\nls\nwhoami");
    expect(shellCommand("console", "$ printf ok\r\nok\r\n")).toBe("printf ok");
  });
  it("does not promote angle-prefixed output to a command", () => {
    expect(shellCommand("console", "$ printf 'literal\\n'\n> printf output-is-command")).toBe("printf 'literal\\n'");
    expect(shellCommand("console", "$ pwd\n/tmp\n> output\n$ whoami\nroot")).toBe("pwd\nwhoami");
  });
  it("strips bare root, mixed and named prompts while dropping output", () => {
    expect(shellCommand("console", "# pwd\n/tmp")).toBe("pwd");
    expect(shellCommand("console", "# pwd\n/tmp\n$ whoami\nuser\nroot@host:~# id\nuid=0")).toBe("pwd\nwhoami\nid");
  });
  it("keeps real open-quote continuations, including prompt-like literal data", () => {
    expect(shellCommand("console", "$ printf '%s' 'first\n> $ literal\n> # literal\n> last'\noutput")).toBe("printf '%s' 'first\n$ literal\n# literal\nlast'");
    expect(shellCommand("console", '$ printf "%s" "first\n> last"\noutput')).toBe('printf "%s" "first\nlast"');
  });
  it("declines unprompted, incomplete and unsupported transcripts", () => {
    for (const source of ["pwd\n/tmp", "/tmp", "$ echo 'unfinished", "$ echo 'open\nmissing PS2", "$ cat <<'EOF'\n> data\n> EOF", "$ echo $(pwd)", "$ echo `pwd`"]) {
      expect(shellCommand("console", source)).toBe("");
    }
  });
});
