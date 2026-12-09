import './chrome';
import { history, ownership, quotes } from '../data/capture';

const MCP_URL = 'https://idx.rasyidanaf.com/mcp';
const reduced = matchMedia('(prefers-reduced-motion: reduce)').matches;

const $ = <T extends HTMLElement>(sel: string, root: ParentNode = document) => root.querySelector<T>(sel);
const $$ = <T extends HTMLElement>(sel: string, root: ParentNode = document) => [...root.querySelectorAll<T>(sel)];
const esc = (s: string) => s.replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' })[c]!);
const num = (n: number) => n.toLocaleString('en-US');
const pct = (n: number) => `${n < 0 ? '-' : '+'}${Math.abs(n).toFixed(2)}%`;
const move = (n: number) => (n > 0.004 ? 'ix-up' : n < -0.004 ? 'ix-down' : 'ix-flat');
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

const live = $('#live');
const say = (text: string) => {
	if (!live) return;
	live.textContent = '';
	live.textContent = text;
};

/* ── Tabs and copy ── */
function tabs() {
	for (const group of $$('[data-tabs]')) {
		const list = $$<HTMLButtonElement>('[role=tab]', group);
		const select = (index: number, focus = false) => {
			list.forEach((tab, i) => {
				const on = i === index;
				tab.setAttribute('aria-selected', String(on));
				tab.tabIndex = on ? 0 : -1;
				const panel = document.getElementById(tab.getAttribute('aria-controls')!);
				if (panel) panel.hidden = !on;
				if (on && focus) tab.focus();
			});
		};
		list.forEach((tab, i) => {
			tab.addEventListener('click', () => select(i));
			tab.addEventListener('keydown', (e) => {
				const last = list.length - 1;
				const to = { ArrowRight: i === last ? 0 : i + 1, ArrowLeft: i === 0 ? last : i - 1, Home: 0, End: last }[e.key];
				if (to === undefined) return;
				e.preventDefault();
				select(to, true);
			});
		});
	}
}
function copy() {
	for (const button of $$<HTMLButtonElement>('[data-copy]')) {
		const idle = button.textContent ?? 'COPY';
		button.addEventListener('click', () => {
			const done = (state: 'done' | 'fail', label: string, spoken: string) => {
				button.dataset.state = state;
				button.textContent = label;
				say(spoken);
				setTimeout(() => {
					delete button.dataset.state;
					button.textContent = idle;
				}, 1400);
			};
			const write = navigator.clipboard?.writeText(button.dataset.copy ?? '');
			if (!write) return done('fail', 'SELECT', 'Copy failed. Select the text instead.');
			done('done', 'COPIED', 'Copied');
			write.catch(() => done('fail', 'SELECT', 'Copy failed. Select the text instead.'));
		});
	}
}
/* ── ASCII motion ── */
const SHADES = ' .:-=+*#';
function field(el: HTMLElement) {
	const probe = document.createElement('span');
	probe.textContent = '0'.repeat(20);
	el.append(probe);
	const cw = probe.getBoundingClientRect().width / 20 || 7.2;
	probe.remove();
	const lh = parseFloat(getComputedStyle(el).lineHeight) || 13.8;
	let t = 0;
	const frame = () => {
		const cols = Math.ceil(el.clientWidth / cw);
		const rows = Math.ceil(el.clientHeight / lh);
		let out = '';
		for (let y = 0; y < rows; y++) {
			for (let x = 0; x < cols; x++) {
				const v = Math.sin(x * 0.11 + t) + Math.sin(y * 0.31 - t * 0.7) + Math.sin((x + y) * 0.07 + t * 0.4) + Math.sin(Math.hypot(x - cols * 0.7, (y - rows * 0.4) * 2.2) * 0.12 - t);
				out += SHADES[Math.max(0, Math.min(SHADES.length - 1, Math.floor(((v + 4) / 8) * SHADES.length)))];
			}
			out += '\n';
		}
		el.textContent = out;
		t += 0.07;
	};
	frame();
	if (reduced) return;
	let timer = 0;
	new IntersectionObserver(([entry]) => {
		clearInterval(timer);
		if (entry.isIntersecting) timer = window.setInterval(frame, 90);
	}).observe(el);
}

const GLYPHS = '0123456789';
async function scramble(el: HTMLElement, final: string, ms = 420) {
	if (reduced || el.textContent === final) {
		el.textContent = final;
		return;
	}
	const start = performance.now();
	while (performance.now() - start < ms) {
		const settled = Math.floor(((performance.now() - start) / ms) * final.length);
		el.textContent = [...final].map((ch, i) => (i < settled || !/\d/.test(ch) ? ch : GLYPHS[Math.floor(Math.random() * 10)])).join('');
		await sleep(40);
	}
	el.textContent = final;
}

