// Draws the picture at the top of README.md from what `cargo test` said on each system. Every push to main runs it in
// .github/workflows/test.yml, which puts the pictures on the branch readme-status.
//
//   node .github/readme/results.mjs read OUTPUT.txt linux REPORT.json     one system's results, by area
//   node .github/readme/results.mjs draw REPORTS_FOLDER OUT_FOLDER        core.svg, core-mobile.svg and latest.json
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

export const systems = { linux: 'Linux', windows: 'Windows', macos: 'macOS' };

/** What a person would call a part, and the modules of src/ that make it. What isn't named here is the engine. */
export const areas = {
  'Chats': ['chats', 'open_chat', 'open_text', 'list', 'strangers'],
  'Friends': ['friends', 'people', 'signed'],
  'Spaces': ['spaces'],
  'Circles': ['circles', 'clone'],
  'Calls & music': ['talk', 'recording'],
  'Files & pictures': ['shared_files', 'private_files', 'files', 'pictures'],
  'Accounts & devices': ['account', 'me', 'pair'],
  'Network & relays': ['net', 'relays', 'packets'],
  'Encryption & lock': ['crypto', 'locks'],
  'Connected apps': ['linked', 'helpers', 'sign_ins', 'office', 'work'],
  'Texts & alerts': ['texts', 'notices'],
  'Money': ['money'],
  'Assistant & agents': ['assistant', 'agents'],
  'Plugins': ['packs', 'panels'],
  'Recaps & notes': ['recaps', 'notes'],
  'Search & text': ['search', 'text', 'automod'],
  'Settings & looks': ['settings', 'look', 'screen_choices', 'themes', 'start', 'update'],
  'Engine': [],
};
const areaOf = (test) => {
  const module = test.split('::')[0];
  return Object.keys(areas).find((name) => areas[name].includes(module)) ?? 'Engine';
};

/** One system's tests by area. Throws where the lines and cargo's own totals disagree, so no picture says more than the run did. */
export function read(output) {
  const rows = Object.fromEntries(Object.keys(areas).map((name) => [name, { passed: 0, failed: 0 }]));
  const seen = { ok: 0, FAILED: 0 }, said = { ok: 0, FAILED: 0 };
  let ended = false;
  for (const line of output.split(/\r?\n/)) {
    const total = /^test result: \w+\. (\d+) passed; (\d+) failed;/.exec(line);
    if (total) {
      ended = true;
      said.ok += +total[1];
      said.FAILED += +total[2];
      continue;
    }
    const test = /^test (\S+)(?: - .*)? \.\.\. (ok|FAILED)$/.exec(line);
    if (!test) continue;
    seen[test[2]]++;
    rows[areaOf(test[1])][test[2] === 'ok' ? 'passed' : 'failed']++;
  }
  if (!ended) throw Error('The tests did not run to their end');
  if (seen.ok !== said.ok || seen.FAILED !== said.FAILED) throw Error(`Read ${seen.ok} passed and ${seen.FAILED} failed, cargo said ${said.ok} and ${said.FAILED}`);
  return rows;
}

const colors = { passed: '#68edcc', failed: '#ff94a8', missing: '#8d89b8' };
const number = (n) => n.toLocaleString('en-US');

