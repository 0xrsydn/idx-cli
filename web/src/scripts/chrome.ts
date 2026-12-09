function wib(now = new Date()) {
	const t = new Date(now.getTime() + 7 * 3600_000);
	return { day: t.getUTCDay(), h: t.getUTCHours(), m: t.getUTCMinutes(), s: t.getUTCSeconds() };
}

function session({ day, h, m }: ReturnType<typeof wib>): [string, string] {
	if (day === 0 || day === 6) return ['closed', 'closed'];
	const t = h * 60 + m;
	const [breakFrom, breakTo] = day === 5 ? [11 * 60 + 30, 14 * 60] : [12 * 60, 13 * 60 + 30];
	if (t >= 8 * 60 + 45 && t < 9 * 60) return ['pre', 'pre-open'];
	if (t >= 9 * 60 && t < breakFrom) return ['open', 'open · session 1'];
	if (t >= breakFrom && t < breakTo) return ['break', 'midday break'];
	if (t >= breakTo && t < 16 * 60 + 15) return ['open', 'open · session 2'];
	return ['closed', 'closed'];
}

function clock() {
	const clocks = [...document.querySelectorAll<HTMLElement>('[data-clock]')];
	const states = [...document.querySelectorAll<HTMLElement>('[data-session]')];
	if (!clocks.length && !states.length) return;
	const two = (n: number) => String(n).padStart(2, '0');
	const tick = () => {
		const now = wib();
		const [state, label] = session(now);
		for (const el of clocks) el.textContent = `${two(now.h)}:${two(now.m)}:${two(now.s)}`;
		for (const el of states) {
			el.dataset.state = state;
			el.textContent = label;
		}
	};
	tick();
	setInterval(tick, 1000);
}

function theme() {
	for (const button of document.querySelectorAll<HTMLElement>('[data-theme-toggle]')) {
		button.addEventListener('click', () => {
			const next = document.documentElement.dataset.theme === 'light' ? 'dark' : 'light';
			document.documentElement.dataset.theme = next;
			try {
				localStorage.setItem('starlight-theme', next);
			} catch {}
		});
	}
}

clock();
theme();
