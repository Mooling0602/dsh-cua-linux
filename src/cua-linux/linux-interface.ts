/**
 * Linux-owned tool contract over the installed rc.3 CUA provider.
 *
 * The upstream installer registers one raw `cua` tool and the program bridge
 * for it. Its published schema has no provider extension hook, so this layer
 * wraps exactly those registrations in place: Linux requests get explicit
 * mode/interaction validation and the program facade receives a Linux bridge.
 * Shared package files and non-Linux providers are untouched.
 */
import { Buffer } from 'node:buffer'

const GET_APP = '@linux-cua:getApp:1:'
const CONTROL = '@linux-cua:control:1:'
const PROGRAM = '@linux-cua:program:1:'
const RESULT = '@linux-cua:result:1:'
const MODES = new Set(['current', 'virtual'])
const INTERACTIONS = new Set(['at-spi', 'visual'])

type RecordValue = Record<string, unknown>

function isRecord(value: unknown): value is RecordValue {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
}

/** Report malformed Linux arguments before any consent, driver request or dispatch. */
function violation(method: string, detail: string): Error {
  const error = new Error(`${method} ${detail}`)
  error.name = 'ToolArgsError'
  return error
}

function only(value: RecordValue, allowed: readonly string[], where: string): void {
  const extra = Object.keys(value).filter(key => !allowed.includes(key))
  if (extra.length > 0) throw new Error(`${where}.${extra[0]}: not accepted for these arguments`)
}

function targetOptions(method: string, value: unknown, where = 'params'): { mode: string; interaction: string } {
  if (!isRecord(value)) throw violation(method, `${where} must supply mode and interaction`)
  only(value, ['mode', 'interaction'], where)
  if (!MODES.has(value.mode as string)) throw violation(method, `${where}.mode must be current or virtual`)
  if (!INTERACTIONS.has(value.interaction as string)) {
    throw violation(method, `${where}.interaction must be at-spi or visual`)
  }
  return { mode: value.mode as string, interaction: value.interaction as string }
}

function envelope(prefix: string, value: unknown): string {
  return prefix + Buffer.from(JSON.stringify(value), 'utf8').toString('hex')
}

function programReply(value: unknown): RecordValue {
  return {
    appHandle: RESULT + Buffer.from(JSON.stringify({ value }), 'utf8').toString('base64url'),
    name: '',
    running: true,
  }
}

function decodeProgram(token: string): RecordValue {
  if (!token.startsWith(PROGRAM) || token.length > 32_768) {
    throw new Error('cua-linux program control request is malformed')
  }
  try {
    const value = JSON.parse(Buffer.from(token.slice(PROGRAM.length), 'base64url').toString('utf8')) as unknown
    if (!isRecord(value)) throw new Error('expected an object')
    return value
  } catch (error) {
    throw new Error('cua-linux program control request is malformed', { cause: error })
  }
}

function controlArguments(payload: RecordValue): RecordValue {
  if (typeof payload.appHandle !== 'string' || payload.appHandle.length === 0) {
    throw violation('setInteraction', 'appHandle must be a non-empty string')
  }
  return { appHandle: payload.appHandle }
}

function checkedControl(method: string, params: unknown): RecordValue {
  if (!isRecord(params)) throw violation(method, 'params must be an object')
  const handle = params.appHandle
  if (typeof handle !== 'string' || handle.length === 0) throw violation(method, 'params.appHandle must be a non-empty string')
  if (method === 'setInteraction') {
    only(params, ['appHandle', 'interaction', 'op'], 'params')
    if (!INTERACTIONS.has(params.interaction as string)) {
      throw violation(method, 'params.interaction must be at-spi or visual')
    }
    return { op: 'setInteraction', appHandle: handle, interaction: params.interaction }
  }
  only(params, ['appHandle', 'mode', 'interaction', 'op'], 'params')
  return { op: 'configureLaunch', appHandle: handle, ...targetOptions(method, {
    mode: params.mode,
    interaction: params.interaction,
  }) }
}

/**
 * Wrap all Linux-relevant registrations from one installed rc.3 provider.
 * @param ctx - Provider context, after installCua registered its tools.
 */
