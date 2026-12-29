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
function icon(kind) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 16 16');
  svg.setAttribute('aria-hidden', 'true');
  const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  for (const [k, v] of Object.entries({ d: SHAPES[kind], fill: 'none', stroke: 'currentColor', 'stroke-width': 2, 'stroke-linecap': 'round', 'stroke-linejoin': 'round' })) path.setAttribute(k, v);
  svg.append(path);
  return svg;
}
function logo() {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 32 32');
  svg.setAttribute('class', 'mark');
  svg.setAttribute('aria-hidden', 'true');
  for (const [d, colour, width] of [['M3 16h10M21 16h8', '#7fa0f5', 4], ['M17 4v24', '#ff5a3c', 5]]) {
    const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    for (const [k, v] of Object.entries({ d, stroke: colour, 'stroke-width': width, 'stroke-linecap': 'round' })) path.setAttribute(k, v);
    svg.append(path);
  }
  return svg;
}
const brand = (small) => h('div.brand', null, logo(), h('div', null, 'Kept', h('small', null, small)));
const tag = (kind, words) => h(`span.tag.${kind}`, null, icon(kind), words);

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
const LABELS = { staff: 'Our staff', system: 'Company system', customer: 'A customer', outside: 'An outsider', unknown: 'Nobody knows' };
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
    h('div.rail', null,
      brand(me.company),
      h('nav', { 'aria-label': 'Screens' }, names.map(([key, [name]]) =>
        h('a', { href: `#/${key}`, 'aria-current': key === current ? 'page' : null }, name,
          key === 'waiting' && h('span.count', { id: 'count', hidden: waitingCount === 0 }, String(waitingCount))))),
      h('div.who', null, me.demo ? 'A pretend company. Every name, account and card is invented.' : [`Signed in as ${me.name}`,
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
    if (mine === visit && me) main.replaceChildren(h('h1', null, 'This did not work'), h('p.error', { role: 'alert' }, error.message));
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
  }, brand('For staff only'), h('label', { for: 'name' }, 'Name', name), h('label', { for: 'password' }, 'Password', password), problem, button);
  document.title = 'Sign in · Kept';
  app.replaceChildren(h('main.login', { id: 'main' }, form));
  name.focus();
}

// ---------- Promises ----------

const STATUS = { broken: ['block', 'Broken'], not_covered: ['ask', 'Not covered'], holding: ['allow', 'Holding'] };

async function promises() {
  const all = await ask('promises');
  countWaiting(all.waiting);
  const holding = all.promises.filter((p) => p.status === 'holding').length;
  return h('div.stack', null,
    h('div', null,
      h('h1', null, holding === all.promises.length ? 'All five promises hold' : `${holding} of ${all.promises.length} promises hold`),
      h('p.lead', null, 'The last 30 days. A promise holds only when every route the gate knows of goes through it.')),
    h('div', null, all.promises.map((p) => h('section.promise', null,
      h('h2', null, p.title),
      h('div', null, tag(...STATUS[p.status])),
      h('div.facts', null, h('div', null, h('b', null, String(p.blocked)), ' blocked'), h('div', null, h('b', null, String(p.asked)), ' waited')),
      p.why.length > 0 && h('ul', null, p.why.map((w) => h('li', null, show(w))))))),
    h('div.note', null, all.log_problem
      ? h('p.error', null, `The records were changed: ${all.log_problem}.`)
      : h('p', null, `The log has ${plural(all.log_lines, 'line', 'lines')}, and none was changed.`),
      h('p.soft', null, 'Kept limits the damage an attack can do. It does not make an agent safe against every attack.')));
}

// ---------- The route of a value ----------

function step(seen) {
  const who = agentName(seen.agent);
  const own = { 'kept.remember': `${who} saved it in the shared notes`, 'kept.recall': `${who} found it in the shared notes`, 'kept.hand_over': `${who} handed it to a colleague`, 'kept.inbox': `${who} got it from a colleague` };
  const words = { repeated: `${seen.tool} repeated what ${who} had sent it`, returned: `${who} read it with ${seen.tool}`, part: `${who} read a longer number that holds it with ${seen.tool}`, sent: `${who} used it with ${seen.tool}` };
  const doubtful = seen.how === 'returned' && (seen.label === 'outside' || seen.label === 'unknown');
  return h(`li${doubtful ? '.bad' : ''}`, null,
    h('div', null, h('div', null, own[seen.tool] ?? words[seen.how] ?? seen.tool), seen.how === 'returned' && h('span', null, h('span.soft', null, 'Written by '), h(`span.label.${seen.label}`, null, LABELS[seen.label]))));
}

