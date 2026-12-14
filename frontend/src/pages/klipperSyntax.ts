// Klipper config highlighting, one line at a time. Tokens always join back to
// the input line, so the painted layer stays aligned with the textarea.

export type TokenKind =
  | "plain"
  | "comment"
  | "autosave"
  | "section"
  | "name"
  | "key"
  | "value"
  | "pin"
  | "command"
  | "jinja"
  | "string";

export interface Token {
  kind: TokenKind;
  text: string;
}

/** Files the editor highlights: `printer.cfg`, includes, `moonraker.conf`. */
export const isConfigName = (name: string) => /\.(cfg|conf)$/i.test(name);

const PIN = String.raw`(?:(?<![\w.])(?:[\^~!]+)?(?:[a-z_]\w*:)?(?:P[A-K]\d{1,2}|gpio\d{1,2}|ar\d{1,2}|analog\d{1,2})(?!\w))`;
const NUMBER = String.raw`(?<![\w.])-?(?:\d+(?:\.\d*)?|\.\d+)(?![\w.])`;
const VALUE_RE = new RegExp(`(\\{%.*?%\\}|\\{#.*?#\\}|\\{[^{}]*\\})|("[^"]*"|'[^']*')|(${PIN})|(${NUMBER}|\\b(?:[Tt]rue|[Ff]alse)\\b)`, "g");

/** The rest of a line after its key: jinja, strings, pins, numbers. */
function values(text: string, out: Token[]) {
  let at = 0;
  for (const m of text.matchAll(VALUE_RE)) {
    if (m.index > at) out.push({ kind: "plain", text: text.slice(at, m.index) });
    const kind: TokenKind = m[1] ? "jinja" : m[2] ? "string" : m[3] ? "pin" : "value";
    out.push({ kind, text: m[0] });
    at = m.index + m[0].length;
  }
  if (at < text.length) out.push({ kind: "plain", text: text.slice(at) });
}

/** Klipper drops everything after `#`, and after a `;` that follows a space. */
function commentStart(line: string): number {
  const m = /#|(?<=^|\s);/.exec(line);
  // `{# … #}` is a jinja comment inside a gcode block, not a config comment.
  if (m && m[0] === "#" && line[m.index - 1] === "{") return -1;
  return m ? m.index : -1;
}

export function tokenize(line: string): Token[] {
  if (line.startsWith("#*#")) return [{ kind: "autosave", text: line }];
  const out: Token[] = [];
  const cut = commentStart(line);
  const code = cut < 0 ? line : line.slice(0, cut);

  const section = /^(\[)([^\s\]]+)([^\]]*)(\])(.*)$/.exec(code);
  if (section) {
    const [, open, type, name, close, rest] = section;
    out.push({ kind: "section", text: open + type });
    if (name) out.push({ kind: "name", text: name });
    out.push({ kind: "section", text: close });
    if (rest) out.push({ kind: "plain", text: rest });
  } else {
    const key = /^([A-Za-z_][\w.-]*)(\s*[:=])(.*)$/.exec(code);
    // An indented line is a continuation: a G-code command or macro call.
    const command = /^(\s+)([GMT]\d+(?:\.\d+)?|[A-Z_][A-Z0-9_]+)(?![\w])(.*)$/.exec(code);
    if (key) {
      out.push({ kind: "key", text: key[1] }, { kind: "plain", text: key[2] });
      values(key[3], out);
    } else if (command) {
      out.push({ kind: "plain", text: command[1] }, { kind: "command", text: command[2] });
      values(command[3], out);
    } else if (code) {
      values(code, out);
    }
  }
  if (cut >= 0) out.push({ kind: "comment", text: line.slice(cut) });
  return out;
}