export function draw({ results, ended, sha }, background, narrow = false) {
  if (!/^data:image\/webp;base64,[a-zA-Z0-9+/]+=*$/.test(background)) throw Error('Expected a WebP picture');
  if (!/^[a-f0-9]{40}$/.test(sha)) throw Error('Expected a commit');
  const names = Object.keys(areas), there = Object.keys(systems).filter((s) => results[s]);
  const sum = (key, of = names) => Math.max(0, ...there.map((s) => of.reduce((n, a) => n + results[s][a][key], 0)));
  const passed = sum('passed'), failed = sum('failed'), missing = Object.keys(systems).filter((s) => !results[s]);
  const says = failed ? `${number(failed)} failed` : missing.length ? `${missing.length} of 3 systems without a result` : `${number(passed)} passed`;
  const color = failed ? colors.failed : missing.length ? colors.missing : colors.passed;
  const date = new Date(ended).toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: 'numeric', timeZone: 'UTC' });

  const W = narrow ? 665 : 1100, H = narrow ? 762 : 753, columns = narrow ? 2 : 3, lines = names.length / columns;
  const left = narrow ? 30 : 62, top = narrow ? 311 : 459, gap = 10, high = narrow ? 47 : 41;
  const wide = (W - left * 2 - gap * (columns - 1)) / columns;
  const text = (x, y, words, size, fill = '#f2f6ff', anchor = 'start', weight = 700) =>
    `<text x="${x}" y="${y}" font-size="${size}" font-weight="${weight}" fill="${fill}" text-anchor="${anchor}">${words.replaceAll('&', '&amp;')}</text>`;
  const rows = names.map((name, i) => {
    const x = left + (wide + gap) * Math.floor(i / lines), y = top + high * (i % lines), r = high - 6, mid = r / 2 + 6;
    const marks = Object.keys(systems).map((s, k) => {
      const one = results[s]?.[name], state = !one ? 'missing' : one.failed ? 'failed' : 'passed';
      return `<circle cx="${wide - 90 + k * 14}" cy="${r / 2}" r="4.5" fill="${colors[state]}"/>`;
    });
    const broken = sum('failed', [name]);
    return `<g transform="translate(${x} ${y})"><rect width="${wide}" height="${r}" rx="9" fill="#f0f3ff" fill-opacity=".075"/>${text(13, mid, name, 17)}${marks.join('')}${text(wide - 12, mid, number(sum('passed', [name]) + broken), 17, broken ? colors.failed : '#d8def8', 'end')}</g>`;
  });
  const title = `Core tests · ${says} · ${Object.values(systems).join(', ')} · ${date} · ${sha.slice(0, 7)}`;
  const head = narrow
    ? [text(left, 269, 'Core tests', 23), text(left, 293, `${date} · ${sha.slice(0, 7)}`, 16, '#d3cdf2', 'start', 500), text(W - left, 269, says, 21, color, 'end'), text(W - left, 293, 'Linux · Windows · macOS', 16, '#d3cdf2', 'end', 500)]
    : [text(left, 419, 'Core tests', 24), text(left, 442, `${date} · ${sha.slice(0, 7)}`, 16, '#d3cdf2', 'start', 500), text(W - left, 419, says, 22, color, 'end'), text(W - left, 442, 'Linux · Windows · macOS', 16, '#d3cdf2', 'end', 500)];
  return `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="${W * 2}" height="${H * 2}" viewBox="0 0 ${W} ${H}" font-family="Inter,Arial,sans-serif">
<title>Uplink's core. ${title}</title>
<image width="${W}" height="${H}" xlink:href="${background}"/>
${head.join('\n')}
${rows.join('\n')}
</svg>\n`;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [what, from, to, file] = process.argv.slice(2);
  if (what === 'read' && Object.hasOwn(systems, to ?? '') && file) {
    writeFileSync(file, JSON.stringify(read(readFileSync(from, 'utf8'))));
  } else if (what === 'draw' && to) {
    const results = {};
    for (const s of Object.keys(systems)) {
      const path = join(from, `${s}.json`);
      if (existsSync(path)) results[s] = JSON.parse(readFileSync(path, 'utf8'));
    }
    if (!Object.keys(results).length) throw Error('No system has a result');
    const report = { sha: process.env.GITHUB_SHA, run: process.env.GITHUB_RUN_ID, ended: new Date().toISOString(), results };
    mkdirSync(to, { recursive: true });
    for (const [art, out, narrow] of [['wide', 'core.svg', false], ['narrow', 'core-mobile.svg', true]]) {
      const picture = readFileSync(new URL(`art/${art}.webp`, import.meta.url)).toString('base64');
      writeFileSync(join(to, out), draw(report, `data:image/webp;base64,${picture}`, narrow));
    }
    writeFileSync(join(to, 'latest.json'), JSON.stringify(report, null, 2) + '\n');
  } else {
    console.error('node .github/readme/results.mjs read OUTPUT.txt SYSTEM REPORT.json | draw REPORTS_FOLDER OUT_FOLDER');
    process.exit(64);
  }
}
