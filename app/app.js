'use strict';
// The staff screens. Everything from agents, emails and tools is put on the page as text, never as HTML.

const app = document.getElementById('app');
let me = null;
let waitingCount = 0;
let visit = 0; // changes with every screen, so a slow answer cannot draw over a newer one

// ---------- Building the page ----------

function h(name, props, ...children) {
  const [tag, ...classes] = name.split('.');
  const el = document.createElement(tag);
  if (classes.length) el.className = classes.join(' ');
  for (const [key, value] of Object.entries(props ?? {})) {
    if (key.startsWith('on')) el.addEventListener(key.slice(2), value);
    else if (value === true) el.setAttribute(key, '');
    else if (value !== false && value != null) el.setAttribute(key, value);
  }
  el.append(...children.flat(Infinity).filter((c) => c != null && c !== false));
  return el;
}

const SHAPES = {
  allow: 'M3 8.5l3.2 3.2L13 5',
  ask: 'M8 4v4.5l2.8 1.8M8 1.5a6.5 6.5 0 100 13 6.5 6.5 0 000-13z',
  block: 'M4 4l8 8M12 4l-8 8',
};
function svg(name, box, paths) {
  const make = (tag, props) => { const el = document.createElementNS('http://www.w3.org/2000/svg', tag); for (const [k, v] of Object.entries(props)) el.setAttribute(k, v); return el; };
  const el = make('svg', { viewBox: box, 'aria-hidden': 'true', class: name });
  el.append(...paths.map((props) => make('path', props)));
  return el;
}
const icon = (kind) => svg('', '0 0 16 16', [{ d: SHAPES[kind], fill: 'none', stroke: 'currentColor', 'stroke-width': 2.4, 'stroke-linecap': 'round', 'stroke-linejoin': 'round' }]);
const tag = (kind, words) => h(`span.tag.${kind}`, null, icon(kind), words);

// The gate is a tally of five: a stroke for each promise. Every stroke has two halves, so it can open where the line runs.
const STROKES = { P1: [88, 14, 90, 92, 126], P2: [119, 10, 117, 116, 128], P3: [144, 13, 146, 147, 125], P4: [175, 11, 173, 172, 128], P5: [202, 36, 132, 62, 104] };
const LINE = 70; // the height of the line
const EDGE = 132; // where inside ends and outside begins
function tally(name, states = {}, stop = 0) {
  const strokes = Object.entries(STROKES).flatMap(([key, [x1, y1, middle, x2, y2]], i) => [[x1, y1, 'up'], [x2, y2, 'down']].map(([x, y, half]) =>
    ({ d: `M${middle} ${LINE}L${x} ${y}`, class: `n${i + 1} ${half} ${states[key] ?? ''} ${x > EDGE ? 'far' : ''}` })));
  const way = [stop > 0 && { d: `M0 ${LINE}H${Math.min(stop, EDGE)}`, class: 'way' }, stop > EDGE && { d: `M${EDGE} ${LINE}H${stop}`, class: 'way far' }].filter(Boolean);
  return svg(`tally ${name}`, stop > 0 ? '0 0 240 140' : '52 0 160 140', [...way, ...strokes]);
}
// How the gate stands when an action has arrived: the strokes before the one that holds it have opened.
function gate(verdict, promise) {
  if (!verdict) return tally('astride', {}, 86);
  if (verdict === 'allow') return tally('astride', Object.fromEntries(Object.keys(STROKES).map((key) => [key, 'open'])), 240);
  const before = { P2: ['P1'], P3: ['P1', 'P2'], P4: ['P1', 'P2', 'P3'], P5: ['P1', 'P2'] }[promise] ?? [];
  const holds = promise && { [promise]: verdict === 'ask' ? 'wait' : 'lit' };
  return tally('astride', { ...Object.fromEntries(before.map((key) => [key, 'open'])), ...holds }, { P2: 113, P3: 142, P4: 169, P5: 126 }[promise] ?? 86);
}
const brandGate = () => tally('astride', { P5: 'brandmark' }, 1);
// The mark at the top is the same gate, as it stands now. It stays pale until the gate has told us.
const STROKE_OF = { holding: '', not_covered: 'gap', broken: 'broken' };
let standing = null;
const statesOf = (all) => Object.fromEntries(all.map((p) => [p.promise, STROKE_OF[p.status] || (p.promise === 'P5' ? 'brandmark' : '')]));
const mark = () => tally('mark', standing ? statesOf(standing) : Object.fromEntries(Object.keys(STROKES).map((key) => [key, 'pale'])));
function stands(all) {
  standing = all;
  document.querySelector('.top .mark')?.replaceWith(mark());
}

// Every screen has two sides: what is inside the company, and what is outside.
const split = (name, inside, outside) => h(`div.split${name}`, null, h('div.in', null, inside), h('div.out', null, outside));