function spinner(el: HTMLElement, text: string) {
	const frames = ['|', '/', '-', '\\'];
	let i = 0;
	const draw = () => (el.textContent = `[${frames[i++ % 4]}] ${text}`);
	draw();
	const timer = reduced ? 0 : window.setInterval(draw, 110);
	return () => clearInterval(timer);
}

function chartLines(closes: number[], cols: number): string[][] {
	const rows = 9;
	const step = Math.max(1, Math.ceil(closes.length / cols));
	const pts = closes.filter((_, i) => (closes.length - 1 - i) % step === 0);
	const min = Math.min(...pts);
	const max = Math.max(...pts);
	const level = (v: number) => Math.round(((v - min) / (max - min || 1)) * (rows - 1));
	const grid: string[][] = [];
	for (let r = rows - 1; r >= 0; r--) {
		const axis = r === rows - 1 ? num(max) : r === 0 ? num(min) : '';
		const line = [`${axis.padStart(7)} |`];
		for (const v of pts) line.push(level(v) === r ? '<b>*</b>' : level(v) > r ? ':' : ' ');
		grid.push(line);
	}
	return grid;
}
const draws = new WeakMap<HTMLElement, number>();
async function drawChart(el: HTMLElement, closes: number[], from: string, to: string) {
	// A second call for the same element (live data after the saved chart) takes over;
	// the loop that finds the token changed stops writing.
	const mine = (draws.get(el) ?? 0) + 1;
	draws.set(el, mine);
	const cw = 7.85;
	const cols = Math.max(20, Math.min(closes.length, Math.floor(el.clientWidth / cw) - 11));
	const grid = chartLines(closes, cols);
	const width = grid[0].length - 1;
	const last = closes[closes.length - 1];
	const foot = `        +${'-'.repeat(width)}\n         ${from}${' '.repeat(Math.max(1, width - 20))}${to}`;
	const render = (upto: number) =>
		grid.map((line) => line.slice(0, upto + 1).join('') + (upto < width ? '<i>|</i>' : '')).join('\n') + '\n' + foot;
	if (reduced) {
		el.innerHTML = render(width) + `\n         last <i>${num(last)}</i>`;
		return;
	}
	for (let c = 1; c <= width; c++) {
		if (draws.get(el) !== mine) return;
		el.innerHTML = render(c);
		await sleep(14);
	}
	if (draws.get(el) !== mine) return;
	el.innerHTML = render(width) + `\n         last <i>${num(last)}</i>`;
}

/* ── The public MCP server ── */
class ToolError extends Error {
	constructor(
		public code: string,
		message: string,
	) {
		super(message);
	}
}
async function mcp<T>(name: string, args: Record<string, unknown>): Promise<T> {
	const ctl = new AbortController();
	const timer = setTimeout(() => ctl.abort(), 9000);
	try {
		const res = await fetch(MCP_URL, {
			method: 'POST',
			headers: { 'content-type': 'application/json', accept: 'application/json, text/event-stream' },
			body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name, arguments: args } }),
			signal: ctl.signal,
		});
		if (res.status === 429) throw new ToolError('RATELIMITED', `rate limited; retry in ${res.headers.get('retry-after') ?? 'a few'} s`);
		if (!res.ok) throw new ToolError('HTTP', `the server answered HTTP ${res.status}`);
		const body = await res.json();
		const data = body?.result?.structuredContent;
		if (body?.error) throw new ToolError('INVALIDINPUT', String(body.error.message ?? 'request refused'));
		if (!data) throw new ToolError('PARSEERROR', 'the server sent no structured result');
		if (data.error) throw new ToolError(String(data.code ?? 'ERROR'), String(data.message ?? 'tool error'));
		return data as T;
	} catch (e) {
		if (e instanceof ToolError) throw e;
		throw new ToolError('OFFLINE', 'could not reach the public idx-mcp server');
	} finally {
		clearTimeout(timer);
	}
}
// The same mapping as IdxError::exit_code in crates/idx-core/src/error.rs.
const EXIT: Record<string, number> = {
	INVALIDINPUT: 2, CONFIGERROR: 2,
	SYMBOLNOTFOUND: 3, NOMARKETDATA: 3, CACHEMISS: 3,
	HTTP: 4, RATELIMITED: 4, PROVIDERUNAVAILABLE: 4, OFFLINE: 4, AUTHERROR: 4, UPSTREAMBLOCKED: 4,
	UNSUPPORTED: 5,
	CLOUDFLARECHALLENGE: 6,
};
const exitOf = (code: string) => EXIT[code] ?? 1;

