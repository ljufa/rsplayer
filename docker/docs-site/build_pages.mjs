// Writes one HTML file per docs page, so every page has its own URL, title, description and
// readable content without JavaScript (search engines, link previews). In the browser docsify
// takes over and renders the page from the .md file as before.
//   node build_pages.mjs <docs dir>
import { readFileSync, writeFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { marked } from 'marked';

const dir = process.argv[2];
const origin = 'https://docs.rsplayer.de';

// [title, description] for search results. A page not listed here gets its first heading.
const meta = {
  '/': ['RSPlayer documentation: self-hosted music player', 'Documentation for RSPlayer, the open-source music player written in Rust for Raspberry Pi, NAS, home servers, desktop and Android.'],
  '/installation': ['Install RSPlayer on Raspberry Pi, Linux, Windows, macOS, Android', 'How to install RSPlayer: script and packages for Raspberry Pi and Linux, Docker, Snap, Flatpak, Windows installer, macOS DMG and Android APK.'],
  '/configuration': ['Configuration', 'RSPlayer settings explained: audio output, volume control, equalizer and loudness normalization, music library, network and hardware.'],
  '/usage': ['Usage guide', 'How to use the RSPlayer web interface: player, queue, playlists, library, internet radio, podcasts, lyrics and keyboard shortcuts.'],
  '/multiroom': ['Multiroom audio setup', 'Play the same music in sync on several Raspberry Pis and computers with RSPlayer. No cloud, no Snapcast, no extra software.'],
  '/remote_library': ['Play music from S3 storage', 'Play a music library stored on S3-compatible storage such as Backblaze B2, Cloudflare R2, MinIO or Garage with RSPlayer.'],
  '/subsonic': ['Subsonic API', 'Use Subsonic apps such as Symfonium, DSub and Feishin to browse and stream your RSPlayer music library.'],
  '/plugins': ['Plugins and Spotify Connect', 'Install and manage RSPlayer plugins, such as Spotify Connect.'],
  '/bluetooth': ['Bluetooth input: use RSPlayer as a Bluetooth speaker', 'Play from a phone to a Raspberry Pi or Linux server with RSPlayer over Bluetooth. Requirements, codecs, settings and fixes.'],
  '/troubleshooting': ['Troubleshooting', 'Fixes for common RSPlayer problems, and the commands to get logs and check the audio device.'],
  '/build': ['Build from source', 'Build RSPlayer from source on Linux, macOS and Windows, including cross-compilation for ARM and RISC-V.'],
  '/architecture': ['Backend architecture', 'How the RSPlayer backend is put together: crates, commands and events, audio pipeline and storage.'],
  '/multiroom_architecture': ['Multiroom architecture', 'Internals of RSPlayer multiroom sync: code layout, wire protocol and timing model.'],
  '/plugins_architecture': ['Plugins architecture', 'Design of the RSPlayer plugin system: protocol, Rust SDK and plugin host.'],
  '/release_notes': ['Release notes', 'What is new in each RSPlayer release.'],
  '/feature_parity': ['RSPlayer vs Volumio, moOde, Roon, MPD, Navidrome, Lyrion', 'Feature comparison of RSPlayer with Volumio, moOde, Roon, MPD, Navidrome, Lyrion (LMS), Daphile and piCorePlayer.'],
  '/disclaimer': ['Disclaimer', 'Disclaimer and safe use of RSPlayer with audio equipment.'],
};

const escape = (s) => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
const swap = (html, from, to) => {
  if (html.split(from).length !== 2) throw new Error(`docs/index.html must contain exactly once: ${from}`);
  return html.replace(from, () => to);
};
// Same targets as docsify's links: page.md#part and page.md?id=part become /page?id=part
const links = (html) => html.replace(/href="\/?([\w-]+)\.md(?:(?:#|\?id=)([^"]*))?"/g,
  (_, page, id) => `href="/${page === 'README' ? '' : page}${id ? `?id=${id}` : ''}"`);

const template = readFileSync(join(dir, 'index.html'), 'utf8');
const sidebar = links(marked.parse(readFileSync(join(dir, '_sidebar.md'), 'utf8')));
const pages = {};
for (const file of readdirSync(dir).filter((f) => f.endsWith('.md') && !f.startsWith('_')).sort()) {
  const path = file === 'README.md' ? '/' : `/${file.slice(0, -3)}`;
  const markdown = readFileSync(join(dir, file), 'utf8');
  const [title, description] = meta[path] ?? [markdown.match(/^# (.+)$/m)?.[1] ?? path.slice(1), ''];
  pages[path] = { markdown, description, title: path === '/' ? title : `${title} | RSPlayer docs` };
}

// Titles for navigation inside the browser, used by the plugin in docs/index.html
const titles = JSON.stringify(Object.fromEntries(Object.entries(pages).map(([p, v]) => [p, [v.title, v.description]]))).replace(/</g, '\\u003c');

for (const [path, { markdown, title, description }] of Object.entries(pages)) {
  const url = origin + path;
  const content = links(marked.parse(markdown.replace(/^[?!]> ?/gm, '> ')));
  let html = swap(template, '<title>RSPlayer</title>', [
    `<title>${escape(title)}</title>`,
    `<meta name="description" content="${escape(description)}">`,
    `<meta property="og:site_name" content="RSPlayer">`,
    `<meta property="og:title" content="${escape(title)}">`,
    `<meta property="og:description" content="${escape(description)}">`,
    `<meta property="og:url" content="${url}">`,
    `<meta property="og:image" content="https://rsplayer.de/og.jpg">`,
    `<script>window.docsPages = ${titles};</script>`,
  ].join('\n  '));
  html = swap(html, `<link rel="canonical" href="${origin}/">`, `<link rel="canonical" href="${url}">`);
  html = swap(html, '<div id="app"></div>',
    `<div id="app"><section class="content"><article class="markdown-section">${content}<nav>${sidebar}</nav></article></section></div>`);
  writeFileSync(join(dir, path === '/' ? 'index.html' : `${path.slice(1)}.html`), html);
}

// privacy_policy only says that the page has moved
const urls = Object.keys(pages).filter((p) => p !== '/privacy_policy').map((p) => `  <url><loc>${origin}${p}</loc></url>`);
writeFileSync(join(dir, 'sitemap.xml'), `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${urls.join('\n')}\n</urlset>\n`);
writeFileSync(join(dir, 'robots.txt'), `User-agent: *\nAllow: /\n\nSitemap: ${origin}/sitemap.xml\n`);
console.log(`${Object.keys(pages).length} pages`);