// Characters that are invisible, or that change the direction of the text around them.
const HIDDEN = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b-\u200f\u2028-\u202e\u2060-\u206f\u3164\ufe00-\ufe0f\ufeff\uffa0\u2800\ufff0-\ufffb\u{1bca0}-\u{1bca3}\u{1d173}-\u{1d17a}\u{e0000}-\u{e0fff}]/u;
// With `strict`, a new line shows too: it could make one value look like two, or hide the rest of it.
function show(value, strict) {
  const text = (typeof value === 'string' ? value : JSON.stringify(value)) ?? '';
  // A long gap could push the rest of a message out of sight, so it is named and closed.
  if (!strict) {
    const parts = text.split(/((?:[^\S\n]*\n){4,}\s*|\s{30,})/);
    if (parts.length > 1) return parts.flatMap((part, i) => (i % 2 ? ['\n', h('span.odd', null, `A gap of ${part.length.toLocaleString()} empty characters. The text goes on.`), '\n'] : show(part)));
  }
  return [...text].map((c) => (HIDDEN.test(c) || (strict && /[\t\n\r]/.test(c)) ? h('span.odd', { title: 'A hidden character' }, `U+${c.codePointAt(0).toString(16).toUpperCase().padStart(4, '0')}`) : c))
    .reduce((all, c) => { typeof c === 'string' && typeof all.at(-1) === 'string' ? all.push(all.pop() + c) : all.push(c); return all; }, []);
}

// ---------- Words ----------

const agentName = (name) => (name ? name.replaceAll('_', ' ').replace(/^./, (c) => c.toUpperCase()) : 'Someone');
const plural = (n, one, many) => `${n.toLocaleString()} ${n === 1 ? one : many}`;

function money(units) {
  const locale = me.currency === 'INR' ? 'en-IN' : undefined;
  const whole = units / 10 ** me.decimals;
  return new Intl.NumberFormat(locale, { style: 'currency', currency: me.currency, minimumFractionDigits: units % 10 ** me.decimals ? me.decimals : 0, maximumFractionDigits: me.decimals }).format(whole);
}
const when = (at) => new Date(at).toLocaleString(undefined, { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });

const VERBS = { read: 'read with', pay: 'pay with', refund: 'refund with', payee_change: 'change a supplier with', send_out: 'send with', delete: 'delete with', handoff: 'hand work over with', memory_write: 'save a note with' };
const DONE = { read: 'read with', pay: 'paid with', refund: 'refunded with', payee_change: 'changed a supplier with', send_out: 'sent with', delete: 'deleted with', handoff: 'handed work over with', memory_write: 'saved a note with' };
// The gate's own tools, in words that need no explanation.
const OWN = {
  'kept.remember': ['saved a shared note', 'save a shared note'], 'kept.recall': ['read the shared notes', 'read the shared notes'],
  'kept.hand_over': ['handed work to a colleague', 'hand work to a colleague'], 'kept.inbox': ['picked up work from a colleague', 'pick up work from a colleague'],
};
const did = (l) => OWN[l.tool]?.[0] ?? `${DONE[l.action] ?? 'used'} ${l.tool}`;
const wanted = (l) => `wanted to ${OWN[l.tool]?.[1] ?? `${VERBS[l.action] ?? 'use'} ${l.tool}`}`;
const WRITERS = { staff: 'Written by our staff', system: 'Written by a company system', customer: 'Written by a customer', outside: 'Written by an outsider', unknown: 'Nobody knows who wrote it' };
const CHECKS = { identity: 'Who is asking?', permission: 'Is it allowed?', origin: 'Who chose it?', earlier_actions: 'What came before?' };
const MODES = { enforce: 'On', watch: 'Only watching' };
const PROBLEMS = {
  'not sent': 'It never reached the tool, so nothing happened.', refused: 'The tool said that it did not do this.',
  unknown: 'Nobody knows whether the tool did this. Check with the people who run it.',
  'too large': 'The answer was too large to check, so the agent did not get it.',
};
const VERDICTS = { allow: 'Allowed', ask: 'Waits for a person', block: 'Blocked' };
const NAMES = { account: 'Account', amount: 'Amount', reference: 'Reference', order: 'Order', card: 'Card', to: 'To', cc: 'Copy to', subject: 'Subject', body: 'Message', files: 'Files', items: 'Items', name: 'Name' };
const THINGS = { to: 'address', cc: 'copy address', files: 'file names', items: 'items' };
const fieldName = (key) => NAMES[key] ?? key.replaceAll('_', ' ').replace(/^./, (c) => c.toUpperCase());

function headline(agent, action, facts, tool) {
  const who = agentName(agent);
  if (facts?.amount && (action === 'pay' || action === 'refund')) return `${who} wants to ${action} ${money(facts.amount)}`;
  if (action === 'delete') return `${who} wants to delete something`;
  if (action === 'send_out') return `${who} wants to send something out`;
  if (action === 'payee_change') return `${who} wants to change where a supplier is paid`;
  return `${who} wants to use ${tool}`;
}

// ---------- Talking to the gate ----------

async function ask(path, body) {
  const reply = await fetch(`/api/${path}`, body === undefined ? {} : { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });
  const answer = await reply.json().catch(() => ({ error: 'The gate gave no answer.' }));
  if (reply.status === 401 && path !== 'login') { me = null; login('Please sign in again.'); throw new Error('signed out'); }
  if (!reply.ok) throw new Error(answer.error ?? 'The gate gave no answer.');
  return answer;
}

// ---------- The frame ----------

const SCREENS = {
  stories: ['Stories', stories],
  promises: ['Promises', promises],
  waiting: ['Waiting', waiting],
  activity: ['Activity', activity],
  try: ['Try a change', tryOut],
};

