// Smoke stand-in for a TUI that wants the mouse: turns on button reporting in SGR form, prints what the terminal
// sends back (hex, on one line after "got:"), then turns it off and quits. No network, nothing written.
const w = (s) => process.stdout.write(s);
process.stdin.setRawMode(true);
w("\x1b[?1000h\x1b[?1006h");
w("mouse-ready\r\n");
let got = "";
process.stdin.on("data", (d) => {
  got += Buffer.from(d).toString("hex");
  // A press and its release (two reports) or a wheel notch: enough to answer.
  if ((got.match(/4d|6d/g) || []).length >= 2 || got.length > 200) {
    w("\x1b[?1000l\x1b[?1006l");
    w("got:" + got + "\r\n");
    process.exit(0);
  }
});
setTimeout(() => {
  w("\x1b[?1000l\x1b[?1006l");
  w("got:none " + got + "\r\n");
  process.exit(0);
}, 8000);
