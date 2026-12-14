// The Linux helper reports AT-SPI availability, not a macOS TCC grant. Extend
// only the permission result union, never application grants or action inputs.

function replace(source, anchor, value, expected = 1) {
  const parts = source.split(anchor)
  if (parts.length !== expected + 1) {
    throw new Error(`desktop: CUA permissions: expected ${expected} occurrences of ${anchor}, found ${parts.length - 1}`)
  }
  return parts.join(value)
}

function linuxSchema(z) {
  return `${z}.object({platform:${z}.literal("linux"),accessibility:${z}.boolean(),` +
    `screenRecording:${z}.boolean(),helper:${z}.object({name:${z}.literal("AT-SPI")})})`
}

const linuxJSON = JSON.stringify({
  type: 'object', properties: {
    platform: { type: 'string', const: 'linux' }, accessibility: { type: 'boolean' },
    screenRecording: { type: 'boolean' },
    helper: { type: 'object', properties: { name: { type: 'string', const: 'AT-SPI' } }, required: ['name'] },
  }, required: ['platform', 'accessibility', 'screenRecording', 'helper'],
})

// Typert generates both systemStatus and requestPermission. Their Zod codecs
// and JSON descriptors ship in each Remote module and inside the Client bundle.
function remote(source, bundled = false) {
  const z = bundled ? 'zod.z' : 'z'
  const schema = bundled ? 'zod.z.object({"platform":zod.z.literal(`darwin`)' : `z.object({\n  'platform': z.literal("darwin")`
  const json = bundled ? '{"type":`object`,"properties":{"platform":{"type":`string`,"const":`darwin`}'
    : '{"type":"object","properties":{"platform":{"type":"string","const":"darwin"}'
  source = replace(source, schema, `${linuxSchema(z)},${schema}`, 2)
  return replace(source, json, `${linuxJSON},${json}`, 2)
}

// The original panel owns refresh on focus, failures, saved applications,
// revocation and preferences. Only replace the platform-specific status card.
const translations = {
  en: ['AT-SPI is available', 'AT-SPI is unavailable', 'Enable accessibility in your Linux desktop session, then retry.', 'Only accessible controls in approved apps are supported. Window capture is unavailable.'],
  zh: ['AT-SPI 无障碍服务可用', 'AT-SPI 无障碍服务不可用', '请在当前 Linux 桌面会话中启用无障碍服务，然后重试。', '仅支持已授权应用通过无障碍接口提供的控件，暂不支持窗口截图。'],
  ja: ['AT-SPI が利用可能です', 'AT-SPI が利用できません', 'Linux デスクトップでアクセシビリティを有効にしてから再試行してください。', '許可したアプリのアクセシブルな要素のみ操作できます。ウィンドウの撮影はできません。'],
  es: ['AT-SPI disponible', 'AT-SPI no disponible', 'Activa la accesibilidad en el escritorio Linux y vuelve a intentarlo.', 'Solo se admiten controles accesibles de aplicaciones autorizadas. No se pueden capturar ventanas.'],
  fr: ['AT-SPI disponible', 'AT-SPI indisponible', 'Activez l’accessibilité sur votre bureau Linux et réessayez.', 'Seuls les contrôles accessibles des applications autorisées sont pris en charge. La capture de fenêtres est indisponible.'],
  de: ['AT-SPI verfügbar', 'AT-SPI nicht verfügbar', 'Aktiviere die Barrierefreiheit auf deinem Linux-Desktop und versuche es erneut.', 'Nur zugängliche Bedienelemente autorisierter Apps werden unterstützt. Fensteraufnahmen sind nicht verfügbar.'],
  ru: ['AT-SPI доступен', 'AT-SPI недоступен', 'Включите специальные возможности рабочего стола Linux и повторите попытку.', 'Поддерживаются только доступные элементы управления разрешённых приложений. Снимки окон недоступны.'],
  pt: ['AT-SPI disponível', 'AT-SPI indisponível', 'Ative a acessibilidade no ambiente Linux e tente novamente.', 'Somente controles acessíveis de aplicativos autorizados são compatíveis. Não é possível capturar janelas.'],
}