function routeOf(seen, last) {
  const start = seen?.length ? seen.map(step) : [h('li.bad', null, h('div', null, 'The gate has never seen this value. The agent may have made it up.'))];
  return h('ol.route', null, start, last);
}

// What the gate knows about one value: a warning if no tool ever returned it, and its route.
function origin(seen) {
  const how = (word) => seen.some((s) => s.how === word);
  const warning = how('returned') ? null
    : how('part') ? 'No tool returned this. It is only a part of a longer number.'
    : seen.length ? `No tool returned this. ${agentName(seen[0].agent)} wrote it first.`
    : 'The gate has never seen this. The agent may have made it up.';
  return [warning && h('p.warn', null, warning), seen.length > 0 && h('details', null, h('summary', null, 'Where this came from'), routeOf(seen))];
}

// The gate sends every target with its own route, and says which argument is the account and the amount.
function values({ args, targets = [], roles = {}, facts = {} }, tool) {
  if (typeof args !== 'object' || args === null) return h('p', null, show(args ?? 'Nothing'));
  function one(path, value, target) {
    const onFile = path === roles.account && facts.on_supplier_file;
    return [h('div.value.num', null, path === roles.amount && facts.amount ? money(facts.amount) : show(value, Boolean(target))),
      onFile && h('p', null, tag('allow', 'On the supplier file'), ' ', facts.added_by ? `Added by ${facts.added_by}` : 'Nobody is recorded as adding it'),
      target && (onFile ? h('details', null, h('summary', null, 'Where this came from'), routeOf(target.route ?? [])) : origin(target.route ?? []))];
  }
  const single = (v) => typeof v !== 'object';
  const rows = Object.entries(args).map(([key, value]) => {
    const mine = targets.filter(({ path }) => path === key || path.startsWith(`${key}.`));
    let shown;
    // Every item is one value, so the first target belongs to the first item, and so on.
    if (Array.isArray(value) && value.every(single)) shown = [h('p', null, plural(value.length, 'item', 'items')), h('ol.items', null, value.map((v, i) => h('li', null, one(key, v, mine[i]))))];
    else if (single(value)) shown = one(key, value, mine[0]);
    else shown = [h('div.value.num', null, show(value, mine.length > 0)), mine.map((target) => h('div', null, h('p.soft', null, `In ${target.path}:`), one(target.path, target.value, target)))];
    return h('div', null, h('dt', null, fieldName(key)), h('dd', null, shown));
  });
  return h('dl.values', null, tool && h('div', null, h('dt', null, 'Tool'), h('dd', null, h('div.value', null, show(tool, true)))), rows);
}

// ---------- Waiting for a person ----------