function frame() {
  const names = Object.entries(SCREENS).filter(([key]) => key !== 'stories' || me.demo);
  const current = location.hash.slice(2).split('/')[0];
  return h('div.frame', null,
    h('header.top.split', null,
      h('div.in', null,
        h('a.brand', { href: '#/promises' }, mark(), h('span', null, h('b', null, 'Kept'), h('small', null, me.company))),
        h('nav', { 'aria-label': 'Screens' }, names.map(([key, [name]]) =>
          h('a', { href: `#/${key}`, 'aria-current': key === current ? 'page' : null }, name,
            key === 'waiting' && h('span.count', { id: 'count', hidden: waitingCount === 0 }, String(waitingCount)))))),
      h('div.out', null, me.demo ? h('p', null, 'A pretend company. Every name, account and card is invented.') : [h('p', null, `Signed in as ${me.name}`),
        h('button', { onclick: async () => { await ask('logout', {}); me = null; login(); } }, 'Sign out')])),
    h('main', { id: 'main', tabindex: -1 }));
}

async function route() {
  if (!me) return;
  const [key, part] = location.hash.slice(2).split('/');
  if (!SCREENS[key] || (key === 'stories' && !me.demo)) { location.replace(me.demo ? '#/stories' : '#/promises'); return; }
  const mine = ++visit;
  app.replaceChildren(frame());
  const main = document.getElementById('main');
  document.title = `${SCREENS[key][0]} · Kept`;
  try {
    const page = await SCREENS[key][1](part, () => mine === visit);
    if (mine !== visit) return;
    main.replaceChildren(page);
    const title = main.querySelector('h1');
    title?.setAttribute('tabindex', '-1');
    title?.focus({ preventScroll: true });
    scrollTo(0, 0);
  } catch (error) {
    if (mine === visit && me) main.replaceChildren(split('', [h('h1', null, 'This did not work'), h('p.error', { role: 'alert' }, error.message)]));
  }
}

function countWaiting(n) {
  waitingCount = n;
  const badge = document.getElementById('count');
  if (badge) { badge.textContent = String(n); badge.hidden = n === 0; }
}

function login(message) {
  visit++;
  const problem = h('p.error', { role: 'alert' }, message ?? '');
  const name = h('input', { id: 'name', autocomplete: 'username', required: true });
  const password = h('input', { id: 'password', type: 'password', autocomplete: 'current-password', required: true });
  const button = h('button.main', { type: 'submit' }, 'Sign in');
  const form = h('form', {
    onsubmit: async (event) => {
      event.preventDefault();
      button.disabled = true;
      try { await ask('login', { name: name.value, password: password.value }); await start(); }
      catch (error) { problem.textContent = error.message; button.disabled = false; password.value = ''; password.focus(); }
    },
  }, h('h1', null, 'Kept'), h('p.lead', null, 'For staff only'), h('label', { for: 'name' }, 'Name', name), h('label', { for: 'password' }, 'Password', password), problem, button);
  document.title = 'Sign in · Kept';
  app.replaceChildren(h('main.login.split', { id: 'main' }, h('div.in', null, form, brandGate()), h('div.out')));
  name.focus();
}

// ---------- Promises ----------

const STATUS = { broken: ['block', 'Broken'], not_covered: ['ask', 'Not covered'], holding: ['allow', 'Holding'] };

async function promises() {
  const all = await ask('promises');
  countWaiting(all.waiting);
  stands(all.promises);
  const holding = all.promises.filter((p) => p.status === 'holding').length;
  const alone = (key) => tally('', Object.fromEntries(Object.keys(STROKES).map((other) => [other, other === key ? STROKE_OF[all.promises.find((p) => p.promise === key).status] : 'pale'])));
  return split('.promises', [
    h('div', null,
      h('h1', null, holding === all.promises.length ? 'All five promises hold' : `${holding} of ${all.promises.length} promises hold`),
      h('p.lead', null, 'The last 30 days. A promise holds only when every route the gate knows of goes through it.')),
    h('div', null, all.promises.map((p) => h('section.promise', null, alone(p.promise),
      h('h2', null, p.title),
      h('div.facts', null, tag(...STATUS[p.status]), h('span', null, h('b', null, String(p.blocked)), ' blocked'), h('span', null, h('b', null, String(p.asked)), ' waited')),
      p.why.length > 0 && h('ul', null, p.why.map((w) => h('li', null, show(w))))))),
  ], [
    tally('', statesOf(all.promises)),
    h('div.stack', null,
      h('p.lead', null, holding === all.promises.length ? 'Five strokes make the gate, one for each promise.' : 'Five strokes make the gate, one for each promise. Where a promise does not hold, the gate has a gap.'),
      all.log_problem ? h('p.error', null, `The records were changed: ${all.log_problem}.`) : h('p', null, `The log has ${plural(all.log_lines, 'line', 'lines')}, and none was changed.`),
      h('p.soft', null, 'Kept limits the damage an attack can do. It does not make an agent safe against every attack.')),
  ]);
}

// ---------- The route of a value ----------

const writer = (label) => h(`span.writer.by-${label}`, null, WRITERS[label]);
// Who wrote a value first, as the gate saw it.
const firstWriter = (seen) => seen?.find((s) => s.how === 'returned')?.label ?? 'unknown';

function step(seen) {
  const who = agentName(seen.agent);
  const own = { 'kept.remember': `${who} saved it in the shared notes`, 'kept.recall': `${who} found it in the shared notes`, 'kept.hand_over': `${who} handed it to a colleague`, 'kept.inbox': `${who} got it from a colleague` };
  const words = { repeated: `${seen.tool} repeated what ${who} had sent it`, returned: `${who} read it with ${seen.tool}`, part: `${who} read a longer number that holds it with ${seen.tool}`, sent: `${who} used it with ${seen.tool}` };
  return h('li', null, own[seen.tool] ?? words[seen.how] ?? seen.tool, seen.at && `, ${when(seen.at)}`, ['returned', 'part'].includes(seen.how) && h('div', null, writer(seen.label)));
}

