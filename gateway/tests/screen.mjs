// Runs the real app/app.js without a browser and says what a person can read on the approval screen.
//
//     node screen.mjs app.js < input.json
//
// The input is { me, waiting, press, answers, later }. `press` lists what happens: ["type", "text"] fills in
// the password, ["click", "words"] presses a button, ["refresh", "2"] shows the requests in `later`, as the page
// does by itself every two seconds, and ["wait", "2"] lets two seconds pass. `answers` are the gate's answers.
// The result is { text, sent, after }. What is folded away in a <details> is not in the texts: nobody reads it
// without a click.

import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const BLOCKS = new Set(['article', 'button', 'dd', 'div', 'dt', 'h1', 'h2', 'h3', 'header', 'label', 'li', 'main', 'p', 'summary', 'time']);

class Node {
  constructor(tag) { this.tag = tag; this.children = []; this.attributes = {}; this.dataset = {}; this.on = {}; this.className = ''; this.value = ''; this.parent = null; }
  append(...all) { for (const one of all) { if (one instanceof Node) { one.remove(); one.parent = this; } this.children.push(one); } }
  replaceChildren(...all) { for (const one of this.children) if (one instanceof Node) one.parent = null; this.children = []; this.append(...all); }
  remove() { if (!this.parent) return; this.parent.children = this.parent.children.filter((one) => one !== this); this.parent = null; }
  before(other) { other.remove(); other.parent = this.parent; this.parent.children.splice(this.parent.children.indexOf(this), 0, other); }
  replaceWith(other) { const at = this.parent.children.indexOf(this); other.parent = this.parent; this.parent.children[at] = other; this.parent = null; }
  setAttribute(key, value) { this.attributes[key] = String(value); }
  addEventListener(kind, run) { this.on[kind] = run; }
  get firstChild() { return this.children[0] ?? null; }
  get textContent() { return this.children.map((one) => (one instanceof Node ? one.textContent : String(one))).join(''); }
  set textContent(text) { this.replaceChildren(...(text === '' ? [] : [String(text)])); }
  *all() { yield this; for (const one of this.children) if (one instanceof Node) yield* one.all(); }
  contains(other) { return [...this.all()].includes(other); }
  querySelector(what) { return [...this.all()].find((one) => one !== this && one.tag === what) ?? null; }
  focus() {}
  scrollIntoView() {}
  /** What a person reads, with every block on lines of its own. */
  read() { const text = this.children.filter((one) => this.tag !== 'details' || one.tag === 'summary').map((one) => (one instanceof Node ? one.read() : String(one))).join(''); return BLOCKS.has(this.tag) ? `\n${text}\n` : text; }
}

const input = JSON.parse(readFileSync(0, 'utf8'));
const page = new Node('div');
page.setAttribute('id', 'app');
const sent = [];
const answers = input.answers ?? [];
let [every, soon, now] = [[], [], 0];
async function fetch(path, options) {
  let [status, body] = [200, {}];
  if (options.method === 'POST') {
    sent.push({ path, body: JSON.parse(options.body) });
    [status, body] = answers.shift() ?? [200, {}];
    if (status === 200) input.waiting = input.waiting.filter((one) => !path.includes(one.id));
    if (status === 200 && path === '/api/ask-again') input.held_back = input.held_back.filter((one) => one.agent !== sent.at(-1).body.agent);
  } else if (path === '/api/me') body = input.me;
  else if (path === '/api/promises') body = { promises: [], waiting: 0 };
  else if (path === '/api/waiting') body = { waiting: input.waiting, held_back: input.held_back };
  return { status, ok: status === 200, json: async () => JSON.parse(JSON.stringify(body)) };
}
const world = {
  document: {
    title: '', getElementById: (id) => [...page.all()].find((one) => one.attributes.id === id) ?? null,
    createElement: (tag) => new Node(tag), createElementNS: (_, tag) => new Node(tag), querySelector: () => null,
  },
  location: { hash: '#/waiting', replace() {} }, fetch, console, Intl, URLSearchParams, queueMicrotask,
  addEventListener() {}, setInterval: (run) => every.push(run), clearInterval() {}, setTimeout: (run, ms) => { soon.push({ run, at: now + ms }); return soon.at(-1); },
  clearTimeout: (one) => { soon = soon.filter((other) => other !== one); }, scrollTo() {}, matchMedia: () => ({ matches: true }),
};
vm.runInNewContext(readFileSync(process.argv[2], 'utf8'), world, { filename: 'app.js' });

const settle = async () => { for (let i = 0; i < 50; i++) await new Promise((done) => setImmediate(done)); };
const read = () => page.read().split('\n').map((line) => line.trim()).filter(Boolean).join('\n');
await settle();
const text = read();
for (const [what, words] of input.press ?? []) {
  if (what === 'refresh') input.waiting = input.later;
  if (what === 'refresh' || what === 'wait') {
    now += what === 'wait' ? Number(words) * 1000 : 0;
    const due = what === 'wait' ? soon.filter((one) => one.at <= now).map((one) => one.run) : every;
    soon = soon.filter((one) => one.at > now);
    due.forEach((run) => run());
    await settle();
    continue;
  }
  const one = [...page.all()].find((node) => (what === 'type' ? node.attributes.type === 'password' : node.tag === 'button' && node.textContent === words));
  if (!one) throw new Error(`there is nothing to ${what}: ${words}`);
  if (one.disabled) continue; // a browser does nothing then
  if (what === 'type') one.value = words; else await one.on.click();
  await settle();
}
process.stdout.write(JSON.stringify({ text, sent, after: read() }));
