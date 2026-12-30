// The seam only uses a few Node built-ins. Keeping the contract to the used
// surface lets TypeScript check it with the Nix compiler alone, without a
// network-installed @types/node tree. Upstream package declarations are
// checked with skipLibCheck because they also refer to Node stream types.

declare module 'node:url' {
  export function fileURLToPath(url: string | URL): string
}

declare module 'node:path' {
  export function isAbsolute(value: string): boolean
}

declare module 'node:buffer' {
  export const Buffer: {
    concat(chunks: readonly Uint8Array[]): Uint8Array
    from(value: string, encoding?: 'utf8' | 'base64url' | 'hex'): Uint8Array & {
      toString(encoding?: 'utf8' | 'base64url' | 'hex'): string
    }
  }
}

declare module 'node:stream' {
  type WriteCallback = (error?: Error | null) => void
  export class Writable {
    constructor(options: { write(frame: Uint8Array, encoding: string, callback: WriteCallback): void })
    write(data: string | Uint8Array, callback?: WriteCallback): boolean
    on(event: 'error', listener: (error: Error) => void): this
    destroy(error?: Error): this
  }
}

declare class URL {
  constructor(input: string, base?: string | URL)
  readonly href: string
}
declare function queueMicrotask(callback: () => void): void

interface ImportMeta {
  readonly url: string
}

declare const process: {
  readonly platform: string
}
