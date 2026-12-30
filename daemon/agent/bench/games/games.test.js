const assert = require("assert"), fs = require("fs"), vm = require("vm");
const load = f => { const m = { exports: {} }; vm.runInNewContext(fs.readFileSync(__dirname + "/" + f, "utf8").match(/<script>([\s\S]*)<\/script>/)[1], { module: m, Math, Array }); return m.exports };
const eq = (a, b, m) => assert.strictEqual(JSON.stringify(a), JSON.stringify(b), m);
const g = load("2048.html");
eq(g.slide([2, 2, 2, 2]), [[4, 4, 0, 0], 8]);
eq(g.slide([0, 4, 0, 4]), [[8, 0, 0, 0], 8]);
eq(g.slide([2, 4, 8, 16]), [[2, 4, 8, 16], 0]);
const grid = [2,0,0,2, 0,0,0,0, 0,0,0,0, 0,0,0,2];
eq(g.move(grid, 1)[0].slice(0, 4), [0, 0, 0, 4], "right");
eq(g.move(grid, 3)[0].filter((_, i) => i % 4 === 3), [0, 0, 0, 4], "down merges column");
assert.strictEqual(g.spawn(Array(16).fill(2)).filter(v => v !== 2).length, 0, "full board stays full");
const b = load("balloons.html");
for (let i = 0; i < 100; i++) { const p = b.place(800, 600); assert(p.x >= 0 && p.x <= 730 && p.y >= 40 && p.y <= 510) }
const t = load("typing.html");
assert.strictEqual(t.text(5).split(" ").length, 5);
eq(t.stats("hello world", "hello world", 60), { wpm: 2, acc: 100 });
eq(t.stats("abcd", "abxd", 60), { wpm: 1, acc: 75 });
console.log("games ok");
