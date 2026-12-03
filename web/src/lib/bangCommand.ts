/** A message that starts with `!` is a shell command: the agent is told to run
 *  it verbatim (`BANG_COMMAND_PROMPT`, `agent_provider.rs`) and the page draws
 *  it as one. The message itself is sent and stored as typed.
 *
 *  `!!`, `!=` and `![` (a markdown image) are somebody writing, not a command. */
const OPENS = /^!(?![!=[])/;

/** The draft is on its way to being a command, its words typed yet or not. */
export function opensCommand(text: string): boolean {
  return OPENS.test(text.trimStart());
}

/** The command of a `!` message, without the `!` and one space after it, or
 *  `null` for any other message. The command starts on the `!`'s own line. */
export function bangCommand(text: string): string | null {
  const start = text.trimStart();
  if (!OPENS.test(start)) return null;
  const command = start.slice(1).replace(/^ /, "").replace(/\r\n/g, "\n").trimEnd();
  return command.split("\n", 1)[0].trim() ? command : null;
}
