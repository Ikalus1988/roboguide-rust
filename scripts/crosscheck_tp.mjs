#!/usr/bin/env node
/**
 * G1.2 crosscheck bridge (tp-only): decompile every .tp via the checker's
 * tpLs.js (imported, never copied) and emit JSONL for `rgx fmt tpcheck`.
 *
 * Usage:
 *   node scripts/crosscheck_tp.mjs --corpus <dir> [--tpls <checker src/shared>]
 *        [--limit 600] [--out <file>]
 *
 * Output JSONL per .tp:
 *   {tp_path, decompiled_ls, meta:{name,instructionCount,positionCount}}
 *
 * Note: rgx re-parses the .tp binary itself and crosschecks against the
 * decompiled LS - tpLs.js is only the oracle, never a dependency.
 */
import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join, extname } from 'node:path'
import { pathToFileURL } from 'node:url'

function arg(name, dflt) {
  const i = process.argv.indexOf(`--${name}`)
  return i >= 0 && process.argv[i + 1] ? process.argv[i + 1] : dflt
}

const corpus = arg('corpus')
const tplsDir = arg('tpls', 'D:/ai-robot-backup-checker/src/shared')
const limit = parseInt(arg('limit', '600'), 10)
const outPath = arg('out', '')

if (!corpus) {
  console.error('usage: crosscheck_tp.mjs --corpus <dir> [--tpls dir] [--limit N] [--out file]')
  process.exit(2)
}

const { tpToLs } = await import(pathToFileURL(join(tplsDir, 'tpLs.js')).href)

const tps = []
function walk(dir) {
  let entries
  try {
    entries = readdirSync(dir, { withFileTypes: true })
  } catch {
    return
  }
  for (const e of entries) {
    const p = join(dir, e.name)
    if (e.isDirectory()) {
      walk(p)
      continue
    }
    if (extname(e.name).toLowerCase() !== '.tp') continue
    tps.push(p)
  }
}
walk(corpus)

const out = []
let n = 0
for (const tp of tps) {
  if (n >= limit) break
  n++
  try {
    const buf = readFileSync(tp)
    const { ls, meta } = tpToLs(new Uint8Array(buf), { note: false })
    out.push(
      JSON.stringify({
        tp_path: tp,
        decompiled_ls: ls,
        meta: {
          name: meta.name,
          instructionCount: meta.instructionCount,
          positionCount: meta.positionCount,
        },
      }),
    )
  } catch (e) {
    out.push(JSON.stringify({ tp_path: tp, error: String(e).slice(0, 200) }))
  }
}

const text = out.join('\n') + '\n'
if (outPath) writeFileSync(outPath, text)
else process.stdout.write(text)
console.error(`tps=${n} emitted=${out.length}`)
