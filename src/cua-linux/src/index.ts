import { isAbsolute } from 'node:path'
import { fileURLToPath } from 'node:url'
import type { Context } from '@deepseek-ai/cordis'
import Schema from '@deepseek-ai/schemastery'
import {
  installCua,
  type CuaConfig,
  type CuaStartupCapabilities,
} from '@deepseek-ai/dsh-cua'
import { CuaConfigFields } from '@deepseek-ai/dsh-cua/config'
import { linuxGuidance } from './guidance.ts'
import { createLinuxChannelFactory } from './native-runtime.ts'

/** Loader identity of the Linux provider. */
export const name = 'cua-linux'
/** Services required by shared CUA execution and the Linux driver. */
export const inject = ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents']

const CAPABILITIES: CuaStartupCapabilities = {
  platform: 'linux',
  methods: [
    'activate', 'click', 'findApps', 'getActionSchema', 'getApp', 'getCapabilities', 'getState',
    'invoke', 'launchApp', 'listActions', 'listApps', 'listWindows', 'mouseMove', 'performAction',
    'pressKey', 'screenshot', 'sendKeyEvent', 'setValue', 'toggleMouse',
  ],
  appLevelAccessibility: true,
  systemInput: true,
  keyboard: ['app', 'window'],
  browser: false,
  coordinateSpace: 'screenshot-pixels',
}

/** Current Desktop settings alongside the shared CUA operation, disclosure and runtime bounds. */
export interface Config extends CuaConfig {
  /** Enables the optional indicator helper. Its failures never change an operation result. */
  indicator: boolean
  /** Allows the driver to keep Portal's opaque restore token for later visual captures. */
  saveScreenCaptureAuthorization: { get(): boolean }
}

/** Validate Linux capture and indicator settings before installing the provider. */
export const Config = Schema.object({
  ...CuaConfigFields,
  // The deadline includes the user's time to select a window in the portal.
  screenshotTimeoutMs: CuaConfigFields.screenshotTimeoutMs.default(30_000),
  indicator: Schema.boolean().default(true),
  saveScreenCaptureAuthorization: Schema.boolean()
    .description('保存屏幕捕获授权')
    .default(false)
    .volatile(),
}) satisfies Schema<Record<string, unknown>, Config>

/**
 * Install the Linux provider through the shared Computer Use executor.
 * @param ctx - Host context with computer-use, subprocess and tool services.
 * @param config - Validated native preparation and operation bounds.
 */
export function apply(ctx: Context, config: Config): void {
  if (process.platform !== 'linux') throw new Error('cua-linux requires a Linux Host')
  if (config.simulateUserInput) {
    throw new Error('cua-linux does not support simulateUserInput')
  }
  // Validate Linux-only startup limits before installCua registers any tools.
  const createChannel = createLinuxChannelFactory(config)
  if (config.helperPath !== undefined && !isAbsolute(config.helperPath)) {
    throw new Error('Linux CUA helperPath must be absolute')
  }
  installCua(ctx, config, {
    helperPath: config.helperPath ?? fileURLToPath(new URL('../bin/dsh-cua-atspi', import.meta.url)),
    createChannel,
    acceptsPidSelector: true,
    capabilities: CAPABILITIES,
    getGuidance: (kind, systemInput) => linuxGuidance(kind, systemInput),
    permissionParameters: (_method, permission) => ({ permission }),
  })
}
