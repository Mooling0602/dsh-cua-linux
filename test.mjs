import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { join } from 'node:path'

const dir = process.argv[2]
const local = createRequire(join(dir, 'package.json'))
const pkg = local('./package.json')
const peer = '@deepseek-ai/dsh-experimental-computer-use-cua-driver-mcp'
assert.equal(local(`${peer}/package.json`).version, pkg.peerDependencies[peer])
const plugin = await import(local.resolve(pkg.name))
assert.equal(plugin.name, 'cua-linux')
assert.deepEqual(plugin.inject, ['computerUse', 'tools'])
assert.equal(plugin.apply.constructor.name, 'AsyncFunction')
for (const locale of ['zh', 'en']) {
  const { meta } = local(`${pkg.name}/locale/${locale}.json`)
  assert.match(meta.title, /Linux/)
  assert.match(meta.description, /Linux/)
}