interface Quote {
	symbol: string;
	price: number;
	change_pct: number;
	volume: number | null;
	as_of: string | null;
	behind_session?: boolean;
}
interface QuoteReply {
	quotes: { data: Quote; source: string }[];
	failures: { symbol: string; code: string; message: string }[];
}
const short = (symbol: string) => symbol.replace(/\.JK$/, '');
const asOf = (iso: string | null) => (iso ? `${iso.slice(0, 10)} ${iso.slice(11, 16)} WIB` : 'time unknown');

/* ── Quote board: snapshot first, live on top ── */
function board() {
	const root = $('#board');
	const meta = $('#board-meta');
	const refresh = $<HTMLButtonElement>('#board-refresh');
	if (!root || !meta) return;
	const tiles = new Map($$('.ix-tile', root).map((el) => [el.dataset.symbol!, el]));
	const shown = new Map(quotes.rows.map((r) => [r.symbol, r.price]));
	let busy = false;
	const load = async () => {
		if (busy) return;
		busy = true;
		const stop = spinner(meta, 'asking idx-mcp');
		meta.dataset.live = 'pending';
		for (const el of tiles.values()) el.dataset.pending = '';
		try {
			const reply = await mcp<QuoteReply>('get_quotes', { symbols: [...tiles.keys()] });
			stop();
			let newest = '';
			for (const { data } of reply.quotes) {
				const el = tiles.get(short(data.symbol));
				if (!el) continue;
				const before = shown.get(short(data.symbol)) ?? data.price;
				shown.set(short(data.symbol), data.price);
				const chg = $('.chg', el)!;
				chg.textContent = pct(data.change_pct);
				chg.className = `chg ${move(data.change_pct)}`;
				if (data.volume != null) $('.ix-tile__vol', el)!.textContent = `VOL ${num(data.volume)}`;
				delete el.dataset.flash;
				void el.offsetWidth;
				el.dataset.flash = data.price > before ? 'up' : data.price < before ? 'down' : 'same';
				void scramble($('.ix-tile__px', el)!, num(data.price));
				if (data.as_of && data.as_of > newest) newest = data.as_of;
			}
			meta.dataset.live = 'live';
			meta.textContent = `live · as of ${asOf(newest || null)}`;
			say('Quotes updated');
		} catch (e) {
			stop();
			meta.dataset.live = 'error';
			meta.textContent = `snapshot ${quotes.session} · live feed unavailable (${(e as ToolError).code})`;
		} finally {
			for (const el of tiles.values()) delete el.dataset.pending;
			busy = false;
		}
	};
	refresh?.addEventListener('click', load);
	const seen = new IntersectionObserver(([entry]) => {
		if (!entry.isIntersecting) return;
		seen.disconnect();
		void load();
	});
	seen.observe(root);
}

/* ── Register bars and the BBCA chart draw in when first seen ── */
function reveals() {
	const chart = $('#chart');
	if (chart) {
		const seen = new IntersectionObserver(([entry]) => {
			if (!entry.isIntersecting) return;
			seen.disconnect();
			void drawChart(chart, history.closes, history.from, history.to);
		});
		seen.observe(chart);
	}
	if (reduced) return;
	for (const bar of $$('.ix-bar > i')) {
		bar.animate([{ transform: 'scaleX(0)' }, { transform: 'scaleX(1)' }], { duration: 700, easing: 'steps(24, end)', fill: 'backwards' });
	}
}

/* ── Command line ── */
const HELP = `<b>commands</b> (this demo asks the public idx-mcp server)
  quote BBCA BBRI      latest price, change, volume (up to 4 tickers)
  ownership BBCA       holders above 1% from the KSEI register
  chart BBCA           three months of closes, drawn in ASCII
  docs | mcp | agents | changelog | install
  clear

The real CLI says the same things as
  <b>idx stocks quote BBCA</b>, <b>idx ownership ticker BBCA</b>, <b>idx stocks history BBCA</b>`;
const ROUTES: Record<string, string> = { docs: '/start/quickstart/', install: '/start/install/', mcp: '/mcp/', agents: '/agents/', changelog: '/changelog/', about: '/about/' };

