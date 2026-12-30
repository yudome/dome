const assert = require("assert"), fs = require("fs"), { JSDOM } = require("jsdom");

function open(name) {
  let now = 0, timers = [], id = 0;
  const dom = new JSDOM(fs.readFileSync(`${__dirname}/${name}.html`, "utf8"), {
    runScripts: "dangerously", pretendToBeVisual: true,
    beforeParse(w) {
      w.Date.now = () => now;
      w.setInterval = (f, ms) => (timers.push({ f, ms, at: now + ms, every: true, id: ++id }), id);
      w.setTimeout = (f, ms) => (timers.push({ f, ms, at: now + ms, every: false, id: ++id }), id);
      w.clearInterval = w.clearTimeout = i => (timers = timers.filter(t => t.id !== i));
    },
  });
  const w = dom.window;
  const advance = ms => {
    const end = now + ms;
    for (;;) {
      const t = timers.filter(t => t.at <= end).sort((a, b) => a.at - b.at)[0];
      if (!t) break;
      now = t.at;
      if (t.every) t.at += t.ms; else timers = timers.filter(x => x !== t);
      t.f();
    }
    now = end;
  };
  const key = k => w.dispatchEvent(new w.KeyboardEvent("keydown", { key: k }));
  const score = () => Object.fromEntries(w.document.title.split(" ").filter(s => s.includes("=")).map(s => s.split("=")).map(([k, v]) => [k, +v]));
  return { w, advance, key, score };
}

{
  const g = open("2048");
  for (let i = 0; i < 300; i++) { g.key(["ArrowLeft", "ArrowDown", "ArrowRight", "ArrowDown"][i % 4]); g.advance(150) }
  const s = g.score();
  assert(s.score > 0 && s.tile >= 16, JSON.stringify(s));
  const before = g.w.document.title;
  g.advance(20000); g.key("ArrowLeft"); g.advance(1000);
  assert.strictEqual(g.score().score, s.score, "no moves after one minute");
  assert.strictEqual(g.score().left, 0);
  console.log("2048", before);
}
{
  const b = open("balloons");
  for (let t = 0; t < 61000; t += 500) {
    const ball = b.w.document.querySelector(".b");
    if (ball && t % 1000 === 0) ball.dispatchEvent(new b.w.MouseEvent("mousedown", { bubbles: true }));
    if (t % 7000 === 0) b.w.document.body.dispatchEvent(new b.w.MouseEvent("mousedown", { bubbles: true }));
    b.advance(500);
  }
  const s = b.score();
  assert(s.popped >= 40 && s.missed >= 8 && s.gone > 0 && s.left === 0, JSON.stringify(s));
  console.log("balloons", b.w.document.title);
}
{
  const t = open("typing");
  for (let i = 0; i < 300; i++) { t.key(i === 10 ? "#" : t.w.document.getElementById("w").textContent[i]); t.advance(150) }
  const mid = t.score();
  assert(mid.wpm > 70 && mid.acc === 100, JSON.stringify(mid));
  t.advance(20000); t.key("a"); t.advance(1000);
  assert.strictEqual(t.score().left, 0);
  console.log("typing", t.w.document.title);
}
console.log("games play ok");