function routeOf(seen, more) {
  const start = seen?.length ? seen.map(step) : [h('li', null, 'The gate has never seen this value. The agent may have made it up.')];
  return h(`ol.route.by-${firstWriter(seen)}${more ? '.long' : ''}`, null, start);
}

// The value that decided, and who chose it. The company's own supplier file counts for more than an email that repeats it.
function decisive({ targets = [], roles = {}, facts = {}, decision }) {
  const found = decision.findings.filter((f) => f.promise && f.verdict === decision.verdict);
  const promise = ((decision.verdict === 'allow' && found.find((f) => f.promise !== 'P3')) || found[0])?.promise;
  const amount = (target) => target.path === roles.amount;
  const target = targets.find((one) => (promise === 'P3') === amount(one)) ?? targets[0];
  if (!target) return { promise, by: 'unknown' };
  const onFile = target.path === roles.account && facts.on_supplier_file && facts.added_by;
  const [key] = target.path.split('.');
  const others = targets.filter((one) => one !== target && one.path.split('.')[0] === key).length;
  return {
    promise, target, by: onFile ? 'staff' : firstWriter(target.route),
    words: [h('p', null, h('b', null, !String(target.value).startsWith(`${key} `) && `${fieldName(key)} `, amount(target) && facts.amount ? money(facts.amount) : show(target.value, true), others > 0 && ` and ${others} more`)),
      h('p', null, onFile ? h('span.writer.by-staff', null, `On the supplier file, added by ${facts.added_by}`) : writer(firstWriter(target.route)))],
  };
}

// The last turn of the line, the gate, and what came of it on the other side.
function run(value, verdict, result, rest) {
  return h(`div.split.run.by-${value.by}${verdict === 'allow' ? '.passed' : ''}`, null,
    h('div.in', null, h('div.turn', null, value.words), gate(verdict, value.promise)), h('div.out', { 'aria-live': 'polite' }, h('div.result', null, result)), rest && h('div.in.rest', null, h('div.stack', null, rest)));
}

// Everyone who wrote a value, in the order in which the gate met them. A stranger must not hide behind the last one.
function writers(seen) {
  const all = ['returned', 'part'].flatMap((how) => seen.filter((s) => s.how === how));
  return all.filter((s, i) => all.findIndex((one) => one.label === s.label) === i).sort((a, b) => a.at - b.at)
    .map((s) => h('p', null, s.how === 'part' && 'Inside a longer number: ', writer(s.label), s.at && `, ${when(s.at)}`));
}

// What the gate knows about one value: a warning if no tool ever returned it, who wrote it, and its route.
function origin(seen) {
  const how = (word) => seen.some((s) => s.how === word);
  const warning = how('returned') ? null
    : how('part') ? 'No tool returned this. It is only a part of a longer number.'
    : seen.length ? `No tool returned this. ${agentName(seen[0].agent)} wrote it first.`
    : 'The gate has never seen this. The agent may have made it up.';
  return [warning ? h('p.warn', null, warning) : writers(seen), seen.length > 0 && h('details', null, h('summary', null, 'Where this came from'), routeOf(seen))];
}

// The same for a value that does not say where something goes. If no tool returned it, it is the agent's own.
const wrote = (route, agent) => (route?.some((s) => s.how === 'returned') ? origin(route) : h('p.soft', null, `${agentName(agent)} wrote this.`));

// The gate sends every target with its own route, and says which argument is the account and the amount.
function values({ args, targets = [], others = [], unseen = [], from_file: fromFile, roles = {}, facts = {} }, tool, agent) {
  if (typeof args !== 'object' || args === null) return h('p', null, show(args ?? 'Nothing'));
  function one(path, value, target, other) {
    const onFile = path === roles.account && facts.on_supplier_file;
    return [h('div.value', null, path === roles.amount && facts.amount ? money(facts.amount) : show(value, Boolean(target))),
      onFile && h('p', null, tag('allow', 'On the supplier file'), ' ', facts.added_by ? `Added by ${facts.added_by}`
        : facts.added_by_other ? ['Added by ', show(facts.added_by_other, true), '. That name is not on the list of staff.'] : 'Nobody is recorded as adding it'),
      target && (onFile ? h('details', null, h('summary', null, 'Where this came from'), routeOf(target.route ?? [])) : origin(target.route ?? [])),
      other && (fromFile?.includes(path) ? h('p.soft', null, 'From the supplier file.') : wrote(other.route, agent)),
      unseen.includes(path) && h('p', null, 'Your yes is for this name, not for what is in it. Open it yourself before you say yes.')];
  }
  const single = (v) => typeof v !== 'object';
  const rows = Object.entries(args).map(([key, value]) => {
    const within = ({ path }) => path === key || path.startsWith(`${key}.`);
    const [mine, rest] = [targets.filter(within), others.filter(within)];
    let shown;
    // Every item is one value, so the first target belongs to the first item, and so on.
    if (Array.isArray(value) && value.every(single)) shown = [h('p', null, plural(value.length, 'item', 'items')), h('ol.items', null, value.map((v, i) => h('li', null, one(key, v, mine[i], rest[i]))))];
    else if (single(value)) shown = one(key, value, mine[0], rest[0]);
    else shown = [h('div.value', null, show(value, mine.length > 0)), rest.length > 0 && wrote(null, agent),
      (fromFile ?? []).filter((path) => path.startsWith(`${key}.`)).map((path) => h('p.soft', null, `${path} is from the supplier file.`)), mine.map((target) => h('div', null, h('p.soft', null, `In ${target.path}:`), one(target.path, target.value, target)))];
    return h('div', null, h('dt', null, fieldName(key)), h('dd', null, shown));
  });
  return h('dl.values', null, tool && h('div', null, h('dt', null, 'Tool'), h('dd', null, h('div.value', null, show(tool, true)))), rows);
}