const capture = {
  en: 'Single-window capture is available. If prompted, select only the requested window. Allow the system mouse and keyboard in Preferences to click and type.',
  zh: '支持单窗口截图。如出现系统选择器，请只选择所请求的窗口。需要在偏好设置中允许使用系统鼠标和键盘，才能点击和输入。',
  ja: '単一ウィンドウの撮影が可能です。選択画面が出たら対象のウィンドウだけを選んでください。クリックと入力には環境設定でシステムのマウスとキーボードを許可してください。',
  es: 'La captura de una ventana está disponible. Si se solicita, elige solo la ventana indicada. Permite el ratón y el teclado del sistema en Preferencias para hacer clic y escribir.',
  fr: 'La capture d’une fenêtre est disponible. Si demandé, sélectionnez uniquement la fenêtre indiquée. Autorisez la souris et le clavier du système dans les préférences pour cliquer et saisir.',
  de: 'Einzelfensteraufnahme verfügbar. Wähle bei Nachfrage nur das angeforderte Fenster. Erlaube Systemmaus und -tastatur in den Einstellungen, um zu klicken und zu tippen.',
  ru: 'Доступен снимок одного окна. При запросе выбирайте только нужное окно. Разрешите системную мышь и клавиатуру в настройках, чтобы нажимать и вводить текст.',
  pt: 'A captura de uma janela está disponível. Se solicitado, selecione apenas a janela indicada. Permita o mouse e o teclado do sistema nas Preferências para clicar e digitar.',
}

const linuxStatus = `function LinuxStatus({system,error,busy,refresh,t}) {
  const {jsx,jsxs} = react_jsx_runtime;
  const ready = error === null && system.accessibility;
  return jsxs("div", {className:PermissionPanel_module_css_default.permission, children:[
    jsxs("div", {role:"status", children:[
      jsx("strong", {children:error !== null ? t("unknown") : t(ready ? "linuxReady" : "linuxMissing")}),
      jsx("p", {children:t(!ready ? "linuxEnable" : system.screenRecording ? "linuxCapture" : "linuxScope")})
    ]}),
    !ready && error === null && jsx(_deepseek_ai_dsh_client_ui_primitives_client.Button,
      {size:"sm", variant:"outline", disabled:busy, onClick:refresh, children:t("retry")})
  ]});
}`

function panel(source) {
  for (const [lang, [linuxReady, linuxMissing, linuxEnable, linuxScope]] of Object.entries(translations)) {
    const anchor = `const ${lang}={computerUse:`
    const entries = JSON.stringify({ linuxReady, linuxMissing, linuxEnable, linuxScope, linuxCapture: capture[lang] }).slice(1, -1)
    source = replace(source, anchor, `const ${lang}={${entries},computerUse:`)
  }
  source = replace(source, 'function systemReady(system){switch(system.platform){',
    `${linuxStatus}function systemReady(system){switch(system.platform){case "linux":return system.accessibility;`)
  // Keep the original invisible loading skeleton. A failed first observation
  // already has a retry notice; do not show macOS controls underneath it.
  source = replace(source, '(observed!==null||loading)&&', '(mac!==null||loading)&&')
  const card = '(0,react_jsx_runtime.jsx)(`div`,{className:PermissionPanel_module_css_default.card,children:'
  const unknown = 'mac===null?(0,react_jsx_runtime.jsx)(UnknownStatus,{loading,t}):'
  source = replace(source, card + unknown,
    `(observed!==null||loading)&&${card}observed?.platform==="linux"?` +
    `react_jsx_runtime.jsx(LinuxStatus,{system:observed,error:state.system.error,busy,refresh,t}):${unknown}`)
  source = replace(source, 'title:t(state.value?.platform===`windows`?',
    'title:t(state.value?.platform==="linux"&&state.error===null?"linuxMissing":state.value?.platform===`windows`?')
  return replace(source, 'state.value?.platform!==`windows`?`setupBody`:',
    'state.value?.platform==="linux"?"linuxEnable":state.value?.platform!==`windows`?`setupBody`:')
}

export function patchPermissions(edit) {
  const host = 'z.discriminatedUnion("platform", [z.object({\n\tplatform: z.literal("darwin")'
  const patches = {
    'index.js': source => replace(source, host, host.replace('[z.object', `[${linuxSchema('z')},z.object`)),
    'typert.host.js': source => replace(remote(source), 'export type CuaSystemPermissionState = ',
      "export type CuaSystemPermissionState = { platform: 'linux'; accessibility: boolean; screenRecording: boolean; helper: { name: 'AT-SPI' } } | "),
    'typert.remote-client.js': source => remote(source),
    'client.js': source => panel(remote(source, true)),
  }
  for (const [file, patch] of Object.entries(patches)) edit(file, patch)
}