function terminal() {
	const out = $('#term-out');
	const form = $<HTMLFormElement>('#term-form');
	const input = $<HTMLInputElement>('#term-input');
	if (!out || !form || !input) return;
	const past: string[] = [];
	let cursor = 0;

	const block = (html = '') => {
		const el = document.createElement('div');
		el.innerHTML = html;
		out.append(el);
		out.scrollTop = out.scrollHeight;
		return el;
	};
	const fail = (el: HTMLElement, code: string, message: string) => {
		el.innerHTML = `<span class="ix-down">${esc(JSON.stringify({ error: true, code, message }))}</span>\n<span class="ix-dim">exit ${exitOf(code)}</span>\n`;
	};
	const quoteTable = (rows: { symbol: string; price: string; chg: string; cls: string; volume: string }[]) =>
		`<span class="ix-dim">SYMBOL    PRICE   CHG%     VOLUME</span>\n` +
		rows.map((r) => `${r.symbol.padEnd(10)}${r.price.padEnd(8)}<span class="${r.cls}">${r.chg.padEnd(9)}</span>${r.volume.padStart(13)}`).join('\n');

	async function quote(symbols: string[]) {
		const el = block();
		const snap = (s: string) => quotes.rows.find((r) => r.symbol === s);
		const draw = (rows: Parameters<typeof quoteTable>[0], foot: string) => (el.innerHTML = `${quoteTable(rows)}\n${foot}\n`);
		const optimistic = symbols.map((s) => {
			const r = snap(s);
			return r
				? { symbol: `${s}.JK`, price: num(r.price), chg: pct(r.changePct), cls: move(r.changePct), volume: num(r.volume) }
				: { symbol: `${s}.JK`, price: '.....', chg: '.....', cls: 'ix-dim', volume: '.........' };
		});
		draw(optimistic, '<span class="ix-dim" data-wait></span>');
		const stop = spinner($('[data-wait]', el)!, `snapshot ${quotes.session}; asking for live`);
		try {
			const reply = await mcp<QuoteReply>('get_quotes', { symbols });
			stop();
			if (!reply.quotes.length) return fail(el, reply.failures[0]?.code ?? 'SYMBOLNOTFOUND', reply.failures[0]?.message ?? 'symbol not found');
			const rows = reply.quotes.map(({ data }) => ({ symbol: data.symbol, price: num(data.price), chg: pct(data.change_pct), cls: move(data.change_pct), volume: data.volume == null ? '-' : num(data.volume) }));
			const newest = reply.quotes.map((q) => q.data.as_of ?? '').sort().pop() || null;
			const missed = reply.failures.map((f) => `\n<span class="ix-down">${esc(f.symbol)}: ${esc(f.code)}</span>`).join('');
			draw(rows, `<span class="ix-up">live</span><span class="ix-dim"> · ${reply.quotes[0].source} · as of ${asOf(newest)}</span>${missed}`);
		} catch (e) {
			stop();
			const err = e as ToolError;
			if (optimistic.every((r) => r.price === '.....')) return fail(el, err.code, err.message);
			draw(optimistic.filter((r) => r.price !== '.....'), `<span class="ix-amber">snapshot ${quotes.session}</span><span class="ix-dim"> · live unavailable: ${esc(err.code)}</span>`);
		}
	}

	interface Holders {
		ticker: string;
		ksei_as_of: string | null;
		holders: { rank: number; name: string; percentage_bps: number }[];
		concentration: { top1_bps: number; free_float_bps: number; hhi: number };
	}
	async function owners(symbol: string) {
		const el = block();
		const draw = (asOfDate: string, rows: { name: string; pct: number }[], top1: number, float: number, foot: string) => {
			const w = Math.max(...rows.map((r) => r.name.length), 10);
			el.innerHTML =
				`<span class="ix-dim">Ownership: ${symbol}  KSEI=${asOfDate}</span>\n` +
				rows.map((r, i) => `  ${String(i + 1).padStart(2)}  ${esc(r.name.padEnd(w))}  <span class="ix-amber">${r.pct.toFixed(2).padStart(5)}%</span>`).join('\n') +
				`\n<span class="ix-dim">top1=${top1.toFixed(2)}%  free_float=${float.toFixed(2)}%</span>\n${foot}\n`;
		};
		const known = symbol === ownership.ticker;
		if (known) draw(ownership.snapshot, ownership.holders, ownership.holders[0].pct, ownership.freeFloatPct, '<span class="ix-dim" data-wait></span>');
		else el.innerHTML = '<span class="ix-dim" data-wait></span>\n';
		const stop = spinner($('[data-wait]', el)!, 'reading the register');
		try {
			const d = await mcp<Holders>('get_shareholders', { ticker: symbol });
			stop();
			draw(
				d.ksei_as_of ?? '-',
				d.holders.slice(0, 8).map((h) => ({ name: h.name, pct: h.percentage_bps / 100 })),
				d.concentration.top1_bps / 100,
				d.concentration.free_float_bps / 100,
				`<span class="ix-up">live</span><span class="ix-dim"> · KSEI register${d.holders.length > 8 ? ` · ${d.holders.length - 8} more holders` : ''}</span>`,
			);
		} catch (e) {
			stop();
			const err = e as ToolError;
			if (!known) return fail(el, err.code, err.message);
			draw(ownership.snapshot, ownership.holders, ownership.holders[0].pct, ownership.freeFloatPct, `<span class="ix-amber">snapshot</span><span class="ix-dim"> · live unavailable: ${esc(err.code)}</span>`);
		}
	}

	async function chart(symbol: string) {
		const el = block();
		const pre = document.createElement('div');
		const foot = document.createElement('div');
		el.append(pre, foot);
		const known = symbol === history.symbol;
		if (known) void drawChart(pre, history.closes, history.from, history.to);
		const stop = spinner(foot, 'asking for three months of closes');
		try {
			const d = await mcp<{ data: { date: string; close: number }[] }>('get_price_history', { symbol, period: '3mo' });
			stop();
			const closes = d.data.map((c) => c.close);
			await drawChart(pre, closes, d.data[0].date, d.data[d.data.length - 1].date);
			foot.innerHTML = `<span class="ix-up">live</span><span class="ix-dim"> · ${symbol} · ${closes.length} sessions</span>\n`;
		} catch (e) {
			stop();
			const err = e as ToolError;
			if (!known) return fail(el, err.code, err.message);
			foot.innerHTML = `<span class="ix-amber">snapshot</span><span class="ix-dim"> · live unavailable: ${esc(err.code)}</span>\n`;
		}
		out.scrollTop = out.scrollHeight;
	}

	const TICKER = /^[A-Z]{4}$/;
	async function run(raw: string) {
		const words = raw.trim().replace(/^idx\s+/i, '').replace(/^(stocks|ownership)\s+(quote|history|ticker)\s+/i, (_, a, b) => `${b === 'ticker' ? 'ownership' : b === 'history' ? 'chart' : 'quote'} `).split(/\s+/).filter(Boolean);
		const verb = (words.shift() ?? '').toLowerCase();
		const symbols = words.map((w) => w.toUpperCase().replace(/\.JK$/, ''));
		if (!verb) return;
		const real = { quote: `idx stocks quote ${symbols.join(' ')}`, ownership: `idx ownership ticker ${symbols[0] ?? ''}`, chart: `idx stocks history ${symbols[0] ?? ''} --period 3mo` }[verb];
		block(`\n<span class="ix-dim">$</span> <b>${esc(real ?? raw.trim())}</b>`);
		const bad = symbols.find((s) => !TICKER.test(s));
		if (verb === 'help' || verb === '?') return void block(HELP + '\n');
		if (verb === 'clear') return void (out.innerHTML = '');
		if (ROUTES[verb]) {
			block(`<span class="ix-dim">opening ${ROUTES[verb]}</span>\n`);
			location.href = ROUTES[verb];
			return;
		}
		if (!['quote', 'ownership', 'chart'].includes(verb)) return fail(block(), 'INVALIDINPUT', `invalid input: unknown command '${verb}'; try help`);
		if (!symbols.length) return fail(block(), 'INVALIDINPUT', 'invalid input: a ticker is required, e.g. BBCA');
		if (bad) return fail(block(), 'INVALIDINPUT', `invalid input: invalid ticker symbol '${bad}'`);
		if (verb === 'quote') return quote(symbols.slice(0, 4));
		if (verb === 'ownership') return owners(symbols[0]);
		return chart(symbols[0]);
	}

	form.addEventListener('submit', (e) => {
		e.preventDefault();
		const value = input.value;
		if (!value.trim()) return;
		past.push(value);
		cursor = past.length;
		input.value = '';
		void run(value);
	});
	input.addEventListener('keydown', (e) => {
		if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
		e.preventDefault();
		cursor = Math.max(0, Math.min(past.length, cursor + (e.key === 'ArrowUp' ? -1 : 1)));
		input.value = past[cursor] ?? '';
	});
	for (const chip of $$<HTMLButtonElement>('[data-run]')) {
		chip.addEventListener('click', () => {
			past.push(chip.dataset.run!);
			cursor = past.length;
			void run(chip.dataset.run!);
		});
	}
	document.addEventListener('keydown', (e) => {
		const target = e.target as HTMLElement;
		if (e.key !== '/' || e.metaKey || e.ctrlKey || e.altKey || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName) || target.isContentEditable) return;
		e.preventDefault();
		input.focus();
	});
}

tabs();
copy();
board();
reveals();
terminal();
for (const el of $$('.ix-field')) field(el);
