// Smoke stand-in for a program that asks to hear of focus (xterm 1004): turns it on, prints what the terminal sends
// back (hex, on one line after "got:") once a focus-out and a focus-in came, then turns it off and quits. Nothing
// written, no network.
const w = (s) => process.stdout.write(s);
process.stdin.setRawMode(true);
w("\x1b[?1004h");
w("focus-ready\r\n");
let got = "";
process.stdin.on("data", (d) => {
  got += Buffer.from(d).toString("hex");
  if ((got.includes("1b5b4f") && got.includes("1b5b49")) || got.length > 200) {
    w("\x1b[?1004l");
    w("got:" + got + "\r\n");
    process.exit(0);
  }
});
setTimeout(() => {
  w("\x1b[?1004l");
  w("got:none " + got + "\r\n");
  process.exit(0);
}, 8000);
