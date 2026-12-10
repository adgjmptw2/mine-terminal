// Text rules for what goes into the shell from outside the keyboard. No DOM here (node tests).

/**
 * Clipboard text as it may be pasted: no escape sequences at all. Removing only "ESC[201~" can be undone by
 * nesting ("ESC[20ESC[201~1~"), and 8-bit CSI (U+009B) is another way in.
 */
export function sanitizePaste(text) {
  return String(text).replace(/[\x1b\x9b]/g, "");
}

/** True if pasting `text` would make the shell run something (any line break, a trailing one included). */
export function runsOnPaste(text) {
  return /[\r\n]/.test(text);
}

/**
 * A dropped file path, quoted for PowerShell when needed. In PowerShell the typographic single quotes
 * (‘ ’ ‚ ‛) end a single-quoted string too, so every kind is doubled.
 */
export function quotePath(p) {
  return /[\s'"`$&(){};,@#‘’‚‛“”]/.test(p) ? `'${p.replace(/['‘’‚‛]/g, "$&$&")}'` : p;
}
