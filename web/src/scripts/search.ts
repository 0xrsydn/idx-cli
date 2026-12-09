interface Page {
	label: string;
	href: string;
	group: string;
}
interface Hit {
	url: string;
	excerpt: string;
	meta: { title?: string };
}
interface Pagefind {
	init(): Promise<void>;
	debouncedSearch(query: string, options?: object, ms?: number): Promise<{ results: { data(): Promise<Hit> }[] } | null>;
}

const form = document.querySelector<HTMLFormElement>('[data-search]');
if (form) {
	const input = form.querySelector('input')!;
	const panel = form.querySelector<HTMLElement>('.frame-results')!;
	const pages: Page[] = JSON.parse(form.querySelector('[data-pages]')?.textContent ?? '[]');
	const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]!);

	let engine: Promise<Pagefind | null> | undefined;
	const load = () =>
		(engine ??= import(/* @vite-ignore */ `${location.origin}/pagefind/pagefind.js`)
			.then(async (m: Pagefind) => {
				await m.init();
				return m;
			})
			.catch(() => null));

	let active = -1;
	let run = 0;
	const options = () => [...panel.querySelectorAll<HTMLAnchorElement>('a')];
	const mark = (index: number) => {
		const list = options();
		active = list.length ? (index + list.length) % list.length : -1;
		list.forEach((a, i) => a.setAttribute('aria-selected', String(i === active)));
		list[active]?.scrollIntoView({ block: 'nearest' });
	};
	const open = (on: boolean) => {
		panel.hidden = !on;
		input.setAttribute('aria-expanded', String(on));
	};
	const row = (href: string, title: string, sub: string, excerpt = '') =>
		`<a role="option" href="${esc(href)}"><b>${esc(title)}</b><span>${esc(sub)}</span>${excerpt ? `<p>${excerpt}</p>` : ''}</a>`;
	const section = (label: string, body: string) => `<div class="frame-results__label">${label}</div>${body}`;

	async function search(query: string) {
		const mine = ++run;
		const q = query.trim().toLowerCase();
		if (!q) return open(false);
		const titled = pages.filter((p) => `${p.group} ${p.label}`.toLowerCase().includes(q)).slice(0, 5);
		const pagesHtml = titled.length ? section('pages', titled.map((p) => row(p.href, p.label, p.href)).join('')) : '';
		panel.innerHTML = pagesHtml + section('text', '<div class="frame-results__note">[/] searching</div>');
		open(true);
		mark(0);

		const pagefind = await load();
		if (mine !== run) return;
		if (!pagefind) {
			panel.innerHTML = pagesHtml + section('text', '<div class="frame-results__note">the full-text index is built with the site and is not available here</div>');
			return mark(0);
		}
		const found = await pagefind.debouncedSearch(q, {}, 120);
		if (mine !== run || !found) return;
		const hits = await Promise.all(found.results.slice(0, 8).map((r) => r.data()));
		if (mine !== run) return;
		const seen = new Set(titled.map((p) => p.href));
		const text = hits.filter((h) => !seen.has(h.url)).map((h) => row(h.url, h.meta.title ?? h.url, h.url, h.excerpt)).join('');
		panel.innerHTML = pagesHtml + (text ? section(`text · ${found.results.length} pages`, text) : pagesHtml ? '' : '<div class="frame-results__note">no page matches</div>');
		mark(Math.max(0, active));
	}

	input.addEventListener('focus', () => void load());
	input.addEventListener('input', () => void search(input.value));
	input.addEventListener('keydown', (e) => {
		if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
			e.preventDefault();
			mark(active + (e.key === 'ArrowDown' ? 1 : -1));
		} else if (e.key === 'Escape') {
			open(false);
			input.blur();
		}
	});
	form.addEventListener('submit', (e) => {
		e.preventDefault();
		const target = options()[active] ?? options()[0];
		if (target) location.href = target.href;
	});
	document.addEventListener('click', (e) => {
		if (!form.contains(e.target as Node)) open(false);
	});
	document.addEventListener('keydown', (e) => {
		const target = e.target as HTMLElement;
		if (e.key !== '/' || e.metaKey || e.ctrlKey || e.altKey || /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName) || target.isContentEditable) return;
		e.preventDefault();
		input.focus();
	});
}