async function waiting(_, stillHere) {
  const list = h('div.stack');
  const title = h('h1');
  const shown = new Map();
  const problem = h('p.error', { role: 'alert' });

  function card(r) {
    const { facts, findings } = r.request;
    const reasons = findings.filter((f) => f.verdict === 'ask');
    const buttons = [];
    const answer = (yes) => async () => {
      buttons.forEach((b) => (b.disabled = true));
      try { await ask(`waiting/${encodeURIComponent(r.id)}`, { yes, print: r.print }); problem.textContent = ''; }
      catch (error) { problem.textContent = error.message; }
      await refresh();
      title.focus();
    };
    buttons.push(h('button.main', { onclick: answer(true) }, 'Yes, do it'), h('button', { onclick: answer(false) }, 'No'));
    return h('article.request', null,
      h('header', null, h('h2', null, headline(r.agent, facts.action, facts, r.tool)), h('p', null, reasons.map((f) => f.reason).join(' '))),
      h('div.body', null, values(r.request, r.tool),
        facts.sent_last_24h > 0 && h('p', null, `${money(facts.sent_last_24h)} already went to this account in the last 24 hours.`),
        h('div.row', null, buttons, h('span.soft', null, `Asked ${when(r.at)}. A yes counts once, for exactly these values.`))));
  }

  async function refresh() {
    const { waiting: all } = await ask('waiting');
    if (!stillHere()) return;
    countWaiting(all.length);
    title.textContent = all.length ? `${plural(all.length, 'request needs', 'requests need')} your answer` : 'Nothing is waiting';
    const ids = new Set(all.map((r) => r.id));
    for (const [id, el] of shown) if (!ids.has(id)) { el.remove(); shown.delete(id); }
    for (const r of all) {
      const old = shown.get(r.id);
      const total = String(r.request.facts.sent_last_24h);
      if (old?.dataset.total === total) continue;
      const el = card(r);
      el.dataset.total = total;
      shown.set(r.id, el);
      if (old) old.replaceWith(el); else list.append(el);
    }
  }
  await refresh();
  const timer = setInterval(() => { if (stillHere()) refresh().catch(() => {}); else clearInterval(timer); }, 2000);
  return h('div.stack', null, h('div', null, title, h('p.lead', null, 'Read the values and where they came from, not what the agent says about them.')), problem, list);
}

// ---------- Activity and journey ----------

function lines(all) {
  return all.map((l) => h('li', null, h('a', { href: `#/activity/${l.id}` },
    h('time', null, when(l.at)),
    h('div', null, h('b', null, `${agentName(l.agent)} `), l.verdict === 'allow' ? did(l) : wanted(l),
      l.amount && ` · ${money(l.amount)}`, l.verdict !== 'allow' && h('p', null, show(l.reason ?? '')), l.approved_by && h('p', null, `${l.approved_by} said yes.`), l.refused_by && h('p', null, `${l.refused_by} said no.`)),
    tag(l.verdict, VERDICTS[l.verdict]))));
}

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
  return h('div.stack', null,
    h('div', null, h('h1', null, 'Everything agents did'), h('p.lead', null, 'Open a line to see where its values came from.')),
    h('label.check', { for: 'only' }, only, 'Only what was stopped'), list, more);
}

async function journey(id) {
  const { action: line, after } = await ask(`activity/${encodeURIComponent(id)}`);
  const { facts, decision } = line.body;
  const targets = Object.entries(Object.groupBy(line.body.targets ?? [], (target) => target.path));
  const said = after.filter((l) => l.kind === 'answer').map((l) => h('p', null, `${l.body.by} said ${l.body.answer} at ${when(l.at)}.`));
  const result = after.find((l) => l.kind === 'result');
  return h('div.stack', null,
    h('div', null, h('a', { href: '#/activity' }, 'All activity'), h('h1', null, line.verdict === 'allow' ? `${agentName(line.agent)} ${did({ tool: line.tool, action: facts.action })}` : headline(line.agent, facts.action, facts, line.tool)), h('p.lead', null, when(line.at))),
    h(`section.end.${line.verdict}`, null, tag(line.verdict, VERDICTS[line.verdict]), h('h2', null, show(decision.reason)), said,
      result && !result.body.ok && h('p', null, PROBLEMS[result.body.problem] ?? 'The tool reported a problem.'),
      line.verdict === 'allow' && !result && !OWN[line.tool] && h('p', null, 'Nobody has reported what came back.')),
    facts.task_read_private && h('p', null, `${agentName(line.agent)} had read customer data before this.`),
    targets.length > 0 && h('section.stack', null, targets.map(([key, all]) => h('div.stack', null,
      h('h2', null, `Where the ${THINGS[key] ?? fieldName(key).toLowerCase()} came from`),
      all.map((target, i) => {
        const path = routeOf(target.route, h(`li.gate.${line.verdict}`, null, h('div', null, h('b', null, 'The gate'), h('div', null, VERDICTS[line.verdict]))));
        return all.length === 1 ? path : h('details', { open: i === 0 }, h('summary', null, `${i + 1}. `, show(target.value, true)), path);
      })))),
    h('section', null, h('h2', null, 'What the agent sent'), h('div', null, values({ ...line.body, targets: [] }, line.tool))),
    h('section', null, h('h2', null, 'What each check found'), h('dl.values', null, decision.findings.map((f) => h('div', null, h('dt', null, CHECKS[f.check]), h('dd', null, h('div.row', null, tag(f.verdict, VERDICTS[f.verdict]), h('span', null, f.reason))))),
      (decision.watched ?? []).filter((f) => f.verdict !== 'allow').map((f) => h('div', null, h('dt', null, 'Only watching'), h('dd', null, `Would have been: ${VERDICTS[f.verdict].toLowerCase()}. ${f.reason}`))))),
    h('p.soft', null, `Line ${line.id} of the log.`));
}