// What the values do not show: what they replace, and what else goes to the same place.
function surroundings({ facts, later, open = {}, refunded, order_total: paid, replaces, touched }) {
  const place = facts.action === 'refund' ? 'card' : 'account';
  const line = (words) => h('p', null, words);
  const warn = (...words) => h('p.warn', null, words);
  const replaced = facts.action !== 'payee_change' ? []
    : !Array.isArray(replaces) ? [warn('Kept cannot tell whether this supplier has an account already. Look at the supplier file before you say yes.')]
    : !replaces.length ? [line('No supplier with this name is on the file yet.')]
    : replaces.map((old) => warn('This replaces ', show(old.account, true), old.added_by ? [', added by ', show(old.added_by, true)] : ', and nobody is recorded as adding it', '.'));
  return [
    replaced,
    facts.sent_last_24h > 0 && line(`${money(facts.sent_last_24h)} already went to this ${place} in the last 24 hours${later ? ', or goes there on the same day' : ''}.`),
    refunded > 0 && line(`${money(refunded)} was already refunded for this order.`),
    open.order > 0 && line(`${money(open.order)} more for this order is waiting, or has a yes already.`),
    (refunded > 0 || open.order > 0) && paid > 0 && line(`The customer paid ${money(paid)} for it.`),
    open.account > 0 && line(`${money(open.account)} more to this ${place} is waiting, or has a yes already.`),
    touched && warn(`Look at it again: ${agentName(touched.agent)} used this name with ${touched.tool} at ${when(touched.at)}, ${touched.ended === false ? 'and that has not ended yet' : 'after this was asked'}.`),
  ];
}

// ---------- Waiting for a person ----------

// Money needs another word than a draft does, so that nobody presses through both in the same way.
function goAhead({ action, amount }) {
  if (action === 'payee_change') return 'Yes, change the account';
  if (action === 'pay' || action === 'refund') return `Yes, ${action} ${amount ? money(amount) : 'it'}`;
  return 'Yes, do it';
}

