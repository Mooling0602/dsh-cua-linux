import { fileURLToPath } from 'node:url'
import Schema from '@deepseek-ai/schemastery'
import {
  installCua,
  type CuaBackend,
  type CuaConfig,
  type CuaStartupCapabilities,
} from '@deepseek-ai/dsh-cua'
import { CuaConfigFields } from '@deepseek-ai/dsh-cua/config'
import { linuxGuidance } from './guidance.js'
import { installLinuxInterface } from './linux-interface.js'
import { createLinuxChannelFactory } from './native-runtime.js'
import { registerLinuxSkills } from './skill.js'

type CuaContext = Parameters<typeof installCua>[0]

export const name = 'cua-linux'
export const inject = ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents']

const virtualScreen = Schema.object({
  width: Schema.number().step(1).min(1).max(16384).default(1280),
  height: Schema.number().step(1).min(1).max(16384).default(720),
})

export interface Config extends CuaConfig {
  indicator: boolean
  preview: boolean
  saveScreenCaptureAuthorization: boolean
  virtualScreen: ReturnType<typeof virtualScreen>
}

export const Config = Schema.object({
  ...CuaConfigFields,
  // The deadline includes the user's time to select a window in the portal.
  screenshotTimeoutMs: CuaConfigFields.screenshotTimeoutMs.default(30_000),
  indicator: Schema.boolean().default(true),
  preview: Schema.boolean().default(true),
  saveScreenCaptureAuthorization: Schema.boolean()
    .description('保存屏幕捕获授权')
    .default(false),
  virtualScreen: virtualScreen.default({}),
}) satisfies Schema<Record<string, unknown>, Config>

const baseMethods = [
  'getCapabilities', 'listApps', 'findApps', 'getApp', 'activate', 'listWindows',
  'getState', 'listActions', 'getActionSchema', 'performAction', 'invoke', 'click',
  'setValue', 'screenshot', 'setInteraction',
]
const inputMethods = ['mouseMove', 'toggleMouse', 'typeText', 'pressKey', 'sendKeyEvent']
const methods = [...baseMethods, ...inputMethods]

const capabilities: CuaStartupCapabilities = {
  platform: 'linux',
  methods,
  appLevelAccessibility: true,
  systemInput: true,
  keyboard: ['app', 'window'],
  browser: false,
  coordinateSpace: 'screenshot-pixels',
}

export function apply(ctx: CuaContext, config: Config): void {
  if (process.platform !== 'linux') throw new Error('cua-linux requires a Linux Host')
  // Validate Linux-only startup limits before installCua registers any tools.
  const createChannel = createLinuxChannelFactory(config)
  if (config.helperPath !== undefined && !config.helperPath.startsWith('/')) {
    throw new Error('Linux CUA helperPath must be absolute')
  }
  installCua(ctx, config, {
    helperPath: config.helperPath ?? fileURLToPath(new URL('../bin/dsh-cua-atspi', import.meta.url)),
    createChannel,
    acceptsPidSelector: true,
    capabilities,
    getGuidance: (kind, systemInput) => linuxGuidance(kind, systemInput, config.offerSkill),
    permissionParameters: (_method, permission) => ({ permission }),
  } satisfies CuaBackend)
  installLinuxInterface(ctx as any)
  if (config.offerSkill) registerLinuxSkills(ctx)
}
