// Real idx output shown on the landing page and the site's Open Graph card.
// Refresh after each new KSEI month:
//   idx -o json stocks quote BBCA BBRI BMRI TLKM ASII GOTO
//   idx -o json stocks history BBCA --period 3mo
//   idx -o json ownership ticker BBCA

export const quotes = {
	session: '2026-12-08',
	rows: [
		{ symbol: 'BBCA', price: 6050, prevClose: 6050, changePct: 0, volume: 75_718_900 },
		{ symbol: 'BBRI', price: 3020, prevClose: 3080, changePct: -1.95, volume: 142_294_200 },
		{ symbol: 'BMRI', price: 3960, prevClose: 3960, changePct: 0, volume: 88_013_500 },
		{ symbol: 'TLKM', price: 2110, prevClose: 2080, changePct: 1.44, volume: 103_377_800 },
		{ symbol: 'ASII', price: 5675, prevClose: 5650, changePct: 0.44, volume: 14_280_900 },
		{ symbol: 'GOTO', price: 26, prevClose: 27, changePct: -3.7, volume: 1_368_378_600 },
	],
};

export const history = {
	symbol: 'BBCA',
	from: '2026-09-09',
	to: '2026-12-08',
	closes: [
		6525, 6425, 6325, 6500, 6400, 6325, 6350, 6300, 6225, 6200, 6300, 6225, 6250, 6225, 6150, 6075, 6000, 6100, 6175, 6100, 6050, 6000,
		6050, 5950, 5950, 6125, 6075, 5175, 4820, 5200, 5275, 5175, 5025, 4940, 4900, 5275, 4940, 4980, 4980, 4840, 4930, 5125, 5200, 5325,
		5300, 5325, 5475, 5500, 5600, 5500, 5750, 5650, 5550, 5675, 5800, 5825, 5900, 6000, 5950, 6075, 6175, 5950, 6100, 6050, 6050,
	],
};

export const ownership = {
	ticker: 'BBCA',
	snapshot: '2026-11-30',
	holders: [
		{ name: 'DWIMURIA INVESTAMA ANDALAN', type: 'Corporate', shares: 67_729_950_000, pct: 54.94 },
		{ name: 'ANTHONI SALIM', type: 'Individual', shares: 1_416_306_835, pct: 1.15 },
		{ name: 'TRICIPTA MANDHALA GUMILANG', type: 'Corporate', shares: 1_313_250_000, pct: 1.07 },
		{ name: 'CATURGUWIRATNA SUMAPALA', type: 'Corporate', shares: 1_261_750_000, pct: 1.02 },
	],
	top3Pct: 57.16,
	freeFloatPct: 41.82,
	hhi: 3021,
};

const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

export function longDate(iso: string): string {
	const [y, m, d] = iso.split('-').map(Number);
	return `${d} ${months[m - 1]} ${y}`;
}
