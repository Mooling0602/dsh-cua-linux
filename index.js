import { fileURLToPath } from 'node:url'
import * as provider from '@deepseek-ai/dsh-experimental-computer-use-cua-driver-mcp'

export const name = 'cua-linux'
export const inject = provider.inject

// Use the packaged executable, never a command from a workspace's PATH.
// Cordis needs an async entry to await the upstream provider's tool discovery.
// The provider owns the exclusive registration and MCP child lifecycle.
export async function apply(ctx) {
  if (process.platform !== 'linux') throw new Error('cua-linux requires a Linux Host')
  const command = fileURLToPath(new URL('./bin/cua-driver', import.meta.url))
  return provider.apply(ctx, provider.Config({
    command, args: ['mcp'], reconnect: { enabled: false },
  }))
}
