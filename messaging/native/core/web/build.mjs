#!/usr/bin/env node
/**
 * The core for a browser: WebAssembly, put in each FOLDER with the worker that runs a second copy of it (uplink_core.js).
 * dart/hook/build.dart builds it for every other system.
 *
 *   node web/build.mjs FOLDER...
 */
import { spawnSync } from 'node:child_process';
import { copyFileSync, statSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const crate = fileURLToPath(new URL('../', import.meta.url));
const target = 'wasm32-unknown-unknown';

/** Builds it, puts it and its worker in each of [folders], and gives its size. */
export function buildCore(folders) {
  const run = (cmd, args) => {
    if (spawnSync(cmd, args, { cwd: crate, stdio: ['ignore', 'inherit', 'inherit'] }).status !== 0) throw new Error(`${cmd} ${args.join(' ')} failed in ${crate}`);
  };
  run('rustup', ['target', 'add', target]);
  run('cargo', ['build', '--quiet', '--release', '--locked', '--lib', '--target', target]);
  const built = join(crate, 'target', target, 'release/uplink_core.wasm');
  for (const folder of folders) {
    copyFileSync(built, join(folder, 'uplink_core.wasm'));
    copyFileSync(join(crate, 'web/uplink_core.js'), join(folder, 'uplink_core.js'));
  }
  return statSync(built).size;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const folders = process.argv.slice(2);
  if (!folders.length) throw new Error('node web/build.mjs FOLDER...');
  console.log(`uplink_core.wasm: ${buildCore(folders)} bytes.`);
}
