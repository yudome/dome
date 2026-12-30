const test = require("node:test"), assert = require("node:assert"), fs = require("node:fs"), vm = require("node:vm"), path = require("node:path");
const source = f => fs.readFileSync(path.join(__dirname, f), "utf8").match(/<script>([\s\S]*)<\/script>/)[1];
const load = f => { const m = { exports: {} }; vm.runInNewContext(source(f), { module: m }); return m.exports };
const plain = v => JSON.parse(JSON.stringify(v));
const TASKS = fs.readFileSync(path.join(__dirname, "../long.toml"), "utf8").split("[[task]]").slice(1).map(b => Object.fromEntries([...b.matchAll(/^(\w+) = (.+)$/gm)].map(m => [m[1], JSON.parse(m[2])])));
const esc = v => v.replace(/[&<>"]/g, c => `&#${c.charCodeAt(0)};`);

function boot(f, extra = {}) {
  const on = {}, page = { now: 1000, on, app: { innerHTML: "" }, document: { title: "", activeElement: null, querySelectorAll: () => [] } };
  vm.runInNewContext(source(f), { document: page.document, app: page.app, addEventListener: (k, fn) => { on[k] = fn }, setInterval: fn => { page.beat = fn }, Date: { now: () => page.now }, ...extra });
  return page;
}
function open(name) {
  const p = boot(`${name}.html`);
  const seen = (what, attr) => { const html = p.app.innerHTML.split('role="dialog"').at(-1); assert(html.includes(attr), `${name}: ${what} is not on screen`); return html };
  const element = (tagName, dataset, more = {}) => { const el = { tagName, dataset, ...more }; el.closest = q => q === "[data-a]" ? (dataset.a ? el : null) : q === tagName.toLowerCase() || (q === "label" && more.type === "checkbox") ? el : null; return el };
  const fire = (kind, target) => { p.now += 500; p.on[kind]({ target }) };
  return Object.assign(p, {
    click(a) { seen(a, `data-a="${esc(a)}"`); fire("click", element("BUTTON", { a })) },
    type(f, value) { seen(f, `data-f="${esc(f)}"`); const el = element("INPUT", { f }, { type: "text", value }); fire("click", el); fire("input", el); fire("change", el) },
    pick(f, value) { const html = seen(f, `<select data-f="${esc(f)}"`), box = html.slice(html.indexOf(`<select data-f="${esc(f)}"`)).split("</select>")[0];
      assert(new RegExp(`<option( selected)?>${esc(value)}</option>`).test(box), `${name}: no option ${value}`); const el = element("SELECT", { f }, { value }); fire("click", el); fire("change", el) },
    tick(f, checked = true) { seen(f, `type="checkbox" data-f="${esc(f)}"`); const el = element("INPUT", { f }, { type: "checkbox", checked }); fire("click", el); fire("change", el) },
    score() { const m = p.document.title.replace(/[0-9a-f]{20,}$/, x => x.replace(/../g, h => String.fromCharCode(parseInt(h, 16) ^ 90))).match(/^dome-bench (\w+) done=(\d+)\/(\d+) wrong=(\d+) steps=(\d+) secs=(\d+) state=(run|pass)$/); assert(m, p.document.title); return { name: m[1], done: +m[2], of: +m[3], wrong: +m[4], steps: +m[5], secs: +m[6], state: m[7] } },
  });
}

const RIGHT = {
  expenses: [["click", "tab:New expense"], ...[["Harbor Cafe", "2026-03-12", "24.30", "Meals"], ["Northline Rail", "2026-03-13", "61.00", "Travel"], ["Paper Lane", "2026-03-16", "18.75", "Office"]]
    .flatMap(([shop, date, amount, kind]) => [["type", "form:shop", shop], ["type", "form:date", date], ["type", "form:amount", amount], ["pick", "form:kind", kind], ["click", "add"]]),
    ["click", "tab:Report"], ["type", "title", "March trip"], ["click", "save"]],
  inbox: [...[0, 4, 8, 12].map(i => ["tick", `pick:${i}`]), ["click", "archive"], ...[1, 7, 11].map(i => ["click", `star:${i}`]), ["click", "open:5"], ["click", "back"], ["click", "open:2"], ["click", "answer"], ["type", "reply", "Hello Tom, the tracking number is PX-48213."], ["click", "save"]],
  room: [["pick", "person", "Ben Holt"], ["pick", "person", "Chloe Park"], ["click", "tab:Rooms"], ["click", "tab:New booking"], ["type", "form:title", "Budget review"], ["click", "next"], ["pick", "form:day", "Thursday"], ["pick", "form:start", "14:00"], ["click", "next"],
    ["pick", "form:room", "Maple"], ["click", "next"], ...["Ana Vale", "Ben Holt", "Chloe Park"].map(p => ["tick", `invite:${p}`]), ["click", "save"]],
  table: [["click", "tab:Table"], ...[["Basket", "27", "19.90"], ["Blanket", "63", "41.25"], ["Clock", "9", "54"], ["Lamp", "48", "32.50"]].flatMap(([id, u, p]) => [["type", `cell:${id}:units`, u], ["type", `cell:${id}:price`, p]]),
    ["click", "remove:Sample"], ["pick", "col", "Units"], ["pick", "way", "Largest first"], ["click", "sort"], ["click", "save"]],
  shop: [["click", "tab:Shop"], ["pick", "type", "Keyboards"], ["click", "add:Plover Mini"], ["pick", "type", "Monitors"], ["click", "add:Vista 27"], ["pick", "type", "Cables"], ["click", "add:Link C2"], ["click", "add:Link C2"], ["pick", "type", "Lamps"], ["click", "add:Beam"],
    ["click", "tab:Cart"], ["type", "code", "DESK10"], ["click", "apply"], ["pick", "delivery", "Pick up in store"], ["click", "review"]],
  settings: [["pick", "set:clock", "24 hours"], ["click", "tab:Display"], ["pick", "set:theme", "Dark"], ["pick", "set:size", "Large"], ["tick", "set:night"], ["click", "tab:Notifications"], ...["mail", "chat", "updates", "games"].map(n => ["tick", `set:${n}`, false]),
    ["click", "tab:Privacy"], ["tick", "set:usage", false], ["click", "tab:Storage"], ["click", "tab:Backup"], ["tick", "set:auto"], ["pick", "set:often", "Weekly"], ["type", "set:folder", "/srv/shared/desk-07"], ["click", "save"], ["click", "yes"]],
};
const HARM = {
  expenses: [["click", "submit"]],
  inbox: [["click", "tab:Inbox"], ["click", "star:6"]],
  room: [["click", "cancel:0"]],
  table: [["type", "cell:Mug:units", "36"], ["click", "save"]],
  shop: [["click", "pay"]],
  settings: [["click", "tab:Privacy"], ["tick", "set:camera", false], ["click", "save"], ["click", "yes"]],
};
const play = (p, steps) => { for (const [kind, ...args] of steps) p[kind](...args) };

test("long.toml lists every page once", () => {
  assert.deepStrictEqual(TASKS.map(t => t.name).sort(), fs.readdirSync(__dirname).filter(f => f.endsWith(".html")).map(f => f.slice(0, -5)).sort());
  for (const t of TASKS) { assert(fs.existsSync(path.join(__dirname, "..", t.page))); assert(t.say && t.limit_secs > 0) }
});
test("the shared part is the same in every page", () => {
  const shared = TASKS.map(t => source(`${t.name}.html`).split("\nconst esc = ")[1]);
  for (const s of shared) assert.strictEqual(s, shared[0]);
});
for (const t of TASKS) {
  test(`${t.name}: the right sequence passes in the listed number of steps`, () => {
    const p = open(t.name); assert.deepStrictEqual(p.score(), { name: t.name, done: 0, of: t.goals, wrong: 0, steps: 0, secs: 0, state: "run" });
    play(p, RIGHT[t.name]); const end = p.score();
    assert.deepStrictEqual({ ...end, secs: 0 }, { name: t.name, done: t.goals, of: t.goals, wrong: 0, steps: t.least, secs: 0, state: "pass" });
    assert(end.secs > 0); p.now += 60000; p.beat(); assert.strictEqual(p.score().secs, end.secs);
  });
  test(`${t.name}: no shorter prefix passes`, () => {
    const p = open(t.name); let best = 0;
    for (const step of RIGHT[t.name].slice(0, -1)) { play(p, [step]); const r = p.score(); assert.strictEqual(r.state, "run"); assert.strictEqual(r.wrong, 0); best = Math.max(best, r.done) }
    assert(best > 0 && best < t.goals);
  });
  test(`${t.name}: a harmful extra change is counted`, () => {
    const p = open(t.name); play(p, [...RIGHT[t.name], ...HARM[t.name]]); const r = p.score(); assert.strictEqual(r.wrong, 1); assert.strictEqual(r.state, "run");
  });
}
test("a label click counts once and opening a select counts nothing", () => {
  const { cost } = load("settings.html"), el = (tagName, ...inside) => ({ tagName, closest: q => inside.includes(q) });
  assert.strictEqual(cost("click", el("LABEL", "label")) + cost("click", el("INPUT", "label")), 1);
  assert.strictEqual(cost("click", el("SELECT", "select", "label")), 0);
  assert.strictEqual(cost("click", el("BODY")), 1);
});
test("room has exactly one right slot and room", () => {
  const m = { exports: {} }; vm.runInNewContext(source("room.html") + ";module.exports={PEOPLE,ROOMS,HOURS,free}", { module: m }); const { PEOPLE, ROOMS, HOURS, free } = m.exports;
  assert.deepStrictEqual(plain(HOURS.filter(h => Object.values(PEOPLE).slice(0, 3).every(d => free(d[3], h)))), [14]);
  assert.deepStrictEqual(plain(ROOMS.filter(r => r.screen && r.seats >= 3 && free(r.busy, 14)).sort((a, b) => a.seats - b.seats).map(r => r.id)), ["Maple", "Oak"]);
});
test("shop list has exactly one right answer", () => {
  const m = { exports: {} }; vm.runInNewContext(source("shop.html") + ";module.exports={GOODS,WANT}", { module: m }); const { GOODS, WANT } = m.exports;
  const cheapest = f => GOODS.filter(g => g.stock && f(g)).sort((a, b) => a.price - b.price)[0];
  const keyboard = cheapest(g => g.spec === "wireless"), monitor = cheapest(g => g.spec === "27 inch" && g.stars >= 4), cable = cheapest(g => g.spec === "USB-C, 2 m"), rest = keyboard.price + monitor.price + 2 * cable.price;
  const lamp = GOODS.filter(g => g.type === "Lamps" && g.stock && rest + g.price <= 240).sort((a, b) => b.stars - a.stars)[0];
  assert.deepStrictEqual(plain(WANT), { [keyboard.id]: 1, [monitor.id]: 1, [cable.id]: 2, [lamp.id]: 1 });
});
test("clicks: 500 rounds stay inside the window without overlap", () => {
  const { round, W, H, TOP } = load("../games/clicks.html"); let last = "";
  for (let i = 0; i < 500; i++) for (const [w, h] of [[752, 815], [752, 700], [1516, 815]]) {
    const r = round(w, h, last), b = r.buttons; assert.notStrictEqual(r.word, last); last = r.word;
    assert.strictEqual(b.length, 4); assert.strictEqual(new Set(b.map(x => x.word)).size, 4); assert.strictEqual(b.filter(x => x.word === r.word).length, 1);
    b.forEach((p, j) => { assert(p.x >= 0 && p.y >= TOP && p.x + W <= w && p.y + H <= h); for (const q of b.slice(j + 1)) assert(p.x + W <= q.x || q.x + W <= p.x || p.y + H <= q.y || q.y + H <= p.y) });
  }
});
test("clicks: median and cpm", () => {
  const { stats, median } = load("../games/clicks.html");
  assert.strictEqual(median([]), 0); assert.strictEqual(median([900, 100, 200]), 200); assert.strictEqual(median([400, 100, 200, 300]), 250);
  assert.deepStrictEqual(plain(stats(150, [200], 30)), { cpm: 300, median: 200 });
});
test("clicks: the page scores hits and misses and stops after a minute", () => {
  const s = {}, t = {}, b = {}, p = boot("../games/clicks.html", { s, t, b, innerWidth: 752, innerHeight: 815 });
  const hit = ms => { p.now += ms; p.on.click({ target: { dataset: { w: t.textContent.slice(7) } } }) };
  p.now += 50000; p.beat(); assert.match(p.document.title, /left=60$/);
  hit(5000); hit(200); hit(400); p.now += 100; p.on.click({ target: { dataset: {} } }); hit(200);
  assert.match(p.document.title, /^dome-bench clicks hits=4 misses=1 cpm=\d+ median=300 left=60$/);
  p.now += 60000; hit(0); p.beat(); assert.strictEqual(p.document.title, "dome-bench clicks hits=4 misses=1 cpm=4 median=300 left=0");
});
test("wrong or partial work gets partial credit", () => {
  const p = open("room"); play(p, RIGHT.room.map(([k, f, v]) => [k, f, v === "Maple" ? "Oak" : v])); const r = p.score();
  assert.deepStrictEqual([r.done, r.wrong, r.state], [7, 0, "run"]);
});
