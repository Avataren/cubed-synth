// What songs cost the audio thread of a real browser (headless, muted, with a profile of its own), played there and by a worker
// ahead of the sound:
//
//   cargo build -p cubed-worklet --target wasm32-unknown-unknown --release
//   node crates/worklet/test/ahead_browser.mjs song.mid [...]
//
// RUNS (1) of SECONDS (20) each, turn about, AHEAD the leads to try ("0 0.683"; 0: in the audio thread; none: no song at all). HOLD=<ms> holds the page's
// own thread up that long once a second. BROWSER (brave), PROFILE (the folder for profiles, else the system's for temporary files).
// Of each: the load the worklet reports (mean, and the most of a quarter of a second), the processor time of the thread itself, how
// often sound was lost, how often the queue was dry and the least that was in it, how much of its time the worker needs, and how
// many ms it took from Play until something sounded and from a stop, a play and a seek until the page was told.
import http from 'node:http';
import { spawn } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { extname, join, resolve, sep } from 'node:path';
import { WASM, root } from './worklet.mjs';

const { RUNS = 1, SECONDS = 20, AHEAD = '0 0.683', HOLD = '', BROWSER = 'brave', PROFILE = tmpdir() } = process.env;
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.wasm': 'application/wasm' };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let song;
let browser;
let threads;

/** What each thread of the browser has run so far (ms), by its number (Linux). */
function clocks() {
  const parent = {};
  const numbers = (path) => { try { return readdirSync(path).filter((p) => /^\d+$/.test(p)); } catch { return []; } };
  const read = (path) => { try { return readFileSync(path, 'latin1'); } catch { return ''; } };
  for (const p of numbers('/proc')) parent[p] = read(`/proc/${p}/stat`).replace(/^.*\) /, '').split(' ')[1];
  const ours = (p) => { for (; p && p !== '0'; p = parent[p]) if (p === String(browser.pid)) return true; return false; };
  const ran = {};
  for (const p of Object.keys(parent).filter(ours)) {
    for (const t of numbers(`/proc/${p}/task`)) {
      if (read(`/proc/${p}/task/${t}/comm`).startsWith('Realtime AudioW')) ran[t] = Number(read(`/proc/${p}/task/${t}/schedstat`).split(' ')[0]) / 1e6;
    }
  }
  return { at: performance.now(), ran };
}

const server = http.createServer((request, response) => {
  const path = request.url.split('?')[0];
  if (request.method === 'POST') {
    const now = clocks();
    if (path === '/mark') threads = now;
    else threads = Math.max(0, ...Object.keys(now.ran).map((t) => (now.ran[t] - (threads.ran[t] ?? 0)) / (now.at - threads.at)));
    response.end('ok');
    return;
  }
  const file = path === '/song' ? song : path === '/module.wasm' ? WASM : resolve(root, `.${path}`);
  try {
    if (file !== song && file !== WASM && !file.startsWith(join(root, 'crates', 'worklet') + sep)) throw new Error('not here');
    const content = readFileSync(file);
    response.writeHead(200, { 'Content-Type': TYPES[extname(file)] ?? 'application/octet-stream', 'Cache-Control': 'no-store' });
    response.end(content);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const { port } = server.address();

async function run(query) {
  const profile = mkdtempSync(join(PROFILE, 'cubed-ahead-'));
  browser = spawn(BROWSER, [
    '--headless=new', `--user-data-dir=${profile}`, '--remote-debugging-port=0', '--no-first-run', '--autoplay-policy=no-user-gesture-required', '--mute-audio', '--disable-gpu', 'about:blank',
  ], { stdio: 'ignore' });
  const mine = browser;
  const over = new Promise((r) => mine.on('exit', r));
  const work = drive(profile, query);
  try {
    return await Promise.race([work, over.then((code) => { throw new Error(`${BROWSER} ended (${code})`); })]);
  } finally {
    work.catch(() => {});
    mine.kill();
    const late = setTimeout(() => mine.kill('SIGKILL'), 4000);
    await over;
    clearTimeout(late);
    await sleep(200);
    rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
  }
}

/** Opens the page in the browser that was just started, and waits for its result. */
async function drive(profile, query) {
  let target;
  for (let i = 0; i < 200 && !target; i++) {
    await sleep(100);
    try {
      const debug = readFileSync(join(profile, 'DevToolsActivePort'), 'utf8').split('\n')[0];
      target = (await (await fetch(`http://127.0.0.1:${debug}/json`)).json()).find((t) => t.type === 'page');
    } catch {}
  }
  if (!target) throw new Error(`${BROWSER} did not start`);
  const socket = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r) => socket.addEventListener('open', r));
  let id = 0;
  const calls = new Map();
  socket.addEventListener('message', ({ data }) => { const m = JSON.parse(data); calls.get(m.id)?.(m.result); calls.delete(m.id); });
  const call = (method, params = {}) => new Promise((r) => { calls.set(++id, r); socket.send(JSON.stringify({ id, method, params })); });
  await call('Page.navigate', { url: `http://127.0.0.1:${port}/crates/worklet/test/ahead.html?${query}` });
  for (let i = 0; i < Number(SECONDS) * 10 + 600; i++) {
    await sleep(100);
    const { result } = await call('Runtime.evaluate', { expression: 'JSON.stringify(window.result ?? null)', returnByValue: true });
    if (result?.value && result.value !== 'null') return { ...JSON.parse(result.value), thread: threads };
  }
  throw new Error('the page did not finish');
}

let failed = false;
const percent = (x) => `${(100 * x).toFixed(1)} %`;
const ms = (x) => `${x.toFixed(0)} ms`;
for (let i = 0; i < Number(RUNS); i++) {
  for (const path of process.argv.slice(2)) {
    for (const ahead of AHEAD.split(' ')) {
      song = resolve(path);
      const r = await run(`ahead=${ahead}&seconds=${SECONDS}&hold=${HOLD}`).catch((error) => ({ ok: false, error: String(error) }));
      const name = `${path.split('/').pop()}, ${Number(ahead) ? `${(r.ahead ?? 0).toFixed(3)} s ahead` : 'there'}`;
      if (r.ok && ahead === 'none') {
        console.log(`no song: load ${percent(r.load)}, most ${percent(r.most)}, thread ${percent(r.thread)}, lost ${r.dropouts}`);
        continue;
      }
      if (!r.ok) {
        failed = true;
        console.log(`${name}: FAILED ${r.error ?? r.errors}`);
        continue;
      }
      console.log(`${name}: load ${percent(r.load)}, most ${percent(r.most)}, thread ${percent(r.thread)}, lost ${r.dropouts}`
        + (r.misses === undefined ? '' : `, misses ${r.misses}, least ${ms(r.least)}, worker ${percent(r.worker)}`)
        + `; built ${ms(r.built)}, sounds after ${ms(r.sounds)}, stop ${ms(r.stopped)}, on ${ms(r.on)}, seek ${ms(r.moved)}; peak ${r.peak.toFixed(2)}`);
    }
  }
}
server.close();
process.exit(failed ? 1 : 0);
