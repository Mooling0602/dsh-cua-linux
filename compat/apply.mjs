// Run once on a fresh, writable Desktop copy, before linking the UI and provider.
import { execFileSync } from 'node:child_process'
import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { patchPermissions } from './permissions.mjs'
import { patchTypeText } from './type-text.mjs'

export function patchCua(dir) {
  const pkg = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'))
  if (pkg.name !== '@deepseek-ai/dsh-cua' || pkg.version !== '0.3.0-rc.1') {
    throw new Error(`Review Linux CUA compatibility for ${pkg.name}@${pkg.version}`)
  }

  // Both patches edit index.js. Compose in memory and check every anchor and
  // generated module before writing anything to the package.
  const outputs = new Map()
  function edit(file, transform) {
    const path = join(dir, 'lib', file)
    outputs.set(path, transform(outputs.get(path) ?? readFileSync(path, 'utf8')))
  }
  patchPermissions(edit)
  patchTypeText(edit)
  for (const [path, output] of outputs) {
    if (path.endsWith('.js')) execFileSync(process.execPath, ['--input-type=module', '--check'], { input: output })
  }
  for (const [path, output] of outputs) writeFileSync(path, output)
}

if (import.meta.main) patchCua(process.argv[2])
