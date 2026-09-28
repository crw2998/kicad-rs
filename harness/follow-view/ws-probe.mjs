// Print every frame a `pcbui serve` pushes, one line each — a quick way to see
// what a browser would receive while an agent edits the project.
//
//   node harness/follow-view/ws-probe.mjs [ws://127.0.0.1:8321/ws] [seconds]
const url = process.argv[2] || "ws://127.0.0.1:8321/ws";
const secs = Number(process.argv[3] || 30);
const ws = new WebSocket(url);
ws.binaryType = "arraybuffer";
const t0 = Date.now();
const stamp = () => ((Date.now() - t0) / 1000).toFixed(1).padStart(5);
ws.onmessage = (e) => {
  if (typeof e.data !== "string") {
    console.log(stamp(), "board bytes", e.data.byteLength);
    return;
  }
  const m = JSON.parse(e.data);
  if (m.type === "sch") {
    const pages = m.sheets.map((s) => {
      const c = s.changed ? ` +${s.changed.added.length}/~${s.changed.modified.length}/-${s.changed.removed.length}` : "";
      return `${s.page}:${s.sha.slice(0, 6)}${c}`;
    });
    console.log(stamp(), `sch seq=${m.seq}`, pages.join("  "));
  } else if (m.type === "present") {
    console.log(stamp(), `present seq=${m.seq}`, m.title, m.focus ? `focus=${m.focus}` : "", `by=${m.by}`, m.note ? `note="${m.note}"` : "");
  } else if (m.type === "board") {
    console.log(stamp(), `board seq=${m.seq}`, m.name);
  } else {
    console.log(stamp(), m.type);
  }
};
ws.onerror = () => {
  console.error("ws error (is pcbui serve running?)");
  process.exit(2);
};
setTimeout(() => process.exit(0), secs * 1000);
