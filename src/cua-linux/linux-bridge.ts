/**
 * Program-facing Linux object API. Runs inside the CUA program environment and
 * wraps the shipped rc.3 bridge without modifying its installed files.
 */
import { Buffer } from 'node:buffer'

const GET_APP = '@linux-cua:getApp:1:'
const PROGRAM = '@linux-cua:program:1:'
const RESULT = '@linux-cua:result:1:'
const MODES = new Set(['current', 'virtual'])
const INTERACTIONS = new Set(['at-spi', 'visual'])

function violation(method: string, detail: string): Error {
  const error = new Error(`${method} ${detail}`)
  error.name = 'ToolArgsError'
  return error
}

function encodeHex(value: unknown): string {
  return Buffer.from(JSON.stringify(value), 'utf8').toString('hex')
}

function encodeBase64(value: unknown): string {
  return Buffer.from(JSON.stringify(value), 'utf8').toString('base64url')
}

function decodeBase64(value: string, prefix: string): unknown {
  if (!value.startsWith(prefix)) throw new Error('The cua-linux program bridge returned an unexpected control reply')
  try {
    return JSON.parse(Buffer.from(value.slice(prefix.length), 'base64url').toString('utf8'))
  } catch (error) {
    throw new Error('The cua-linux program bridge returned an invalid control reply', { cause: error })
  }
}

function options(method: string, value: unknown): { mode: string; interaction: string } {
  if (value === null || typeof value !== 'object' || Array.isArray(value)) {
    throw violation(method, 'requires options with explicit mode and interaction')
  }
  const record = value as Record<string, unknown>
  const extra = Object.keys(record).filter(key => key !== 'mode' && key !== 'interaction')
  if (extra.length > 0) throw violation(method, `options.${extra[0]}: not accepted`)
  if (!MODES.has(record.mode as string)) throw violation(method, 'options.mode must be current or virtual')
  if (!INTERACTIONS.has(record.interaction as string)) {
    throw violation(method, 'options.interaction must be at-spi or visual')
  }
  return { mode: record.mode as string, interaction: record.interaction as string }
}

/**
 * Wrap the official rc.3 object facade with the Linux-specific explicit target
 * options and the in-place interaction method.
 * @param originalCua - The `cua` object installed by the official bridge.
 * @returns An object preserving every original method and adding Linux options.
 */
export function wrapLinuxCua(originalCua: any): any {
  if (originalCua === null || typeof originalCua !== 'object') {
    throw new Error('The cua-linux program bridge requires the official cua object')
  }
  const control = async (operation: Record<string, unknown>): Promise<any> => {
    const reply = await originalCua.getApp(PROGRAM + encodeBase64(operation))
    const result = decodeBase64(reply.appHandle, RESULT) as { value: unknown }
    return result.value
  }
  const wrapApp = (app: any, appHandle: string): any => new Proxy(app, {
    get(target, property, receiver) {
      if (property === 'setInteraction') {
        return async (interaction: unknown) => {
          if (!INTERACTIONS.has(interaction as string)) {
            throw violation('setInteraction', 'interaction must be at-spi or visual')
          }
          return control({ op: 'setInteraction', appHandle, interaction })
        }
      }
      if (property === 'launch') {
        return async (value: unknown) => {
          const selected = options('launch', value)
          return control({ op: 'launch', appHandle, ...selected })
        }
      }
      const current = Reflect.get(target, property, target)
      return typeof current === 'function' ? current.bind(target) : current
    },
  })
  return new Proxy(originalCua, {
    get(target, property, receiver) {
      if (property === 'getApp') {
        return async (selector: unknown, value?: unknown) => {
          if (typeof selector !== 'string' || selector.length === 0) {
            throw violation('getApp', 'selector must be a non-empty string')
          }
          const selected = options('getApp', value)
          const app = await target.getApp(GET_APP + encodeHex({ selector, ...selected }))
          return wrapApp(app, app.appHandle)
        }
      }
      const current = Reflect.get(target, property, target)
      return typeof current === 'function' ? current.bind(target) : current
    },
  })
}