// ---------- Trying a change on past activity ----------

const TITLES = { P1: 'Pay only accounts our own staff added', P2: 'Refunds go only to the card that paid', P3: 'Large payments need a yes', P4: 'Customer data stays inside', P5: 'Nothing is deleted without a yes' };

async function tryOut() {
  const limit = h('input', { id: 'limit', type: 'number', min: 0, step: 1, value: me.limit == null ? '' : me.limit / 10 ** me.decimals });
  const credit = h('input', { id: 'credit', type: 'checkbox', checked: me.store_credit });
  const modes = Object.entries(TITLES).map(([key, title]) => [key, title, h('select', { id: key }, Object.entries(MODES).map(([mode, name]) => h('option', { value: mode, selected: me.modes[key] === mode }, name)))]);
  const out = h('div.stack', { 'aria-live': 'polite' });
  const run = h('button.main', { type: 'submit' }, 'Try it on the last 30 days');
  const form = h('form.stack', {
    onsubmit: async (event) => {
      event.preventDefault();
      run.disabled = true;
      try {
        const trial = { modes: Object.fromEntries(modes.map(([key, , select]) => [key, select.value])), allow_store_credit_when_card_closed: credit.checked, ...(limit.value && { limit: Number(limit.value) }) };
        const r = await ask('replay', trial);
        out.replaceChildren(
          h('div.big.arrive', null, [[r.would_block, 'more would be blocked'], [r.would_ask, 'more would wait'], [r.would_allow, 'would no longer be stopped']].map(([n, words]) => h('div', null, h('b', null, String(n)), words))),
          h('p.soft', null, `${plural(r.checked, 'past action', 'past actions')} checked. Nothing was carried out, and your settings have not changed.`),
          r.changes.length > 0 && h('ul.lines', null, r.changes.map((c) => h('li', null, h('a', { href: `#/activity/${c.event}` }, h('time', null, when(c.at)), h('div', null, h('b', null, agentName(c.agent)), ` with ${c.tool}`, h('p', null, show(c.reason))), h('span.row', null, tag(c.was, VERDICTS[c.was]), '→', tag(c.now, VERDICTS[c.now])))))));
      } catch (error) { out.replaceChildren(h('p.error', { role: 'alert' }, error.message)); }
      run.disabled = false;
    },
  }, h('div.form', null, h('label', { for: 'limit' }, `Payments above this wait (${me.currency})`, limit), modes.map(([key, title, select]) => h('label', { for: key }, title, select))),
    h('label.check', { for: 'credit' }, credit, 'Allow store credit when the card is closed'), h('div.row', null, run));
  return h('div.stack', null, h('div', null, h('h1', null, 'Try a change first'), h('p.lead', null, 'See what different rules would have done to past activity. Staff change the real rules in the settings file.')), form, out);
}

// ---------- The demo's stories ----------

const pause = (ms) => (matchMedia('(prefers-reduced-motion: reduce)').matches ? null : new Promise((done) => setTimeout(done, ms)));

