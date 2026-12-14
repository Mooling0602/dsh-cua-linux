// The published bundle duplicates the same protocol into several entry points.
export function patchTypeText(edit) {
  function replace(file, before, after) {
    edit(file, source => {
      const parts = source.split(before)
      if (parts.length !== 2) throw new Error(`${file}: expected one typeText patch site for ${before}`)
      return parts.join(after)
    })
  }

  // Only SystemInputRequest supplies a non-empty input shape. The ordinary
  // Request must still reject the option when the user blocks system input.
  for (const file of ['index.js', 'protocol.js', 'native-schema.js', 'bridge.js', 'api.js']) {
    const start = 'operation("typeText", {\n\t\t\t...app,\n'
    replace(file, start + '\t\t\twindowId:', start + '\t\t\t...input,\n\t\t\twindowId:')
  }
  for (const file of ['bridge.js', 'api.js']) {
    replace(file, 'async typeText(text) {', 'async typeText(text, options) {')
    replace(file, 'return action("typeText", { text });',
      'return action("typeText", { text }, systemInputOptions("typeText", options?.useSystemInput));')
  }
  // Extend capability-dependent guidance and the Host's action event metadata.
  for (const file of ['index.js', 'guidance.js']) {
    replace(file, '\t\t"pressKey",\n\t\t"sendKeyEvent"\n\t]);',
      '\t\t"typeText",\n\t\t"pressKey",\n\t\t"sendKeyEvent"\n\t]);')
  }
  replace('index.js', 'const routedInputMethods = new Set([', 'const routedInputMethods = new Set([\n\t"typeText",')
  replace('types/types.d.ts', 'typeText(text: string):', 'typeText(text: string, options?: CuaSystemInputOptions):')
  // The declarations contain both Request and SystemInputRequest. Scope the
  // change to the latter, just as the runtime schema does.
  const marker = 'export declare const SystemInputRequest:'
  edit('types/protocol.d.ts', source => {
    const parts = source.split(marker)
    if (parts.length !== 2) throw new Error('Unexpected SystemInputRequest declaration')
    const text = 'method: z.ZodLiteral<"typeText">;\n    params: z.ZodObject<{'
    if (parts[1].split(text).length !== 2) throw new Error('Unexpected typeText declaration')
    return parts[0] + marker + parts[1].replace(text, text + '\n        useSystemInput: z.ZodOptional<z.ZodBoolean>;')
  })
}
