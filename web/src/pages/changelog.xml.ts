import type { APIRoute } from 'astro';
import { getCollection } from 'astro:content';

const escape = (s: string) =>
	s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&apos;' })[c]!);

// One item per release: its summary and a link to its page.
export const GET: APIRoute = async ({ site }) => {
	const releases = await getCollection('docs', (entry) => entry.id.startsWith('changelog/') && entry.id !== 'changelog');
	const origin = site ?? new URL('https://idx.rasyidanaf.com');
	const items = releases
		.sort((a, b) => (b.data.released ?? '').localeCompare(a.data.released ?? ''))
		.map((entry) => {
			const version = entry.id.slice('changelog/'.length);
			const url = new URL(`/changelog/${version}/`, origin).href;
			const date = entry.data.released ? new Date(`${entry.data.released}T00:00:00Z`) : undefined;
			return [
				'		<item>',
				`			<title>idx ${version}</title>`,
				`			<link>${url}</link>`,
				`			<guid isPermaLink="true">${url}</guid>`,
				date ? `			<pubDate>${date.toUTCString()}</pubDate>` : '',
				`			<description>${escape(entry.data.description ?? `Changes in idx ${version}.`)}</description>`,
				'		</item>',
			]
				.filter(Boolean)
				.join('\n');
		});
	const body = `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
	<channel>
		<title>idx releases</title>
		<link>${new URL('/changelog/', origin).href}</link>
		<description>Notable changes to idx, idx-mcp and idx-core in each release.</description>
		<language>en</language>
		<atom:link href="${new URL('/changelog.xml', origin).href}" rel="self" type="application/rss+xml" />
${items.join('\n')}
	</channel>
</rss>
`;
	return new Response(body, { headers: { 'Content-Type': 'application/xml; charset=utf-8' } });
};
