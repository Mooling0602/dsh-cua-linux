import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { existsSync, readdirSync } from 'node:fs'
import { createInterface } from 'node:readline'
import { createRequire } from 'node:module'
import { join } from 'node:path'

const dir = process.argv[2]
const local = createRequire(join(dir, 'package.json'))
const pkg = local('./package.json')
const peer = '@deepseek-ai/dsh-cua'
const shared = local(`${peer}/package.json`)
assert.equal(pkg.version, '0.4.1-alpha.1')
assert.equal(pkg.engines?.dsh, `^${pkg.version}`)
assert.equal(pkg.dependencies[peer], pkg.version)
assert.equal(shared.version, pkg.version)
assert.equal(pkg.dependencies['@deepseek-ai/schemastery'], shared.dependencies['@deepseek-ai/schemastery'])
assert.equal(pkg.peerDependencies['@deepseek-ai/cordis'], shared.peerDependencies['@deepseek-ai/cordis'])
for (const [name, version] of Object.entries(pkg.peerDependencies)) {
  if (name.startsWith('@deepseek-ai/dsh-')) {
    assert.equal(version, pkg.dependencies[peer], `${name}: Host version differs from the shared CUA dependency`)
    assert.equal(local(`${name}/package.json`).version, version, `${name}: unexpected installed Host version`)
  }
}
const plugin = await import(local.resolve(pkg.name))
assert.equal(plugin.name, 'cua-linux')
assert.equal(existsSync(join(dir, 'skills')), false)
assert.equal('dshLinux' in pkg, false)
assert.deepEqual(plugin.inject, ['computerUse', 'tools', 'systemPrompt', 'subprocess', 'agents'])
const defaults = plugin.Config({})
assert.equal(defaults.agentPreset, 'ptc')
assert.equal(defaults.offerSkill, true)
assert.equal(defaults.progressiveDisclosure, true)
assert.equal(defaults.simulateUserInput, false)
assert.equal(defaults.requireSystemInputApproval, true)
assert.equal(defaults.approvalTimeoutMs, 30_000)
assert.equal(defaults.blockSystemInput, undefined)
assert.equal(plugin.Config({ simulateUserInput: true }).simulateUserInput, true)
assert.equal(plugin.Config({ offerSkill: false }).offerSkill, false)
assert.equal(plugin.Config({ progressiveDisclosure: false }).progressiveDisclosure, false)
assert(!('capture' in plugin.Config.dict))
assert.equal(defaults.screenshotTimeoutMs, 30_000)
assert.equal(plugin.Config({ screenshotTimeoutMs: 7500 }).screenshotTimeoutMs, 7500)
assert.equal(defaults.indicator, true)
assert(!('preview' in plugin.Config.dict))
assert.equal(defaults.saveScreenCaptureAuthorization.get(), false)
assert.equal(plugin.Config({ saveScreenCaptureAuthorization: true }).saveScreenCaptureAuthorization.get(), true)
assert(!('virtualScreen' in plugin.Config.dict))
for (const bad of [{ screenshotTimeoutMs: 0 }, { indicator: 'off' },
  { saveScreenCaptureAuthorization: 'yes' }, { simulateUserInput: 'yes' }, { progressiveDisclosure: 'yes' }]) {
  assert.throws(() => plugin.Config(bad))
}
const localeResources = {
  en: {
    title: 'Linux computer use backend',
    description: 'Provides native Linux application and window objects to the computer use service.',
    preference: {
      title: 'Save screen capture authorization',
      description: 'Allow DeepSeek Harness to reuse screen-capture authentication tokens for agents and let agents perform later visual operations without asking for permission to read screen content again.',
    },
  },
  zh: {
    title: 'Linux 自动电脑操作后端',
    description: '为自动电脑操作服务提供 Linux 原生应用与窗口对象。',
    preference: {
      title: '保存屏幕捕获授权',
      description: '允许 DeepSeek Harness 为智能体复用屏幕捕获的认证令牌，并允许智能体后续执行视觉操作时无需再次请求读取屏幕内容。',
    },
  },
  ja: {
    title: 'Linux Computer Use バックエンド',
    description: 'Computer Use サービスに Linux ネイティブのアプリケーションおよびウィンドウオブジェクトを提供します。',
    preference: {
      title: '画面キャプチャの認証を保存',
      description: 'DeepSeek Harness がエージェント向けに画面キャプチャの認証トークンを再利用し、エージェントが後続の視覚操作で画面内容の読み取り許可を再度求めずに実行できるようにします。',
    },
  },
  es: {
    title: 'Backend de uso de la computadora para Linux',
    description: 'Proporciona objetos nativos de aplicaciones y ventanas de Linux al servicio de uso de la computadora.',
    preference: {
      title: 'Guardar autorización de captura de pantalla',
      description: 'Permite que DeepSeek Harness reutilice tokens de autenticación de captura de pantalla para los agentes y que estos realicen operaciones visuales posteriores sin solicitar de nuevo permiso para leer el contenido de la pantalla.',
    },
  },
  fr: {
    title: 'Backend d’utilisation de l’ordinateur pour Linux',
    description: 'Fournit des objets natifs d’applications et de fenêtres Linux au service d’utilisation de l’ordinateur.',
    preference: {
      title: 'Enregistrer l’autorisation de capture d’écran',
      description: 'Permet à DeepSeek Harness de réutiliser les jetons d’authentification de capture d’écran au nom des agents, afin qu’ils puissent effectuer des opérations visuelles ultérieures sans qu’il soit de nouveau demandé l’autorisation de lire le contenu de l’écran.',
    },
  },
  de: {
    title: 'Linux-Backend für die Computernutzung',
    description: 'Stellt dem Dienst für Computernutzung native Linux-Anwendungs- und Fensterobjekte bereit.',
    preference: {
      title: 'Autorisierung zur Bildschirmaufnahme speichern',
      description: 'Ermöglicht DeepSeek Harness, Authentifizierungstoken für Bildschirmaufnahmen für Agenten wiederzuverwenden, sodass Agenten spätere visuelle Vorgänge ausführen können, ohne erneut die Erlaubnis zum Lesen von Bildschirminhalten anzufordern.',
    },
  },
  ru: {
    title: 'Бэкенд Computer Use для Linux',
    description: 'Предоставляет сервису Computer Use нативные объекты приложений и окон Linux.',
    preference: {
      title: 'Сохранять авторизацию захвата экрана',
      description: 'Позволяет DeepSeek Harness повторно использовать для агентов токены аутентификации захвата экрана и даёт агентам возможность выполнять последующие визуальные операции без повторного запроса разрешения на чтение содержимого экрана.',
    },
  },
  pt: {
    title: 'Backend de uso do computador para Linux',
    description: 'Fornece objetos nativos de aplicativos e janelas do Linux ao serviço de uso do computador.',
    preference: {
      title: 'Salvar autorização de captura de tela',
      description: 'Permite que o DeepSeek Harness reutilize tokens de autenticação de captura de tela para os agentes e que eles realizem operações visuais posteriores sem solicitar novamente permissão para ler o conteúdo da tela.',
    },
  },
}
assert.deepEqual(
  readdirSync(join(dir, 'locale')).filter(name => name.endsWith('.json')).sort(),
  Object.keys(localeResources).sort().map(locale => `${locale}.json`),
  'The package must export exactly the eight supported locale resources',
)
for (const [locale, expected] of Object.entries(localeResources)) {
  const resource = local(`${pkg.name}/locale/${locale}.json`)
  assert.deepEqual(resource, {
    meta: { title: expected.title, description: expected.description },
    settings: { saveScreenCaptureAuthorization: expected.preference },
  }, `${locale}: locale copy drifted from the user-facing contract`)
}
assert(!existsSync(join(dir, 'dsh-computer-use-linux')),
  'The Linux backend must not install a separate skill file named for itself')

