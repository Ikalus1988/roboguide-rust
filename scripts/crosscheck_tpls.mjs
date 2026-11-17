#!/usr/bin/env node
/**
 * G1.1 crosscheck bridge: find .ls/.tp pairs in a corpus, decompile .tp via the
 * checker's real source (imported, never copied), and emit JSONL for
 * `rgx fmt crosscheck`.
 *
 * Usage:
 *   node scripts/crosscheck_tpls.mjs --corpus <dir> [--tpls <checker src/shared>]
 *        [--limit 300] [--out <file>]
 *
 * Output JSONL per pair:
 *   {ls_path, tp_path, decompiled_ls, meta:{name,instructionCount,positionCount}}
 *
 * The pairing key is (directory, case-insensitive stem). Files whose LS and TP
 * come from different revisions will mismatch - that is data, not a crash.
 */
import { readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join, extname, basename } from 'node:path'
import { pathToFileURL } from 'node:url'

function arg(name, dflt) {
  const i = process.argv.indexOf(`--${name}`)
  return i >= 0 && process.argv[i + 1] ? process.argv[i + 1] : dflt
}

const corpus = arg('corpus')
const tplsDir = arg('tpls', 'D:/ai-robot-backup-checker/src/shared')
const limit = parseInt(arg('limit', '300'), 10)
const outPath = arg('out', '')

if (!corpus) {
  console.error('usage: crosscheck_tpls.mjs --corpus <dir> [--tpls dir] [--limit N] [--out file]')
  process.exit(2)
}

const { tpToLs } = await import(pathToFileURL(join(tplsDir, 'tpLs.js')).href)

// collect pairs (directory + lowercase stem)
const pairs = new Map()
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
    const ext = extname(e.name).toLowerCase()
    if (ext !== '.ls' && ext !== '.tp') continue
    const key = join(dir, basename(e.name, extname(e.name)).toLowerCase())
    const rec = pairs.get(key) || {}
    if (ext === '.ls') rec.ls = p
    else rec.tp = p
    pairs.set(key, rec)
  }
}
walk(corpus)

const out = []
let n = 0
for (const [key, rec] of pairs) {
  if (n >= limit) break
  if (!rec.ls || !rec.tp) continue
  n++
  try {
    const buf = readFileSync(rec.tp)
    const { ls, meta } = tpToLs(new Uint8Array(buf), { note: false })
    out.push(
      JSON.stringify({
        ls_path: rec.ls,
        tp_path: rec.tp,
        decompiled_ls: ls,
        meta: {
          name: meta.name,
          instructionCount: meta.instructionCount,
          positionCount: meta.positionCount,
        },
      }),
    )
  } catch (e) {
    out.push(JSON.stringify({ ls_path: rec.ls, tp_path: rec.tp, error: String(e).slice(0, 200) }))
  }
}

const text = out.join('\n') + '\n'
if (outPath) writeFileSync(outPath, text)
else process.stdout.write(text)
console.error(`pairs=${n} emitted=${out.length}`)