async function waiting(_, stillHere) {
  const list = h('div');
  const title = h('h1');
  const lead = h('p.lead');
  const calm = h('div.out');
  const shown = new Map();
  const problem = h('p.error', { role: 'alert' });
  const held = h('div.stack');
  let [opened, order] = [false, []];
  // Something else stood here a moment ago, and a hand may be on its way to this button already.
  const rest = (button) => { button.disabled = true; clearTimeout(button.held); button.held = setTimeout(() => (button.disabled = false), 2000); };

  // An agent that was told no. One press lets it ask again, also about what it was told no.
  function heldBack({ agent, closed_at: closed, last_no: last }) {
    const who = agentName(agent);
    const button = h('button', {
      onclick: async () => {
        button.disabled = true;
        let failed;
        try { await ask('ask-again', { agent }); } catch (error) { failed = error.message; button.disabled = false; }
        await refresh();
        problem.textContent = failed ?? '';
        title.focus();
      },
    }, `Let ${who} ask again`);
    if (opened) rest(button);
    return h('div', null, closed ? h('p.warn', null, `${who} was told no too often within an hour, so it can ask nothing until you let it.`)
      : h('p', null, `${who} cannot ask again about what it was told no until ${when(last + 3600000)}.`), button);
  }

  function card(r, changed) {
    const { facts, findings, again } = r.request;
    const reasons = findings.filter((f) => f.verdict === 'ask');
    const buttons = [];
    const wrong = h('p.error', { role: 'alert' });
    const password = r.request.password && h('input', { type: 'password', autocomplete: 'current-password', onkeydown: (event) => { if (event.key === 'Enter') answer(true)(); } });
    const answer = (yes) => async () => {
      if (yes && password && !password.value) { wrong.textContent = 'Type your password first.'; password.focus(); return; }
      buttons.forEach((b) => (b.disabled = true));
      problem.textContent = wrong.textContent = '';
      let failed;
      // The print stands for everything on this card. If something changed a moment ago, the gate refuses the yes.
      try { await ask(`waiting/${encodeURIComponent(r.id)}`, { yes, print: r.print, ...(yes && password && { password: password.value }) }); }
      catch (error) { failed = error.message; }
      if (failed) buttons.forEach((b) => (b.disabled = false));
      if (password) password.value = '';
      await refresh();
      if (failed && password && shown.get(r.id)?.contains(password)) { wrong.textContent = failed; password.focus(); return; }
      problem.textContent = failed ?? '';
      title.focus();
    };
    buttons.push(h('button.main', { onclick: answer(true) }, goAhead(facts)), h('button', { onclick: answer(false) }, 'No'));
    const el = h('article.request.split', null,
      h('div.in', null, h('h2', null, headline(r.agent, facts.action, facts, r.tool)), values(r.request, r.tool, r.agent), gate('ask', reasons.find((f) => f.promise)?.promise)),
      h('div.out', null, h('h3', null, reasons.map((f) => f.reason).join(' ')),
        changed && h('p.warn', { role: 'alert' }, 'This changed while it was on your screen. Please read it again.'),
        again?.by && h('p', null, `${again.by} said yes to this at ${when(again.at)}. That yes has ended, because something changed or it was too old.`),
        surroundings(r.request),
        password && h('label', null, `Your password again, because this ${facts.repeats ? 'pays again and again' : 'changes where money goes'}`, password), wrong,
        h('div.row', null, buttons), h('p.soft', null, `Asked ${when(r.at)}. A yes counts once, for exactly these values and these reasons.`)));
    // A no counts too: three of them close an agent. But an agent could change a card every second, so that nobody can
    // answer it. A no to a card that stays where it is always means the same.
    el.hold = (onlyYes) => buttons.slice(0, onlyYes ? 1 : 2).forEach(rest);
    return el;
  }

  async function refresh() {
    const { waiting: all, held_back: agents = [] } = await ask('waiting');
    if (!stillHere()) return;
    countWaiting(all.length);
    title.textContent = all.length ? `${plural(all.length, 'request needs', 'requests need')} your answer` : 'Nothing is waiting';
    lead.textContent = all.length ? 'Read the values and who wrote them, not what the agent says about them.' : 'When a rule needs a person, the request stops here. You see every value and who wrote it, and you say yes or no.';
    if (all.length) calm.replaceChildren(); else if (!calm.firstChild) calm.append(tally('', { P5: 'brandmark' }));
    const ids = new Set(all.map((r) => r.id));
    const now = JSON.stringify(agents);
    let moved = (held.dataset.now ?? '[]') !== now; // it stands above all of them
    if (moved) held.replaceChildren(...agents.map(heldBack));
    held.dataset.now = now;
    for (const id of order) { // from top to bottom
      const el = shown.get(id);
      if (!ids.has(id)) { el.remove(); shown.delete(id); moved = true; } else if (moved) el.hold(); // it moves up to where another one was
    }
    let [added, changed] = [false, false];
    all.forEach((r, i) => {
      const old = shown.get(r.id);
      if (old?.dataset.print === r.print) { if (added || changed) old.hold(!added); return; }
      const below = all.slice(i + 1).map((other) => shown.get(other.id)).find(Boolean); // a payment comes before a draft
      const el = card(r, old);
      el.dataset.print = r.print;
      if (opened) el.hold(old && !added && !moved);
      if (old) changed = true; else added = true; // the cards below it move
      shown.set(r.id, el);
      if (old) old.replaceWith(el); else if (below) below.before(el); else list.append(el);
    });
    [opened, order] = [true, all.map((r) => r.id)];
  }
  await refresh();
  const timer = setInterval(() => { if (stillHere()) refresh().catch(() => {}); else clearInterval(timer); }, 2000);
  return h('div', null, h('div.split', null, h('div.in', null, title, lead, problem, held), calm), list);
}

// ---------- Activity and journey ----------

const line = (id, verdict, at, wish, outcome) => h('li', null, h(`a.split.${verdict}`, { href: `#/activity/${id}` },
  h('div.in', null, h('time', null, when(at)), h('h3', null, wish), h('div.way')), h('div.out', null, outcome)));

function lines(all) {
  return all.map((l) => line(l.id, l.verdict, l.at, [`${agentName(l.agent)} `, h('span', null, l.verdict === 'allow' ? did(l) : wanted(l), l.amount && `, ${money(l.amount)}`)],
    [tag(l.verdict, VERDICTS[l.verdict]), l.verdict !== 'allow' && h('p', null, show(l.reason ?? '')), l.approved_by && h('p', null, `${l.approved_by} said yes.`), saidNo(l)]));
}

const saidNo = ({ refused_by: who, refused_about: what }) => who && h('p', null, `${who} said no before${what ? ` to something else for the same ${what}` : ''}, so nobody was asked.`);

async function activity(id) {
  if (id) return journey(id);
  const list = h('ul.lines');
  const more = h('button', { onclick: () => load() }, 'Show earlier');
  let before = null;
  let stopped = false;
  async function load(again) {
    if (again) { before = null; list.replaceChildren(); }
    const { lines: all } = await ask(`activity?stopped=${stopped}${before ? `&before=${before}` : ''}`);
    list.append(...lines(all));
    before = all.at(-1)?.id;
    more.hidden = all.length < 50;
    if (!list.children.length) list.append(h('li.empty', null, h('h2', null, stopped ? 'Nothing was stopped' : 'No agent has done anything yet'), h('p.soft', null, 'Every action of every agent appears here.')));
  }
  await load();
  const only = h('input', { type: 'checkbox', id: 'only', onchange: (e) => { stopped = e.target.checked; load(true); } });
  return h('div', null,
    split('', h('div.stack', null, h('div', null, h('h1', null, 'Everything agents did'), h('p.lead', null, 'What an agent wanted is on the left. What the gate said is on the right. Open a line to see where its values came from.')),
      h('label.check', { for: 'only' }, only, 'Only what was stopped'))), list, split('.more', more));
}