// No desktop, implicit session bus or permission prompt in an install check.
const input = [
  ['permissionStatus', {}], ['getCapabilities', {}], ['listWindows', { appHandle: 'unowned' }],
  ['screenshot', {}], ['click', { x: 0, y: 0 }], ['pressKey', { key: 'a' }],
]
const check = spawn(join(dir, 'bin/dsh-cua-atspi'), [], {
  stdio: ['pipe', 'pipe', 'inherit'], timeout: 5000, env: { DBUS_SESSION_BUS_ADDRESS: 'unix:path=/dev/null' },
})
const lines = createInterface({ input: check.stdout })[Symbol.asyncIterator]()
const replies = []
try {
  const { indicator, saveScreenCaptureAuthorization, axTimeoutMs, maxResponseBytes, screenshotTimeoutMs } = defaults
  check.stdin.write(JSON.stringify({ type: 'hello', protocol: 1, config: {
    indicator, saveScreenCaptureAuthorization: saveScreenCaptureAuthorization.get(), axTimeoutMs, maxResponseBytes, screenshotTimeoutMs,
  } }) + '\n')
  for (const [method, params] of input) {
    check.stdin.write(JSON.stringify({ id: method, method, params }) + '\n')
    const reply = JSON.parse((await lines.next()).value)
    assert.equal(reply.id, method)
    replies.push(reply)
  }
} finally { check.stdin.end() }
const [status, caps, invalid, screenshot, point, key] = replies
assert.deepEqual(status.result, {
  platform: 'linux', helper: { name: 'AT-SPI' }, accessibility: false, screenRecording: false,
  monitorCapture: false, windowCapture: false, systemInput: false,
})
assert.equal(caps.result.permissions.accessibility, false)
assert.equal(caps.result.permissions.systemInput, undefined)
assert.equal(invalid.error.code, 'APP_ACCESS_REQUIRED')
assert.equal(screenshot.error.code, 'APP_ACCESS_REQUIRED')
assert.equal(point.error.code, 'APP_ACCESS_REQUIRED')
// Input is routed through a selected application, so the handle is checked first.
assert.equal(key.error.code, 'APP_ACCESS_REQUIRED')
