// @ts-check
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';
import starlightLlmsTxt from 'starlight-llms-txt';

export default defineConfig({
	site: 'https://idx.rasyidanaf.com',
	integrations: [
		starlight({
			title: 'idx',
			description:
				'Indonesian stock market (IDX) data and KSEI shareholder ownership, from the terminal or an AI agent through MCP.',
			logo: { light: './src/assets/wordmark-light.svg', dark: './src/assets/wordmark-dark.svg', alt: 'idx', replacesTitle: true },
			favicon: '/favicon.svg',
			head: [
				{ tag: 'link', attrs: { rel: 'apple-touch-icon', href: '/apple-touch-icon.png' } },
				{ tag: 'link', attrs: { rel: 'manifest', href: '/manifest.webmanifest' } },
				{ tag: 'link', attrs: { rel: 'alternate', type: 'application/rss+xml', title: 'idx releases', href: '/changelog.xml' } },
				{
					tag: 'script',
					content:
						"try{if(!localStorage.getItem('starlight-theme')){localStorage.setItem('starlight-theme','dark');document.documentElement.dataset.theme='dark'}}catch{}",
				},
			],
			expressiveCode: {
				themes: ['vitesse-black', 'vitesse-light'],
				styleOverrides: {
					borderRadius: '0',
					borderColor: 'var(--line-strong)',
					codeBackground: 'var(--panel)',
					codeFontSize: '0.8125rem',
					frames: { editorTabBarBackground: 'var(--bg)', editorActiveTabBackground: 'var(--panel)', terminalTitlebarBackground: 'var(--bg)', terminalBackground: 'var(--panel)', frameBoxShadowCssValue: 'none' },
				},
			},
			social: [{ icon: 'github', label: 'GitHub', href: 'https://github.com/0xrsydn/idx-cli' }],
			editLink: { baseUrl: 'https://github.com/0xrsydn/idx-cli/edit/main/web/' },
			customCss: [
				'@fontsource/departure-mono/400.css',
				'@fontsource/jetbrains-mono/400.css',
				'@fontsource/jetbrains-mono/700.css',
				'./src/styles/tokens.css',
				'./src/styles/kit.css',
				'./src/styles/theme.css',
			],
			routeMiddleware: './src/routeData.ts',
			components: {
				PageTitle: './src/components/PageTitle.astro',
				Header: './src/components/frame/Header.astro',
				Sidebar: './src/components/frame/Sidebar.astro',
				MobileMenuToggle: './src/components/frame/MobileMenuToggle.astro',
			},
			sidebar: [
				{
					label: 'Start',
					items: ['start/install', 'start/quickstart', 'start/config', 'start/upgrading', 'start/troubleshooting'],
				},
				{
					label: 'CLI',
					items: ['cli/stocks', 'cli/stockbit', 'cli/ownership', 'cli/output', 'cli/reference'],
				},
				{
					label: 'MCP server',
					items: [
						{ label: 'Overview', slug: 'mcp' },
						'mcp/setup',
						'mcp/hosting',
						'mcp/tools',
					],
				},
				{
					label: 'For agents',
					items: [
						{ label: 'Using idx from an agent', slug: 'agents' },
						'agents/install',
						{ label: 'llms.txt', link: '/llms.txt' },
					],
				},
				'about',
				'changelog',
			],
			plugins: [
				starlightLlmsTxt({
					projectName: 'idx-cli',
					exclude: ['changelog', 'changelog/**', 'cli/reference'],
					details: [
						'- `idx` is a CLI; `idx-mcp` is an MCP server over the same library. Both read the same config, cache and ownership database.',
						'- Output is JSON whenever stdout is not a terminal. Errors are one JSON object on stderr; exit codes: 2 invalid input, 3 not found, 4 upstream unavailable or blocked, 5 unsupported, 6 Cloudflare challenge from idx.co.id (retry later), 1 other.',
						'- A public, read-only idx-mcp is hosted at `https://idx.rasyidanaf.com/mcp` (Streamable HTTP, no sign-in, 60 requests a minute per IP, no Stockbit tools); see `/mcp/setup/`.',
						'- Every page is also available as Markdown by appending `.md` to its path, for example `/agents/install.md`.',
					].join('\n'),
				}),
			],
		}),
	],
});
