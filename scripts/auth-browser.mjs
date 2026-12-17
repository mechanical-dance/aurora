//! aurora auth: open music.youtube.com in a scripted Brave window, wait for
//! the session cookie, then store the auth spec in the Keychain + file.
//! Usage: node scripts/auth-browser.mjs [--file <path>]
import { chromium } from 'playwright';
import { execSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';

const args = process.argv.slice(2);
const fileIdx = args.indexOf('--file');
const file = fileIdx >= 0 ? args[fileIdx + 1] : join(homedir(), '.config/aurora/ytm-headers.json');
const brave = '/Applications/Brave Browser.app/Contents/MacOS/Brave Browser';

const browser = await chromium.launch({ executablePath: brave, headless: false });
const context = await browser.newContext();
const page = await context.newPage();
await page.goto('https://music.youtube.com', { waitUntil: 'domcontentloaded' });

console.log('→ Brave opened. Log in with your YouTube Music account, then wait…');

let cookies = [];
const deadline = Date.now() + 5 * 60 * 1000;
while (Date.now() < deadline) {
  cookies = await context.cookies();
  if (cookies.some(c => c.name === '__Secure-3PAPISID')) break;
  await new Promise(r => setTimeout(r, 1000));
}

if (!cookies.some(c => c.name === '__Secure-3PAPISID')) {
  console.error('No __Secure-3PAPISID cookie seen within 5 minutes — aborting.');
  await browser.close();
  process.exit(1);
}

const cookie = cookies.map(c => `${c.name}=${c.value}`).join('; ');
const spec = { cookie, 'x-goog-authuser': '0' };

mkdirSync(dirname(file), { recursive: true });
writeFileSync(file, JSON.stringify(spec, null, 2), { mode: 0o600 });
const json = JSON.stringify(spec);
execSync(`security add-generic-password -U -s aurora -a ytm-auth -w '${json.replace(/'/g, "'\\''")}'`, { stdio: 'inherit' });

console.log(`✓ captured ${cookies.length} cookies → ${file}`);
await browser.close();
