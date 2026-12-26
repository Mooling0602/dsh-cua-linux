// The seam only uses this Node built-in. Keeping the contract to the used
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
    from(value: string, encoding?: 'utf8' | 'base64url' | 'hex'): {
      toString(encoding?: 'utf8' | 'base64url' | 'hex'): string
    }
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