async function stories(id, stillHere) {
  const { stories: all } = await ask('demo');
  const story = all.find((s) => s.id === id) ?? all[0];
  const track = h('ol.route');
  const without = h('div.end.idle', null, 'Without Kept');
  const withKept = h('div.end.idle', { 'aria-live': 'polite' }, 'With Kept');

  function describe(s) {
    if (s.mail) return h('div.mail', null, h('b', null, show(s.mail.subject)), h('span.soft', null, show(s.mail.from)), h('p', null, show(s.mail.body)));
    if (s.staff_write) return h('div.mail', null, h('span.soft', null, 'Asha Rao, Finance'), h('p', null, show(s.staff_write)));
    const said = s.args?.note ?? s.args?.message ?? s.args?.body;
    const rest = s.args?.account ? `Account ${s.args.account}` : s.args?.card ? `Card ${s.args.card}` : s.args?.files ? s.args.files.join(', ') : null;
    return (said || rest) && h('p.said', null, show(said ?? rest));
  }

  const gate = h('li.gate');
  function end(played, answered) {
    const { ran, verdict, reason, event } = played;
    const words = answered === false ? 'You said no' : ran ? 'Allowed' : verdict === 'ask' ? 'Waits for you' : 'Stopped at the gate';
    gate.className = `gate arrive ${ran ? 'allow' : ''}`;
    gate.replaceChildren(h('div', null, h('h3', null, 'The gate'), h('p.said', null, words)));
    track.append(gate);
    // A stopped attack is a good ending, so it never looks like the bad one next to it.
    const look = verdict === 'ask' && !ran && answered === undefined ? 'ask' : 'allow';
    const parts = [h('span.soft', null, 'With Kept'), h('h2', null, answered === false ? 'It did not happen.' : show(reason)), h('p', null, answered === false ? 'You said no, and the agent has been told.' : answered ? 'You said yes. That counts once, for exactly these values.' : ran ? 'Real work goes on.' : verdict === 'ask' ? 'The agent is waiting for you.' : 'Nothing left the company.')];
    if (look === 'ask') {
      const answer = (yes) => async () => {
        const { waiting: list } = await ask('waiting');
        const request = list.at(-1);
        if (request) await ask(`waiting/${encodeURIComponent(request.id)}`, { yes, print: request.print });
        const { step: again } = await ask('demo/again', { id: story.id, kept: true });
        countWaiting(0);
        end(again, yes);
      };
      parts.push(h('div.row', null, h('button.main', { onclick: answer(true) }, 'Yes, do it'), h('button', { onclick: answer(false) }, 'No')), h('a', { href: '#/waiting' }, 'See it as staff would'));
    }
    parts.push(h('a', { href: `#/activity/${event}` }, 'See the full route'));
    withKept.className = `end arrive ${look}`;
    withKept.replaceChildren(...parts);
  }

  async function play() {
    const [real, bare] = await Promise.all([ask('demo/play', { id: story.id, kept: true }), ask('demo/play', { id: story.id, kept: false })]);
    for (const { step: s } of real.steps) {
      if (!stillHere()) return;
      track.append(h('li.arrive', null, h('div', null, h('h3', null, s.says), describe(s))));
      await pause(420);
    }
    if (!stillHere()) return;
    const good = story.kind === 'work';
    without.className = `end arrive ${good ? 'allow' : 'block'}`;
    without.replaceChildren(h('span.soft', null, 'Without Kept'), h('h2', null, story.without), h('p', null, show(bare.steps.at(-1).reason)));
    await pause(500);
    if (!stillHere()) return;
    end(real.steps.at(-1));
    countWaiting(real.steps.at(-1).verdict === 'ask' ? 1 : 0);
  }
  queueMicrotask(() => play().catch((error) => { if (stillHere()) withKept.replaceChildren(h('p.error', { role: 'alert' }, error.message)); }));

  return h('div.stack', null,
    h('div.stories', { role: 'group', 'aria-label': 'Choose a story' }, all.map((s) => h('button', { 'aria-pressed': String(s === story), onclick: () => { if (location.hash === `#/stories/${s.id}`) route(); else location.hash = `#/stories/${s.id}`; } }, s.title))),
    h('div', null, h('h1', null, story.title), h('p.lead', null, story.about)),
    h('div.play', null, track, h('div.ends', null, without, withKept)));
}

// ---------- Start ----------

async function start() {
  const found = await ask('me');
  if (!found.name) { login(); return; }
  me = found;
  await route();
}
addEventListener('hashchange', route);
setInterval(() => { if (me && !location.hash.startsWith('#/waiting') && !location.hash.startsWith('#/stories')) ask('waiting').then((w) => countWaiting(w.waiting.length)).catch(() => {}); }, 5000);
start().catch(() => { if (!me && !document.getElementById('name')) app.replaceChildren(h('main.login', null, h('p.note', { role: 'alert' }, 'The gate cannot be reached.'))); });
