import { createHash } from 'node:crypto'
import { spawnSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const sourceRoot = path.join(root, 'docs', 'diagrams')
const publicRoot = path.join(root, 'docs', 'public', 'diagrams')
const archify = process.env.ARCHIFY_BIN
  ? path.resolve(process.env.ARCHIFY_BIN)
  : path.join(root, '.tools', 'archify', 'archify', 'bin', 'archify.mjs')
const force = process.argv.includes('--force')

if (!existsSync(archify)) {
  throw new Error(`Archify CLI not found: ${archify}. Set ARCHIFY_BIN to a pinned local CLI.`)
}

function collect(directory) {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const target = path.join(directory, entry.name)
    return entry.isDirectory() ? collect(target) : [target]
  })
}

const diagrams = collect(sourceRoot)
  .filter((file) => /\.(?:architecture|workflow|sequence|dataflow|lifecycle|erd|class|tree|timeline|waterfall)\.json$/.test(file))
  .sort()
  .map((source) => {
    const bytes = readFileSync(source)
    const spec = JSON.parse(bytes.toString('utf8'))
    const output = path.resolve(root, spec.meta.output)
    if (!output.startsWith(`${publicRoot}${path.sep}`)) {
      throw new Error(`Refusing output outside ${publicRoot}: ${source}`)
    }
    return {
      source,
      output,
      type: spec.diagram_type,
      quality: spec.meta.quality_profile ?? 'showcase',
      digest: createHash('sha256').update(bytes).digest('hex').slice(0, 12),
    }
  })

if (diagrams.length === 0) throw new Error(`No Archify JSON sources found under ${sourceRoot}`)

const receiptRoot = path.join(root, '.analysis', 'archify-build')
mkdirSync(receiptRoot, { recursive: true })
let svgCount = 0

function run(args, env = process.env) {
  const result = spawnSync(process.execPath, args, {
    cwd: root,
    env,
    encoding: 'utf8',
    maxBuffer: 16 * 1024 * 1024,
  })
  if (result.status !== 0) {
    process.stderr.write(result.stdout ?? '')
    process.stderr.write(result.stderr ?? '')
    throw new Error(`Command failed (${result.status}): ${args.join(' ')}`)
  }
}

mkdirSync(path.join(root, '.analysis'), { recursive: true })
const exportRoot = mkdtempSync(path.join(root, '.analysis', 'archify-export-'))
try {
  for (const diagram of diagrams) {
    const stem = diagram.output.slice(0, -path.extname(diagram.output).length)
    const passed = path.join(receiptRoot, `${diagram.digest}.svg.pass`)
    if (!force && existsSync(passed) && existsSync(`${stem}-light.svg`) && existsSync(`${stem}-dark.svg`)) {
      console.log(`keep ${path.relative(root, stem)} (light + dark SVG)`)
      continue
    }
    const exportedStem = path.join(exportRoot, `${diagram.digest}-${path.basename(stem)}`)
    mkdirSync(path.dirname(diagram.output), { recursive: true })
    rmSync(`${stem}-light.svg`, { force: true })
    rmSync(`${stem}-dark.svg`, { force: true })
    console.log(`export ${path.relative(root, stem)} (light + dark SVG)`)
    run([
      archify,
      'export-svg',
      diagram.type,
      diagram.source,
      exportedStem,
      '--theme',
      'both',
      '--quality',
      diagram.quality,
      '--json',
    ])
    copyFileSync(`${exportedStem}-light.svg`, `${stem}-light.svg`)
    copyFileSync(`${exportedStem}-dark.svg`, `${stem}-dark.svg`)
    writeFileSync(passed, `${diagram.digest}\n`)
    svgCount += 2
  }
} finally {
  // Chrome can briefly retain handles on Windows; temporary files never enter public/.
  try { rmSync(exportRoot, { recursive: true, force: true }) } catch {}
}

for (const diagram of diagrams) {
  rmSync(diagram.output, { force: true })
  rmSync(diagram.output.replace(/\.html$/, '.delivery.json'), { force: true })
}

console.log(`Generated ${svgCount} SVG artifacts; verified ${diagrams.length} sources; interactive HTML is excluded.`)
