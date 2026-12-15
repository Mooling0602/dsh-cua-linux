// The seam only uses these Node built-ins. Keeping the contract to the used
// surface lets TypeScript check it with the Nix compiler alone, without a
// network-installed @types/node tree. Upstream package declarations are
// checked with skipLibCheck because they also refer to Node stream types.

declare module 'node:fs' {
  export function readFileSync(path: string | URL, encoding: 'utf8'): string
}

declare module 'node:url' {
  export function fileURLToPath(url: string | URL): string
}

declare class URL {
  constructor(input: string, base?: string | URL)
}

interface ImportMeta {
  readonly url: string
}

declare const process: {
  readonly platform: string
}