export function installLinuxInterface(ctx: any): void {
  const wrappedRaw = new WeakSet<object>()
  const wrappedProgram = new WeakSet<object>()
  const bridgeUrl = new URL('./linux-bridge.js', import.meta.url).href
  const prelude = `if (!globalThis.__dshCuaLinuxWrapped) { const { wrapLinuxCua } = await import(${JSON.stringify(bridgeUrl)}); globalThis.cua = wrapLinuxCua(globalThis.cua); globalThis.__dshCuaLinuxWrapped = true; }\n`

  const linuxParameters = (original: unknown): RecordValue => {
    const schema = JSON.parse(JSON.stringify(original)) as RecordValue
    const branches = schema.oneOf as RecordValue[]
    if (!Array.isArray(branches)) throw new Error('Unexpected rc.3 CUA tool schema: missing oneOf')
    const branchFor = (name: string): RecordValue => {
      const found = branches.find(branch => (branch.properties as RecordValue | undefined)?.method
        && ((branch.properties as RecordValue).method as RecordValue).const === name)
      if (!found) throw new Error(`Unexpected rc.3 CUA tool schema: missing ${name}`)
      return found
    }
    const optionProperties = {
      mode: { type: 'string', enum: ['current', 'virtual'], description: 'Required Linux target environment: the current graphical environment or the project Virtual Screen.' },
      interaction: { type: 'string', enum: ['at-spi', 'visual'], description: 'Required Linux interaction preference. Choose it explicitly; it is never inferred from a display name.' },
    }
    for (const method of ['getApp', 'launchApp']) {
      const params = (branchFor(method).properties as RecordValue).params as RecordValue
      params.properties = { ...params.properties as RecordValue, ...optionProperties }
      params.required = [...new Set([...(params.required as string[]), 'mode', 'interaction'])]
      params.description = method === 'getApp'
        ? 'Linux requires selector, mode and interaction. The driver selects only the named environment and never guesses or silently switches. An installed idle entry may be approved for launch in either environment.'
        : 'Linux requires appHandle, mode and interaction. Launch is supported only for an existing pending application in the handle\'s environment, current or virtual; already-running handles use getApp or setInteraction.'
    }
    branches.push({
      type: 'object',
      properties: {
        method: { type: 'string', const: 'setInteraction' },
        params: {
          type: 'object',
          properties: {
            appHandle: { type: 'string', minLength: 1 },
            interaction: { type: 'string', enum: ['at-spi', 'visual'] },
          },
          required: ['appHandle', 'interaction'],
          additionalProperties: false,
          description: 'Change the interaction preference for a strict live process; Current Desktop visual locators cannot switch in place. No desktop is changed and no action is dispatched; actual switches invalidate old windows, snapshots and coordinates.',
        },
      },
      required: ['method', 'params'],
      additionalProperties: false,
    })
    return schema
  }

  const wrapRaw = (definition: any): void => {
    if (definition === null || typeof definition !== 'object' || wrappedRaw.has(definition)) return
    const originalExecute = definition.execute
    if (typeof originalExecute !== 'function') return
    const sendControl = async (execution: any, payload: RecordValue): Promise<any> => {
      const argumentsValue = controlArguments(payload)
      return originalExecute({
        method: 'listActions',
        params: {
          appHandle: argumentsValue.appHandle,
          snapshotId: 'linux-cua-control',
          elementId: envelope(CONTROL, payload),
        },
      }, execution)
    }
    const execute = async (args: unknown, execution: any): Promise<any> => {
      if (!isRecord(args)) return originalExecute(args, execution)
      const method = args.method
      const params = args.params
      // Calls produced by our program bridge already carry the internal envelope.
      if (method === 'getApp' && isRecord(params) && typeof params.selector === 'string'
        && params.selector.startsWith(PROGRAM)) {
        only(params, ['selector'], 'getApp params')
        const payload = decodeProgram(params.selector)
        if (payload.op === 'setInteraction') {
          only(payload, ['op', 'appHandle', 'interaction'], 'setInteraction request')
          const expected = checkedControl('setInteraction', payload)
          return programReply(await sendControl(execution, expected))
        }
        if (payload.op === 'launch') {
          only(payload, ['op', 'appHandle', 'mode', 'interaction'], 'launch request')
          const expected = checkedControl('launchApp', payload)
          await sendControl(execution, {
            op: 'configureLaunch',
            appHandle: payload.appHandle,
            ...targetOptions('launchApp', { mode: payload.mode, interaction: payload.interaction }),
          })
          const launched = await originalExecute({ method: 'launchApp', params: { appHandle: expected.appHandle } }, execution)
          return programReply(launched)
        }
        throw new Error('cua-linux program control operation is unknown')
      }
      if (method === 'getApp') {
        if (!isRecord(params)) throw violation('getApp', 'params must be an object')
        if (typeof params.selector !== 'string' || params.selector.length === 0) {
          throw violation('getApp', 'params.selector must be a non-empty string')
        }
        if (params.selector.startsWith(GET_APP) && Object.keys(params).length === 1) {
          return originalExecute(args, execution)
        }
        only(params, ['selector', 'mode', 'interaction'], 'getApp params')
        const selected = targetOptions('getApp', { mode: params.mode, interaction: params.interaction })
        return originalExecute({
          method: 'getApp',
          params: { selector: envelope(GET_APP, { selector: params.selector, ...selected }) },
        }, execution)
      }
      if (method === 'launchApp') {
        const expected = checkedControl('launchApp', params)
        await sendControl(execution, expected)
        return originalExecute({ method: 'launchApp', params: { appHandle: expected.appHandle } }, execution)
      }
      if (method === 'setInteraction') {
        return sendControl(execution, checkedControl('setInteraction', params))
      }
      return originalExecute(args, execution)
    }
    definition.parameters = linuxParameters(definition.parameters)
    if (typeof definition.description === 'string' && !definition.description.includes('setInteraction')) {
      definition.description += ' Linux requires explicit mode and interaction on getApp and launchApp; installed idle entries can be launched in the selected mode after consent, while strict live applications can use setInteraction. Current Desktop visual locators require a fresh explicit getApp instead of in-place switching. Programs use app.setInteraction(interaction).'
    }
    definition.execute = execute
    wrappedRaw.add(definition)
  }

  const wrapProgram = (definition: any): void => {
    if (definition === null || typeof definition !== 'object' || wrappedProgram.has(definition)
      || definition.name !== 'cua_run_code') return
    const originalExecute = definition.execute
    if (typeof originalExecute !== 'function') return
    definition.execute = async (args: unknown, execution: any): Promise<any> => {
      if (isRecord(args) && typeof args.code === 'string') {
        return originalExecute({ ...args, code: prelude + args.code }, execution)
      }
      return originalExecute(args, execution)
    }
    wrappedProgram.add(definition)
  }

  const sweep = (): void => {
    const scopes: unknown[] = [undefined]
    try {
      if (ctx.get('agents') !== undefined) scopes.push(...ctx.agents.list())
    } catch { /* Agent scope updates are best-effort; tools/change retries. */ }
    for (const scope of scopes) {
      for (const name of ['cua', 'cua_run_code']) {
        try {
          const definition = scope === undefined ? ctx.tools.get(name) : ctx.tools.get(name, scope)
          if (definition !== undefined) {
            if (name === 'cua') wrapRaw(definition)
            else wrapProgram(definition)
          }
        } catch { /* A temporarily ambiguous registry is retried on its next change. */ }
      }
    }
  }
  // Program and PTC-root topologies keep the operation binding in a private
  // PtcToolRegistry that they include in each agent's tools root. Capture that
  // live registry at inclusion time so tools.cua resolves our wrapped object.
  // The registration itself keeps its original identity (declared steps stay
  // valid); only its schema and execute implementation are wrapped in place.
  const toolsService = ctx.tools
  const included = Symbol.for('dsh-cua-linux.include-wrapped')
  if (toolsService !== null && typeof toolsService === 'object' && !(toolsService as any)[included]) {
    const originalInclude = toolsService.include
    if (typeof originalInclude === 'function') {
      const hadOwnInclude = Object.hasOwn(toolsService, 'include')
      Object.defineProperty(toolsService, included, { value: true, configurable: true })
      const wrappedInclude = function (this: any, source: any): any {
        const dispose = originalInclude.call(this, source)
        const absorb = (registry: any): void => {
          try {
            for (const definition of registry.bindings?.() ?? []) {
              if (definition.name === 'cua') wrapRaw(definition)
            }
            for (const agent of ctx.get('agents')?.list() ?? []) {
              for (const definition of registry.bindings?.(agent) ?? []) {
                if (definition.name === 'cua') wrapRaw(definition)
              }
            }
            const program = registry.get?.('cua_run_code')
            if (program !== undefined) wrapProgram(program)
          } catch { /* Non-CUA registries and transitional scopes are ignored. */ }
        }
        absorb(source)
        return dispose
      }
      toolsService.include = wrappedInclude
      ctx.effect(() => () => {
        // Do not leave another provider's tools registrations wrapped after this Linux provider unloads.
        if (toolsService.include === wrappedInclude) {
          if (hadOwnInclude) toolsService.include = originalInclude
          else delete toolsService.include
          delete toolsService[included]
        }
      }, 'cua-linux.include-wrapper')
    }
  }
  ctx.on('tools/change', sweep)
  ctx.on('agent/created', () => { queueMicrotask(sweep) })
  sweep()
}