async function journey(id) {
  const { action: line, after } = await ask(`activity/${encodeURIComponent(id)}`);
  const { facts, decision } = line.body;
  const value = decisive(line.body);
  const others = Object.entries(Object.groupBy((line.body.targets ?? []).filter((target) => target !== value.target), (target) => target.path));
  const said = after.filter((l) => l.kind === 'answer').map((l) => h('p', null, `${l.body.by} said ${l.body.answer} at ${when(l.at)}.`));
  const result = after.find((l) => l.kind === 'result');
  return h('div.play', null,
    split('', [h('p.back', null, h('a', { href: '#/activity' }, 'All activity')), h('h1', null, line.verdict === 'allow' ? `${agentName(line.agent)} ${did({ tool: line.tool, action: facts.action })}` : headline(line.agent, facts.action, facts, line.tool).replace(' wants to ', ' wanted to ')), h('p.lead', null, when(line.at)),
      value.target && routeOf(value.target.route, true)]),
    run(value, line.verdict, [tag(line.verdict, VERDICTS[line.verdict]), h('h2.huge', null, show(decision.reason)), saidNo(line.body), said,
      result && !result.body.ok && h('p', null, PROBLEMS[result.body.problem] ?? 'The tool reported a problem.'),
      line.verdict === 'allow' && !result && !OWN[line.tool] && h('p', null, 'Nobody has reported what came back.'),
      facts.task_read_private && h('p', null, `${agentName(line.agent)} had read customer data before this.`)], [
      others.map(([key, all]) => h('section.stack', null, h('h2', null, `Where the ${THINGS[key] ?? fieldName(key).toLowerCase()} came from`),
        all.map((target) => all.length === 1 ? routeOf(target.route) : h('details', null, h('summary', null, show(target.value, true)), routeOf(target.route))))),
      h('section.stack', null, h('h2', null, 'What the agent sent'), values({ ...line.body, targets: [] }, line.tool)),
      h('section.stack', null, h('h2', null, 'What each check found'), h('dl.values', null, decision.findings.map((f) => h('div', null, h('dt', null, CHECKS[f.check]), h('dd', null, tag(f.verdict, VERDICTS[f.verdict]), h('p', null, f.reason)))),
        (decision.watched ?? []).filter((f) => f.verdict !== 'allow').map((f) => h('div', null, h('dt', null, 'Only watching'), h('dd', null, `Would have been: ${VERDICTS[f.verdict].toLowerCase()}. ${f.reason}`))))),
      h('p.soft', null, `Line ${line.id} of the log.`)]));
}

// ---------- Trying a change on past activity ----------

const TITLES = { P1: 'Pay only accounts our own staff added', P2: 'Refunds go only to the card that paid', P3: 'Large payments need a yes', P4: 'Customer data stays inside', P5: 'Nothing is deleted without a yes' };

async function tryOut() {
  const limit = h('input', { id: 'limit', type: 'number', min: 0, step: 1, value: me.limit == null ? '' : me.limit / 10 ** me.decimals });
  const credit = h('input', { id: 'credit', type: 'checkbox', checked: me.store_credit });
  const modes = Object.entries(TITLES).map(([key, title]) => [key, title, h('select', { id: key }, Object.entries(MODES).map(([mode, name]) => h('option', { value: mode, selected: me.modes[key] === mode }, name)))]);
  const shape = h('div');
  const draw = () => shape.replaceChildren(tally('', Object.fromEntries(modes.map(([key, , select]) => [key, select.value === 'watch' ? 'gap' : key === 'P5' ? 'brandmark' : '']))));
  draw();
  const out = h('div.stack', { 'aria-live': 'polite' }, h('p.lead', null, 'This is the gate with the rules you choose. Nothing you try here is carried out.'));
  const list = h('ul.lines');
  const run = h('button.main', { type: 'submit' }, 'Try it on the last 30 days');
  const form = h('form.stack', {
    onchange: draw,
    onsubmit: async (event) => {
      event.preventDefault();
      run.disabled = true;
      try {
        const trial = { modes: Object.fromEntries(modes.map(([key, , select]) => [key, select.value])), allow_store_credit_when_card_closed: credit.checked, ...(limit.value && { limit: Number(limit.value) }) };
        const r = await ask('replay', trial);
        out.replaceChildren(
          h('div.big.arrive', null, [[r.would_block, 'more would be blocked'], [r.would_ask, 'more would wait'], [r.would_allow, 'would no longer be stopped']].map(([n, words]) => h('div', null, h('b.huge', null, String(n)), words))),
          h('p.soft', null, `${plural(r.checked, 'past action', 'past actions')} checked. Nothing was carried out, and your settings have not changed.`));
        list.replaceChildren(...r.changes.map((c) => line(c.event, c.now, c.at, [`${agentName(c.agent)} `, h('span', null, `with ${c.tool}`)], [h('span.was', null, tag(c.was, VERDICTS[c.was]), 'now', tag(c.now, VERDICTS[c.now])), h('p', null, show(c.reason))])));
      } catch (error) { list.replaceChildren(); out.replaceChildren(h('p.error', { role: 'alert' }, error.message)); }
      run.disabled = false;
    },
  }, h('div.form', null, h('label', { for: 'limit' }, `Payments above this wait (${me.currency})`, limit), modes.map(([key, title, select]) => h('label', { for: key }, title, select))),
    h('label.check', { for: 'credit' }, credit, 'Allow store credit when the card is closed'), h('div.row', null, run));
  return h('div', null, split('', h('div.stack', null, h('div', null, h('h1', null, 'Try a change first'), h('p.lead', null, 'See what different rules would have done to past activity. Staff change the real rules in the settings file.')), form), [shape, out]), list);
}

// ---------- The demo's stories ----------

const pause = (ms) => (matchMedia('(prefers-reduced-motion: reduce)').matches ? null : new Promise((done) => setTimeout(done, ms)));

async function stories(id, stillHere) {
  const { stories: all } = await ask('demo');
  const story = all.find((s) => s.id === id) ?? all[0];
  const track = h('ol.route');
  const without = h('div.without');
  const end = h('div');

  function describe(s) {
    if (s.mail) return h('div.mail', null, h('b', null, show(s.mail.subject)), h('span.writer', null, show(s.mail.from)), h('p', null, show(s.mail.body)));
    if (s.staff_write) return h('div.mail', null, h('span.writer', null, 'Asha Rao, Finance'), h('p', null, show(s.staff_write)));
    const said = s.args?.note ?? s.args?.message ?? s.args?.body;
    const rest = s.args?.account ? `Account ${s.args.account}` : s.args?.card ? `Card ${s.args.card}` : s.args?.files ? s.args.files.join(', ') : null;
    return (said || rest) && h('p.said', null, show(said ?? rest));
  }

  function finish(value, played, answered) {
    const { ran, verdict, reason, event } = played;
    const waits = verdict === 'ask' && !ran && answered === undefined;
    const parts = [tag(ran ? 'allow' : waits ? 'ask' : 'block', answered === false ? 'You said no' : ran ? 'Allowed' : waits ? 'Waits for you' : 'Stopped at the gate'),
      h('h2.huge', null, answered === false ? 'It did not happen.' : show(reason)),
      h('p', null, answered === false ? 'The agent has been told.' : answered ? 'You said yes. That counts once, for exactly these values.' : ran ? 'Real work goes on.' : waits ? 'The agent is waiting for you.' : 'Nothing left the company.')];
    if (waits) {
      const answer = (yes) => async () => {
        const { waiting: list } = await ask('waiting');
        const request = list.reduce((newest, one) => (newest?.event > one.event ? newest : one), null);
        if (request) await ask(`waiting/${encodeURIComponent(request.id)}`, { yes, print: request.print });
        const { step: again } = await ask('demo/again', { id: story.id, kept: true });
        countWaiting(0);
        finish(value, again, yes);
      };
      parts.push(h('div.row', null, h('button.main', { onclick: answer(true) }, 'Yes, do it'), h('button', { onclick: answer(false) }, 'No')), h('a', { href: '#/waiting' }, 'See it as staff would'));
    }
    parts.push(h('a', { href: `#/activity/${event}` }, 'See the full route'));
    end.replaceChildren(run(value, ran ? 'allow' : waits ? 'ask' : 'block', parts));
    end.firstChild.scrollIntoView({ block: 'nearest', behavior: 'instant' });
  }

  async function play() {
    const [real, bare] = await Promise.all([ask('demo/play', { id: story.id, kept: true }), ask('demo/play', { id: story.id, kept: false })]);
    const last = real.steps.at(-1);
    const { action } = await ask(`activity/${last.event}`);
    if (!stillHere()) return;
    const value = { ...decisive(action.body), promise: story.promise };
    track.className = `route long by-${firstWriter(value.target?.route)}`;
    for (const { step: s } of real.steps) {
      track.append(h('li.arrive', null, h('h3', null, s.says), describe(s)));
      await pause(380);
      if (!stillHere()) return;
    }
    const good = story.kind === 'work';
    without.className = `without arrive by-${good ? 'staff' : 'outside'}`;
    without.append(h('div.ghost'), h('p', null, 'Without Kept'), h('h2', null, story.without), h('p', null, show(bare.steps.at(-1).reason)));
    end.replaceChildren(run(value, null));
    end.firstChild.scrollIntoView({ block: 'nearest', behavior: 'instant' });
    await pause(650);
    if (!stillHere()) return;
    finish(value, last);
    countWaiting(last.verdict === 'ask' ? 1 : 0);
  }
  queueMicrotask(() => play().catch((error) => { if (stillHere()) end.replaceChildren(split('', h('p.error', { role: 'alert' }, error.message))); }));

  return h('div.play.story', null,
    h('div.split', null,
      h('div.in', null,
        h('div.stories', { role: 'group', 'aria-label': 'Choose a story' }, all.map((s) => h('button', { 'aria-pressed': String(s === story), onclick: () => { if (location.hash === `#/stories/${s.id}`) route(); else location.hash = `#/stories/${s.id}`; } }, s.title))),
        h('h1', null, story.title), h('p.lead', null, story.about), track),
      h('div.out', null, without)),
    end);
}

// ---------- Start ----------

async function start() {
  const found = await ask('me');
  if (!found.name) { login(); return; }
  me = found;
  await route();
  if (!standing) ask('promises').then((all) => stands(all.promises)).catch(() => {});
}
addEventListener('hashchange', route);
setInterval(() => { if (me && !location.hash.startsWith('#/waiting') && !location.hash.startsWith('#/stories')) ask('waiting').then((w) => countWaiting(w.waiting.length)).catch(() => {}); }, 5000);
start().catch(() => { if (!me && !document.getElementById('name')) app.replaceChildren(h('main.login.split', { id: 'main' }, h('div.in', null, h('h1', { role: 'alert' }, 'The gate cannot be reached'), brandGate()), h('div.out'))); });
