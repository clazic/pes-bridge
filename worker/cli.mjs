// Claude Code · Codex 의 버전 — 새 버전 확인 · 올리기 · PES 에 알릴 값(POST /mcp/models 의 cli). worker.mjs 가 쓴다. 이 파일이 없으면 올리기만 꺼진다.
//
// 가장 중요한 것: 어떤 길로 실패해도 잘 쓰던 AI 가 없어지거나 버전이 내려가지 않는다. 확신할 수 없는 컴퓨터는 manual — 사람이 올린다.
//   · npm        새 버전을 옆 폴더(node_modules/.pes-<이름>/new)에 따로 깔아 실행 · 인자 · 로그인을 확인한 뒤, 폴더 이름을 바꿔 자리를 맞바꾼다. 받는 동안은 쓰던 것을 건드리지 않는다.
//                npm 은 점으로 시작하는 폴더를 패키지로 보지 않는다.
//   · 공식 설치   쓰던 프로그램을 옆자리(.pes-<이름>)에 보관하고 claude update · codex update 를 돌린다.
//   · 되돌리기    보관한 것을 제자리에 놓기만 한다 — 네트워크 · npm · 새 프로그램을 쓰지 않는다.
//   · 도중에 꺼짐 무엇을 어디서 바꾸는지 먼저 적는다(적어 두는 파일의 doing). 다시 켜지면 recover 가 되돌리고, 그전에는 그 AI 를 띄우지 않는다(stuck).
// 그 밖에 지키는 것
//   · 깔린 방법을 실제 파일 자리로 알아낸다(howInstalled). sudo · 관리자 권한은 쓰지 않는다. Homebrew(다른 프로그램까지 바뀔 수 있다) · 알 수 없는 방법 · 쓸 수 없는 자리는 manual.
//   · 사용자와 회사가 정한 것(업데이트 끄기 · 채널 · npm 의 설치 스크립트 끄기)을 따른다. 있는데 읽지 못하면 manual.
//   · 최신 버전은 하루에 한 번만 묻는다. 올리다 실패하면 같은 버전은 하루 뒤에 다시 하고, 새 버전을 쓸 수 없는 것이 분명하면 그 버전은 다시 하지 않는다.
//   · 로그인 파일은 열지 않는다(AI 의 상태 명령만 부른다).
// 언제 올릴지(일이 없을 때)는 worker.mjs 가 정한다.
import { spawn, execFile } from 'node:child_process'
import { accessSync, constants, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, renameSync, rmdirSync, rmSync, statfsSync, symlinkSync, unlinkSync, writeFileSync } from 'node:fs'
import { cp, rm } from 'node:fs/promises'
import { uptime } from 'node:os'
import { basename, dirname, join } from 'node:path'

const DAY = 24 * 3_600_000
const PKG = { 'claude-code': '@anthropic-ai/claude-code', codex: '@openai/codex' }
const KO = { 'claude-code': 'Claude Code', codex: 'Codex' }
const BIN = { 'claude-code': 'claude', codex: 'codex' }


/** 버전 글자(「2.1.358 (Claude Code)」 · 「codex-cli 0.180.0」 · 「rust-v0.180.0」)에서 번호만. 없으면 '' */
export const verOf = (s) => /\d+\.\d+\.\d+(-[0-9A-Za-z][0-9A-Za-z.]{0,19})?/.exec(String(s ?? ''))?.[0] ?? ''
/** a < b 면 음수, 같으면 0, a > b 면 양수. 꼬리표(-alpha.1)가 붙은 것은 같은 번호의 정식 판보다 앞이다 */
export function cmpVer(a, b) {
  const [x, y] = [a, b].map((v) => v.split('-')[0].split('.').map(Number))
  for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] - y[i]
  return Number(b.includes('-')) - Number(a.includes('-'))
}

/**
 * 깔린 방법 — 실행 파일의 실제 자리로 본다: {how, real, prefix?(npm 전역 폴더), cask? · formula?(Homebrew 이름)}
 *   native: claude 는 ~/.local/share/claude/versions/<버전>(Windows 는 ~/.local/bin/claude.exe), codex 는 …/packages/standalone/releases/<버전>/…
 *   npm: <prefix>/lib/node_modules/<패키지>(Windows 는 <prefix>\<이름>.cmd 옆의 node_modules\<패키지>)
 */
export function howInstalled(engine, bin, { home, win = process.platform === 'win32' }) {
  let real = bin
  try { real = realpathSync(bin) } catch {}
  const n = (p) => (win ? p.replace(/\\/g, '/').toLowerCase() : p)
  const r = n(real), pkg = PKG[engine]
  const brew = /\/(Caskroom|Cellar)\/([^/]+)\//.exec(real)
  if (brew) return { how: 'brew', real, [brew[1] === 'Caskroom' ? 'cask' : 'formula']: brew[2] }
  if (win) {
    if (/\.cmd$/i.test(bin) && existsSync(join(dirname(bin), 'node_modules', ...pkg.split('/'), 'package.json'))) return { how: 'npm', real, prefix: dirname(bin) }
  } else {
    const i = r.indexOf(`/lib/node_modules/${pkg}/`)
    if (i > 0) return { how: 'npm', real, prefix: real.slice(0, i) }
  }
  if (engine === 'claude-code' && (win ? n(bin) === n(join(home, '.local', 'bin', 'claude.exe')) && existsSync(join(home, '.local', 'share', 'claude')) : /\/claude\/versions\/[^/]+$/.test(r))) return { how: 'native', real }
  if (engine === 'codex' && r.includes('/packages/standalone/releases/')) return { how: 'native', real }
  return { how: 'other', real }
}

/** 이 폴더에 실제로 쓸 수 있나 — Windows 의 권한은 물어봐서는 알 수 없어 빈 폴더를 만들었다 지운다 */
const canWrite = (d) => { try { accessSync(d, constants.W_OK); rmdirSync(mkdtempSync(join(d, '.pes-'))); return true } catch { return false } }

// 브리지가 쓰는 인자 — 새 버전의 도움말에서 이것이 없어졌으면 되돌린다. [도움말 명령, 인자들]
const FLAGS = {
  'claude-code': [[['--help'], ['--print', '--mcp-config', '--strict-mcp-config', '--allowedTools', '--tools', '--add-dir', '--restricted', '--model', '--effort', '--output-format', '--input-format', '--verbose', '--include-partial-messages', '--setting-sources']]],
  codex: [[['exec', '--help'], ['--json', '--skip-git-repo-check', '--ignore-user-config', '--ignore-rules', '--disable', '--config', '--model', '--sandbox', '--add-dir', '--cd']], [['sandbox', '--help'], ['--permission-profile']]],
}

// ── 파일 ──
const nap = (ms) => new Promise((r) => setTimeout(r, ms))
const NONE = new Set(['ENOENT', 'ENOTDIR'])
const there = (p) => { try { lstatSync(p); return true } catch (e) { return !NONE.has(e.code) } }
const linkOf = (p) => { try { return readlinkSync(p) } catch { return null } }
/** 파일 · 폴더의 크기(바이트) */
function sizeOf(p) { const s = lstatSync(p); return s.isDirectory() ? readdirSync(p).reduce((n, f) => n + sizeOf(join(p, f)), 0) : s.size }
/** 두 자리에 같은 것이 있나 — 이름 · 크기 · 링크 글로 본다 */
function same(a, b) {
  try {
    const [x, y] = [lstatSync(a), lstatSync(b)]
    if (x.isSymbolicLink() || y.isSymbolicLink()) return linkOf(a) === linkOf(b)
    if (!x.isDirectory()) return y.isFile() && x.size === y.size
    const [l, m] = [readdirSync(a).sort(), readdirSync(b).sort()]
    return y.isDirectory() && l.join('\n') === m.join('\n') && l.every((f) => same(join(a, f), join(b, f)))
  } catch { return false }
}
const freeOf = (d) => { const s = statfsSync(d); return s.bavail * s.bsize }

// ── 사용자 · 회사가 정한 것 ── 설정에는 비밀값이 있을 수 있다 — 아래의 칸만 꺼내 쓰고, 글은 어디에도 남기지 않는다
const BAD = Symbol('있는데 읽지 못함')
const ON = /^(1|true|yes|on)$/i
/** 글 — 없으면 null, 있는데 읽지 못하면 BAD */
const textOf = (f) => { try { return readFileSync(f, 'utf8') } catch (e) { return NONE.has(e.code) ? null : BAD } }
const docOf = (t) => { if (typeof t !== 'string') return t; try { const v = JSON.parse(t.replace(/^\uFEFF/, '')); return v && typeof v === 'object' && !Array.isArray(v) ? v : BAD } catch { return BAD } }
// Windows 의 정책 레지스트리(HKLM · HKCU\SOFTWARE\Policies\ClaudeCode 의 Settings). 글자가 깨지지 않게 base64 로 받는다
const REG = `foreach ($r in 'LocalMachine','CurrentUser') { try { $k = [Microsoft.Win32.Registry]::$r.OpenSubKey('SOFTWARE\\Policies\\ClaudeCode'); $v = if ($k) { $k.GetValue('Settings') }; if ($null -eq $v) { "$r none" } else { "$r " + [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes([string]$v)) } } catch { "$r bad" } }`

/**
 * o: { file(적어 두는 파일), home, off(올리지 않음), bin(engine) → 실행 파일 | null, npm() → npm | null, log, cmdLine · codexIn(worker.mjs 의 것),
 *      win · spawn · fetch · now · free · sys(관리 설정의 자리) — 시험에서 바꾼다 }
 */
export function createCli(o) {
  const win = o.win ?? process.platform === 'win32', mac = !win && process.platform === 'darwin', now = o.now ?? Date.now, get = o.fetch ?? ((...a) => fetch(...a)), sp = o.spawn ?? spawn, free = o.free ?? freeOf
  const sys = { claude: win ? join(process.env.ProgramFiles || 'C:\\Program Files', 'ClaudeCode') : mac ? '/Library/Application Support/ClaudeCode' : '/etc/claude-code', codex: win ? join(process.env.ProgramData || 'C:\\ProgramData', 'OpenAI', 'Codex') : '/etc/codex', prefs: mac ? ['/Library/Managed Preferences', join('/Library/Managed Preferences', basename(o.home))] : [], ...o.sys }
  let mem = docOf(textOf(o.file))
  if (!mem || mem === BAD) mem = {}
  /** 적어 둔다 — 쓰다 꺼져도 앞의 것이 남게 새 파일로 쓰고 이름을 바꾼다. 못 적었으면 false */
  function keep(e, v) {
    mem[e] = { ...mem[e], ...v }
    try { writeFileSync(o.file + '.tmp', JSON.stringify(mem, null, 2) + '\n', { mode: 0o600, flush: true }); renameSync(o.file + '.tmp', o.file); return true } catch { return false }
  }
  let last = null, lastAt = 0, asking = null, active = null // active: 지금 올리는 중인 AI
  const later = {} // 미룬 때(engine → 다시 볼 시각)
  // 로그에 홈 폴더 경로(사용자 이름)와 주소 속 계정을 남기지 않는다
  const homes = [...new Set([o.home, (() => { try { return realpathSync(o.home) } catch { return o.home } })()])].flatMap((h) => [h, h.replace(/\\/g, '/'), h.replace(/\\/g, '\\\\')]).sort((a, b) => b.length - a.length)
  const hide = (t) => homes.reduce((s, h) => s.replace(new RegExp(h.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'gi'), '~'), String(t)).replace(/\/\/[^/@\s]+@/g, '//')
  const log = (s) => o.log(hide(s))
  const told = {}
  const tell = (e, s) => { if (told[e] !== s) { told[e] = s; log(`${KO[e]}: ${s} — 브리지가 새 버전으로 올리지 않아요`) } return null }

  /** 명령 하나 — 던지지 않는다. 시간이 넘으면 자식까지 끈다(slow) */
  function run(bin, args, ms, env = process.env, born) {
    return new Promise((res) => {
      let out = '', err = '', done = false, slow = false, c = null
      const end = (code) => { if (done) return; done = true; clearTimeout(t); res({ code, out, err, slow }) }
      const t = setTimeout(() => {
        slow = true; err += '\n시간이 넘어 멈췄어요'
        if (win) execFile('taskkill', ['/pid', String(c?.pid), '/T', '/F'], { windowsHide: true }, () => {})
        else try { process.kill(-c.pid, 'SIGKILL') } catch {}
        setTimeout(() => end(1), 3000)
      }, ms)
      try {
        const [f, a, x] = o.cmdLine(bin, args, win)
        c = sp(f, a, { env, cwd: o.home, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true, detached: !win, ...x })
        born?.(c.pid) // 띄운 바로 뒤에 번호를 적어 둔다
      } catch (e) { err = String(e?.message ?? e); return end(1) }
      c.stdout.on('data', (d) => { if (out.length < 1 << 20) out += d }); c.stderr.on('data', (d) => { if (err.length < 1 << 20) err += d })
      c.on('error', (e) => { err += String(e?.message ?? e); end(1) }); c.on('close', (code) => end(code ?? 1))
    })
  }
  /** 버전 {v, slow, t: 실행되지 않을 때 나온 글} — 처음 띄울 때 백신 검사로 늦을 수 있어 한 번 더 본다 */
  async function verNow(bin) { let r; for (let i = 0; i < 2; i++) { r = await run(bin, ['--version'], 60_000); const v = verOf(r.out); if (v && !r.code) return { v } } return { v: '', slow: r.slow, t: r.out + r.err } }
  /** 실패한 이유 — npm 은 마지막 줄이 기록 파일 안내라서, 오류 줄에서 고른다 */
  function reason(r) {
    const l = (r.err.trim() || r.out.trim()).split(/\r?\n/).map((x) => x.trim()).filter(Boolean)
    const n = l.filter((x) => /^npm (error|ERR!)/i.test(x)).map((x) => x.replace(/^npm (error|ERR!)\s*/i, '')).filter((x) => x && !/complete log of this run|_logs|^\s*at |^(stack|path|dest|cwd|command)\b/i.test(x))
    return ([...new Set(n)].slice(0, 3).join(' · ') || l.pop() || `끝 코드 ${r.code}`).slice(0, 300)
  }

  /** 사용자와 회사가 정한 것 {off: 업데이트를 꺼 둠, unsure: 있는데 읽지 못함, channel, max: 회사가 허용한 가장 높은 버전} */
  async function policy(e) {
    const env = process.env, plist = async (n) => Promise.all(sys.prefs.map((d) => join(d, n)).map(async (f) => { if (!there(f)) return null; const r = await run('/usr/bin/plutil', ['-convert', 'json', '-o', '-', f], 15_000); return r.code ? BAD : docOf(r.out) }))
    if (e === 'codex') {
      const home = env.CODEX_HOME || join(o.home, '.codex')
      const t = [...['config.toml', 'managed_config.toml'].map((f) => join(home, f)), ...['config.toml', 'managed_config.toml', 'requirements.toml'].map((f) => join(sys.codex, f))].map(textOf)
      for (const p of await plist('com.openai.codex.plist')) t.push(...(p && p !== BAD ? ['config_toml_base64', 'requirements_toml_base64'].map((k) => (p[k] ? Buffer.from(String(p[k]), 'base64').toString('utf8') : null)) : [p]))
      return { off: t.some((x) => typeof x === 'string' && /^\s*check_for_update_on_startup\s*=\s*false\b/m.test(x)), unsure: t.includes(BAD), channel: 'latest', max: '' }
    }
    // 회사: 서버가 준 것(Claude Code 가 적어 둔 사본) · 기기 관리(macOS 프로필 · Windows 정책) · 관리 설정 파일들
    const cached = (d) => { const v = docOf(textOf(join(d, 'remote-settings.json'))); return v && v !== BAD && v.settings && typeof v.settings === 'object' ? v.settings : v }
    const base = env.CLAUDE_CONFIG_DIR || join(o.home, '.claude'), device = await plist('com.anthropic.claudecode.plist')
    if (win) {
      const r = await run('powershell.exe', ['-NoProfile', '-Command', REG], 60_000)
      for (const k of ['LocalMachine', 'CurrentUser']) { const v = new RegExp(`^${k} (\\S+)`, 'm').exec(r.out)?.[1]; device.push(!v || v === 'bad' ? BAD : v === 'none' ? null : docOf(Buffer.from(v, 'base64').toString('utf8'))) }
    }
    let parts = []
    try { parts = readdirSync(join(sys.claude, 'managed-settings.d')).filter((f) => /^[^.].*\.json$/.test(f)).sort().reverse() } catch (x) { if (!NONE.has(x.code)) device.push(BAD) }
    const org = [cached(base), ...device, ...parts.map((f) => docOf(textOf(join(sys.claude, 'managed-settings.d', f)))), docOf(textOf(join(sys.claude, 'managed-settings.json')))]
    // 사용자: CLAUDE_CONFIG_DIR(없으면 ~/.claude)의 settings.json. 그 폴더를 설정의 env 로 옮겨 두었으면 거기도 본다
    const mine = [docOf(textOf(join(base, 'settings.json')))], good = (l) => l.filter((d) => d && d !== BAD)
    for (const d of new Set(good([...org, ...mine]).map((d) => d.env?.CLAUDE_CONFIG_DIR).filter((d) => typeof d === 'string' && d && d !== base))) { org.push(cached(d)); mine.push(docOf(textOf(join(d, 'settings.json')))) }
    const all = good([...org, ...mine]), envs = [env, ...all.map((d) => d.env ?? {})]
    return {
      off: envs.some((v) => ON.test(String(v.DISABLE_AUTOUPDATER ?? '')) || ON.test(String(v.DISABLE_UPDATES ?? '')) || !!v.CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC),
      unsure: [...org, ...mine].includes(BAD) || good(org).some((d) => d.policyHelper), // policyHelper: 설정을 프로그램이 그때그때 만든다 — 결과를 알 수 없다
      channel: all.find((d) => typeof d.autoUpdatesChannel === 'string')?.autoUpdatesChannel === 'stable' ? 'stable' : 'latest',
      max: good(org).map((d) => verOf(d.requiredMaximumVersion)).filter(Boolean).sort(cmpVer)[0] ?? '',
    }
  }

  /** 최신 버전을 묻는 곳 — 깔린 방법이 실제로 받아 오는 곳에 묻는다. [이름, 묻기 → 버전 글자]. npm 은 실제로 설치할 그 npm 에 묻는다(회사 거울은 뒤처질 수 있다) */
  function sources(e, h, ch) {
    const web = (url, f) => [url, async () => { const r = await get(url, { headers: { 'user-agent': 'pes-bridge' }, signal: AbortSignal.timeout(15_000) }); return r.ok ? f(await r.text()) : '' }], j = (f) => (t) => f(JSON.parse(t))
    if (h.how === 'brew') return [h.cask ? web(`https://formulae.brew.sh/api/cask/${h.cask}.json`, j((x) => x.version)) : web(`https://formulae.brew.sh/api/formula/${h.formula}.json`, j((x) => x.versions?.stable))]
    if (h.how === 'npm') {
      const npm = o.npm(), spec = `${PKG[e]}@${ch}`
      return [npm ? [`npm view ${spec}`, async () => { const r = await run(npm, ['view', spec, 'version'], 60_000); return r.code ? '' : r.out }] : web(`https://registry.npmjs.org/${PKG[e]}/${ch}`, j((x) => x.version))]
    }
    return e === 'claude-code' ? [web(`https://downloads.claude.ai/claude-code-releases/${ch}`, (t) => t)]
      : [web('https://releases.openai.com/codex/channels/latest', j((x) => x.tag_name)), web('https://api.github.com/repos/openai/codex/releases/latest', j((x) => x.tag_name))]
  }
  /** 최신 버전 — 하루에 한 번 묻는다(못 물었어도 하루 뒤). 모르면 앞서 확인한 것, 그것도 없으면 '' */
  async function latestOf(e, h, ch) {
    const src = sources(e, h, ch), m = mem[e]?.src === src[0][0] ? mem[e] : {}
    if (m.at && now() - m.at < DAY && now() >= m.at) return m.latest ?? ''
    let v = ''
    for (const [, ask] of src) { try { const s = String(await ask() ?? '').trim(); v = /^(rust-v)?\d+\.\d+\.\d+[\w.+-]*$/.test(s) ? verOf(s) : '' } catch {} if (v) break } // 엉뚱한 글(웹 화면 등)은 버전으로 읽지 않는다
    if (!v) log(`${KO[e]} 최신 버전을 확인하지 못했어요 — 쓰던 버전으로 계속하고, 내일 다시 확인해요`)
    keep(e, { src: src[0][0], at: now(), latest: v || (m.latest ?? '') })
    return mem[e].latest
  }

  // ── 올릴 수 있는 컴퓨터인가 ──
  const dirOf = (e, d) => join(d, `.pes-${BIN[e]}`) // 보관하는 폴더
  /** 올리고 되돌리는 데 드는 자리(새것 · 받은 꾸러미 · 보관한 것)가 있나 */
  const room = (d, files) => { try { return free(d) >= files.reduce((n, f) => n + sizeOf(f), 0) * 2 + 500 * 1024 ** 2 } catch { return false } }
  /** npm 이 실행 파일을 제대로 놓을 수 있나 {why: 놓지 못하는 이유, globalconfig, prefix: 전역 폴더, allow: 설치 스크립트를 따로 허용해야 한다(npm 12), old: 허용할 길이 없다(12.0)} */
  async function npmWay(e, npm, env) {
    const [maj, min] = (verOf((await run(npm, ['--version'], 60_000, env)).out) || '0.0.0').split('.').map(Number), claude = e === 'claude-code'
    // 사용자가 꺼 둔 것을 켜지 않는다. Claude Code 는 설치 스크립트가, 둘 다 선택 의존성이 실행 파일을 놓는다
    const c = await run(npm, ['config', 'get', 'ignore-scripts', 'omit', 'optional', 'globalconfig', 'prefix'], 60_000, env), conf = Object.fromEntries(c.out.split(/\r?\n/).map((l) => /^([\w-]+)=(.*)$/.exec(l.trim())?.slice(1)).filter(Boolean))
    const why = !maj || c.code || !('omit' in conf) || !/^(true|false)$/.test(conf['ignore-scripts'] ?? '') ? 'npm 설정을 확인하지 못했어요'
      : /\boptional\b/.test(conf.omit) || conf.optional === 'false' ? 'npm 설정이 선택 의존성을 받지 않게 돼 있어요'
      : claude && conf['ignore-scripts'] === 'true' ? 'npm 설정이 설치 스크립트를 돌리지 않게 돼 있어요' : ''
    // npm 12 부터는 설치 스크립트를 기본으로 돌리지 않는다 — 공식 안내대로 이 패키지만 허용한다. 12.0 은 그 길도 없다
    return { why, globalconfig: conf.globalconfig, prefix: conf.prefix ?? '', allow: claude && maj >= 12, old: claude && maj === 12 && min === 0 }
  }
  /** 공식 설치가 놓는 자리 {files: 프로그램, links: 링크, at: 보관할 곳} — 아는 짜임이 아니면 null */
  function layout(e, bin, h) {
    if (h.how !== 'native') return null
    let files, links = [], at
    if (e === 'claude-code') {
      files = [h.real]
      if (win) at = dirname(bin)
      else { if (dirname(bin) !== join(o.home, '.local', 'bin') || linkOf(bin) == null) return null; links = [bin]; at = dirname(dirname(h.real)) }
    } else {
      const m = /^(.*[\\/]packages[\\/]standalone)[\\/]releases[\\/][^\\/]+/.exec(h.real)
      if (!m) return null
      const cur = join(m[1], 'current'), vis = win ? dirname(bin) : bin
      try { if (realpathSync(cur).toLowerCase() !== m[0].toLowerCase()) return null } catch { return null }
      if (linkOf(cur) == null || linkOf(vis) == null) return null
      files = [m[0]]; links = [cur, vis, ...(win ? [] : [join(dirname(bin), 'codex-code-mode-host')].filter((f) => linkOf(f) != null))]; at = m[1]
    }
    return { files, links, at }
  }
  /** 올릴 방법 — 브리지가 올릴 수 없거나 확신할 수 없으면 null */
  async function plan(e, bin, h, to, pol) {
    if (o.off) return null
    if (pol.unsure) return tell(e, '회사 관리 설정이나 내 설정을 확인하지 못했어요')
    if (pol.off || (pol.max && cmpVer(to, pol.max) > 0)) return null
    if (h.how === 'npm') {
      const npm = o.npm(), mods = win ? join(h.prefix, 'node_modules') : join(h.prefix, 'lib', 'node_modules'), pkg = join(mods, ...PKG[e].split('/'))
      if (!npm || linkOf(pkg) != null || !there(pkg) || ![mods, dirname(pkg), win ? h.prefix : join(h.prefix, 'bin')].every(canWrite)) return null
      if (!room(mods, [pkg])) return tell(e, '디스크에 남은 자리가 모자라요')
      const w = await npmWay(e, npm)
      if (w.why) return tell(e, w.why)
      if (w.old) return null
      const dir = dirOf(e, mods), root = join(dir, 'new')
      // --prefix 를 바꾸면 npm 의 전역 설정 파일 자리도 바뀐다 — 쓰던 것을 그대로 준다
      return { npm: true, dir, root, pkg, mods, cmd: [npm, ['install', '-g', `${PKG[e]}@${to}`, '--prefix', root, ...(w.globalconfig ? ['--globalconfig', w.globalconfig] : []), '--no-fund', '--no-audit', ...(w.allow ? [`--allow-scripts=${PKG[e]}`] : [])]] }
    }
    const l = layout(e, bin, h)
    if (!l) return null
    const { files, links, at } = l
    if (![at, ...files.map(dirname), ...links.map(dirname)].every(canWrite)) return null
    if (!room(at, files)) return tell(e, '디스크에 남은 자리가 모자라요')
    // update 명령이 없는 옛 Codex 에 codex update 를 주면 물음으로 알아듣는다 — 있을 때만
    if (e === 'codex' && !(await canUpdate(bin))) return null
    return { dir: dirOf(e, at), files, links, cmd: [bin, ['update']] }
  }

  const canUpdate = async (bin) => /^\s+update\s/m.test((await run(bin, ['--help'], 30_000)).out)
  /**
   * 사람에게 할 안내 — 여러 경우가 겹치면 앞의 것. PES 화면은 이것으로 글과 명령을 고른다
   *   reinstall 실행되지 않는다(look 이 정한다) · bad 깔아 보니 브리지와 맞지 않던 버전 — 올리면 안 된다 · off 사용자나 회사가 업데이트를 꺼 두었다
   *   perm 관리자 권한이 필요한 자리 · other 방법을 정할 수 없다 · rt 브리지가 ~/.pes/runtime 에 깐 npm 판 · cmd how 에 맞는 명령을 그대로 돌리면 된다
   *   화면의 명령: npm install -g <패키지>@latest · claude update · codex update · brew upgrade --cask <claude-code 로 시작하는 것> · brew upgrade codex. 그대로 돌리면 망가지거나 다른 것이 바뀌면 other
   */
  async function guideOf(e, bin, h, to, pol) {
    const t = mem[e]?.tried
    if (t?.to === to && (t.bad || t.seen)) return 'bad'
    if (o.off || pol.off || (pol.max && cmpVer(to, pol.max) > 0)) return 'off'
    if (h.how === 'brew') {
      try { accessSync(/^.*\/(?:Caskroom|Cellar)\/[^/]+\//.exec(h.real)[0], constants.W_OK) } catch { return 'perm' }
      return !pol.unsure && (e === 'codex' ? (h.cask ?? h.formula) === 'codex' : /^claude-code/.test(h.cask ?? '')) ? 'cmd' : 'other' // 맞는 이름이 없으면 brew 가 깔린 cask 를 모두 올린다
    }
    if (h.how === 'npm') {
      const mods = win ? join(h.prefix, 'node_modules') : join(h.prefix, 'lib', 'node_modules'), pkg = join(mods, ...PKG[e].split('/'))
      if (![mods, dirname(pkg), win ? h.prefix : join(h.prefix, 'bin')].every(canWrite)) return 'perm'
      // 사용자가 터미널에서 쓸 npm — 그 폴더에 함께 있는 것이 먼저다
      const near = join(h.prefix, win ? 'npm.cmd' : join('bin', 'npm')), npm = there(near) ? near : o.npm()
      if (pol.unsure || pol.channel !== 'latest' || !npm || linkOf(pkg) != null || !room(mods, [pkg])) return 'other'
      if (t?.to === to && t.part) return 'other' // 화면의 명령은 쓰던 자리에 바로 깐다 — 이번처럼 실행 파일을 받지 못하면 쓰던 것까지 없어진다
      const w = await npmWay(e, npm, { ...process.env, PATH: dirname(near) + (win ? ';' : ':') + (process.env.PATH ?? '') })
      if (w.why || w.allow) return 'other' // 화면의 명령에는 설치 스크립트를 허용하는 인자가 없다
      const at = (d) => { try { d = realpathSync(d) } catch {} return win ? d.toLowerCase() : d }
      if (at(h.prefix) === at(join(o.home, '.pes', 'runtime'))) return 'rt'
      return w.prefix && at(w.prefix) === at(h.prefix) ? 'cmd' : 'other' // 다른 폴더에 하나 더 깔릴 수 있다
    }
    const l = h.how === 'native' ? layout(e, bin, h) : null
    if (!l) return 'other'
    if (![l.at, ...l.files.map(dirname), ...l.links.map(dirname)].every(canWrite)) return 'perm'
    return !pol.unsure && room(l.at, l.files) && (e !== 'codex' || (await canUpdate(bin))) ? 'cmd' : 'other' // update 가 없는 옛 Codex 는 그 말을 AI 에게 시키는 일로 알아듣는다
  }

  // ── 알릴 값 ──
  /** 되돌리지 못한 채로 있나 — 그동안은 그 AI 를 띄우지 않는다 */
  const stuck = (e) => { const d = mem[e]?.doing; return active !== e && !!d?.moves && !d.done }
  /** 지금 상태 {ver, latest, state, how, guide} — 깔려 있지 않으면 null */
  async function look(e) {
    const m = mem[e], bin = stuck(e) ? null : o.bin(e)
    if (!bin) { const how = stuck(e) ? m.doing.how : m?.lost; return how ? { ver: '', latest: m.latest ?? '', state: 'failed', how, guide: 'reinstall' } : null }
    const h = howInstalled(e, bin, { home: o.home, win }), pol = await policy(e), [{ v: ver }, latest] = [await verNow(bin), await latestOf(e, h, pol.channel)]
    const { tried, lost } = mem[e], r = { ver, latest, state: 'ok', how: h.how, guide: '' }
    if (ver && lost) keep(e, { lost: undefined })
    if (!ver) return { ...r, state: 'failed', guide: 'reinstall' } // 실행되지 않는다
    else if (latest && cmpVer(ver, latest) < 0) r.state = active === e ? 'wait' : tried?.to === latest && (tried.bad || now() - tried.at < DAY) ? 'failed' : (await plan(e, bin, h, latest, pol)) ? 'wait' : 'manual'
    if (r.state === 'manual' || r.state === 'failed') r.guide = await guideOf(e, bin, h, latest, pol)
    return r
  }
  /** PES 에 알릴 값 — 깔린 AI 만(올리다 없어진 AI 는 failed 로 알린다). 50분 동안은 다시 보지 않는다 */
  function info() {
    if (last && now() - lastAt < 50 * 60_000) return Promise.resolve(last)
    return (asking ??= (async () => {
      const v = {}
      for (const e of Object.keys(PKG)) { const r = await look(e); if (r) v[e] = r }
      last = v; lastAt = now()
      return v
    })().finally(() => { asking = null }))
  }
  /** 지금 올릴 AI — 없으면 null */
  const next = () => (asking || active ? null : Object.keys(last ?? {}).find((e) => last[e].state === 'wait' && !(later[e] > now())) ?? null)

  // ── 확인 ──
  /** Windows: 쓰는 중인 프로그램의 폴더는 자리를 바꾸지 못한다 — 사용자가 터미널에서 쓰고 있으면 받기 전에 미룬다 */
  async function inUse(e, h) {
    if (!win || h.how !== 'npm') return false
    // 경로 견주기는 PowerShell 안에서 하고 수만 받는다 — 한글 사용자 이름이 든 경로는 출력에서 글자가 깨진다. Get-Process 는 처음 부를 때 모듈을 훑느라 오래 걸릴 수 있어 .NET 으로 본다
    const ps = `$n = 0; foreach ($p in [Diagnostics.Process]::GetProcessesByName('${BIN[e]}')) { try { if ($p.MainModule.FileName.StartsWith($env:PES_AI_ROOT, [StringComparison]::OrdinalIgnoreCase)) { $n++ } } catch {} }; $n`
    const r = await run('powershell.exe', ['-NoProfile', '-Command', ps], 60_000, { ...process.env, PES_AI_ROOT: h.prefix.replace(/[\\/]+$/, '') + '\\' })
    return Number(r.out.trim()) > 0
  }
  /** 로그인됨 true · 로그아웃 false · 알 수 없음 null */
  async function loggedIn(e, bin) {
    for (let i = 0; i < 2; i++) {
      const r = await run(bin, e === 'codex' ? ['login', 'status'] : ['auth', 'status'], 30_000), t = r.out + r.err
      if (e === 'codex' ? o.codexIn(t) : /"loggedIn":\s*true/.test(t)) return true
      if (i && (e === 'codex' ? /not logged in/i : /"loggedIn":\s*false/).test(t)) return false
    }
    return null
  }
  /** 도움말에 없는 인자들 — 도움말을 읽지 못했으면 한 번 더 보고, 그래도 못 읽으면 null */
  async function lacks(e, bin) {
    const miss = []
    for (const [args, flags] of FLAGS[e]) {
      if (win && args[0] === 'sandbox') continue // 권한 프로필은 macOS · Linux 에서만 쓴다
      let gone = null
      for (let i = 0; i < 2 && !gone; i++) {
        const r = await run(bin, args, 30_000), t = r.out + r.err, l = flags.filter((f) => !new RegExp(`(^|[\\s,])${f}(?![\\w-])`, 'm').test(t))
        if (!r.code && t.trim() && (l.length < flags.length || flags.length < 2)) gone = l // 모두 없으면 도움말이 아니라 다른 글이다
      }
      if (!gone) return null
      miss.push(...gone)
    }
    return miss
  }
  /** npm 이 실행 파일을 받지 못했나 — 선택 의존성(이 컴퓨터용 실행 파일)은 받지 못해도 npm 이 끝 코드 0 으로 끝난다 */
  function noExe(pkg, t) {
    const d = docOf(textOf(join(pkg, 'package.json'))), l = Object.keys((d && d !== BAD && d.optionalDependencies) || {})
    return (l.length > 0 && !l.some((n) => there(join(pkg, 'node_modules', ...n.split('/'))))) || /native binary not installed|missing optional dependency/i.test(t)
  }
  /** 새로 깐 것을 본다 {v, why: 쓸 수 없는 이유, mark: 적어 둘 것(upgrade 의 no)} — 괜찮으면 why 가 없다. pkg: npm 이 따로 깐 패키지 폴더 */
  async function check(e, bin, { was, login, lack }, pkg) {
    const { v, slow, t } = await verNow(bin)
    if (!v && pkg) return noExe(pkg, t) ? { v, why: '새 버전의 실행 파일을 받지 못했어요', mark: 'part' } : { v, why: '실행되지 않아요', mark: 'seen' } // 받다가 끊겨도 이렇게 된다 — 굳히지 않는다
    if (!v) return { v, why: '실행되지 않아요', mark: slow ? 'seen' : 'bad' }
    if (cmpVer(v, was) < 0) return { v, why: `쓰던 것보다 낮은 버전이에요(${v})`, mark: 'bad' }
    if (v === was) return { v, why: '버전이 그대로예요' }
    const l = await lacks(e, bin), gone = l?.filter((f) => !lack.includes(f))
    if (!l) return { v, why: '도움말을 읽지 못해 확인하지 못했어요', mark: 'seen' }
    if (gone.length) return { v, why: `브리지가 쓰는 인자가 없어졌어요(${gone.join(' ')})`, mark: 'bad' }
    const now = login && (await loggedIn(e, bin))
    return login && !now ? { v, why: now === false ? '로그인이 풀렸어요' : '로그인을 확인하지 못했어요', mark: now === false ? 'bad' : 'seen' } : { v }
  }

  // ── 자리 바꾸기 · 되돌리기 ── doing: { dir(보관하는 폴더), was, to, how, bin, login · lack(올리기 전에 본 것 — check), got(새 버전), pid · at(올리는 명령의 번호 · 띄운 때), moves(이것이 있으면 제자리를 건드렸을 수 있다), done(치우는 일만 남았다) }
  //   moves: { at(제자리), old(보관한 자리), neu(새것 — npm) } · { at, link(링크 글) }
  /** 이름 바꾸기 — Windows 는 백신이 잠깐 붙잡을 수 있어 5초까지 다시 해 본다 */
  async function mv(a, b) { for (let i = 0; ; i++) { try { return renameSync(a, b) } catch (e) { if (!win || i >= 20 || !['EPERM', 'EACCES', 'EBUSY'].includes(e.code)) throw e; await nap(250) } } }
  let tossed = 0
  /** 보관한 것을 제자리에 놓는다 — 몇 번을 해도, 도중에 꺼졌다 다시 해도 같다. 못 하면 던진다 */
  async function restore(d, force = false) {
    for (const m of d.moves) {
      if (m.link != null) {
        if (linkOf(m.at) === m.link) continue
        if (win) { if (there(m.at)) unlinkSync(m.at); symlinkSync(m.link, m.at, 'junction') } else { const t = `${m.at}.pes`; rmSync(t, { force: true }); symlinkSync(m.link, t); renameSync(t, m.at) }
        continue
      }
      if (!there(m.old)) { if (there(m.at)) continue; throw Object.assign(new Error('보관한 것이 없어요'), { code: 'GONE' }) }
      if (!force && !m.neu && same(m.old, m.at)) continue
      if (there(m.at)) await mv(m.at, join(d.dir, `x${Date.now()}-${tossed++}`))
      mkdirSync(dirname(m.at), { recursive: true }); await mv(m.old, m.at)
    }
  }
  /** 보관한 폴더를 지운다 — 못 지우면 다음에 다시(recover) */
  async function finish(e, d) {
    keep(e, { doing: { dir: d.dir, done: true } })
    try { if (/^\.pes-/.test(basename(d.dir))) await rm(d.dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); keep(e, { doing: undefined }) } catch {}
  }
  /** 쓰던 것으로 되돌린다 → 되돌린 뒤의 버전(''이면 되돌리지 못했다) */
  async function undo(e, d) {
    let v = ''
    try {
      await restore(d); v = (await verNow(d.bin)).v
      if (!v) { await restore(d, true); v = (await verNow(d.bin)).v }
    } catch (x) {
      if (x.code !== 'GONE') { if (!d.stuck) log(`${KO[e]} 를 아직 되돌리지 못했어요(${x.code ?? x.message}) — 1분마다 다시 해요. 터미널에서 쓰고 있으면 닫아 주세요`); keep(e, { doing: { ...d, stuck: true } }); return '' }
    }
    keep(e, { lost: v ? undefined : d.how })
    await finish(e, d)
    log(v ? `${KO[e]} 를 쓰던 버전(${v})으로 되돌렸어요` : `${KO[e]} 를 되돌렸지만 실행되지 않아요 — 직접 다시 설치해 주세요`)
    return v
  }
  /**
   * 브리지는 꺼졌는데 올리던 명령이 아직 돌면 끈다(되돌린 뒤에 다시 바꾸지 않게). 적어 둔 번호(pid)와 띄운 때(at)로 찾는다 — 사용자가 직접 친 같은 명령은 건드리지 않는다.
   *   번호는 다른 프로그램이 다시 쓸 수 있다 — 컴퓨터를 다시 켰거나, 만들어진 때가 맞지 않으면 보지 않는다. 번호를 적기 전에 꺼졌을 때만 명령줄(실행 파일의 온 길 + update)로 찾는다.
   *   macOS · Linux: 그 번호의 프로세스 그룹(npm 은 제 이름을 바꿔 명령줄에 폴더가 보이지 않는다)
   *   Windows: 그 번호, 또는 그 번호가 부모인 것 — 브리지가 꺼지면 띄운 명령(codex update)만 함께 꺼지고 그것이 띄운 설치 프로그램은 남는다
   */
  async function stop(d) {
    const pid = d.pid && Date.now() - uptime() * 1000 < d.at ? d.pid : 0
    for (let i = 0; i < 3; i++) {
      let n = 0
      if (win) {
        const ps = `$all = @(([wmisearcher]'SELECT ProcessId, ParentProcessId, CreationDate, CommandLine FROM Win32_Process').Get()); $on = @{}; foreach ($p in $all) { $on[[string]$p.ProcessId] = 1 }; $from = ([datetime]'1970-01-01').AddMilliseconds(${d.at || 0}); foreach ($p in $all) { $c = [string]$p.CommandLine; $s = -1000; try { $s = ([Management.ManagementDateTimeConverter]::ToDateTime($p.CreationDate).ToUniversalTime() - $from).TotalSeconds } catch {}; if ($c.Contains($env:PES_AI_DIR)) { $p.ProcessId } elseif (${pid}) { if (($p.ProcessId -eq ${pid} -and [Math]::Abs($s) -le 5) -or ($p.ParentProcessId -eq ${pid} -and -not $on['${pid}'] -and $s -ge -5 -and $s -le 660)) { $p.ProcessId } } elseif (${d.pid ? 0 : 1} -and -not $on[[string]$p.ParentProcessId] -and ($c.Contains($env:PES_AI_BIN + ' update') -or $c.Contains($env:PES_AI_BIN + '" update'))) { $p.ProcessId } }`
        const ids = (await run('powershell.exe', ['-NoProfile', '-Command', ps], 60_000, { ...process.env, PES_AI_DIR: d.dir, PES_AI_BIN: d.bin })).out.split(/\s+/).filter((x) => /^\d+$/.test(x))
        for (const x of ids) await run('taskkill', ['/pid', x, '/T', '/F'], 15_000)
        n = ids.length
      } else {
        const all = (await run('/bin/ps', ['-axo', 'pid=,pgid=,etime=,command='], 15_000)).out.split('\n').map((l) => /^\s*(\d+)\s+(\d+)\s+(?:(\d+)-)?(?:(\d+):)?(\d+):(\d+)\s+(.*)$/.exec(l)).filter(Boolean)
          .map((m) => ({ id: Number(m[1]), group: Number(m[2]), s: (Date.now() - d.at) / 1000 - ((Number(m[3] ?? 0) * 24 + Number(m[4] ?? 0)) * 60 + Number(m[5])) * 60 - Number(m[6]), cmd: m[7] })) // s: 띄운 때로부터 몇 초 뒤에 만들어졌나
        const head = all.find((x) => x.id === pid), ours = pid && (!head || Math.abs(head.s) <= 5)
        const hit = all.filter((x) => (ours && x.group === pid && x.s >= -5 && x.s <= 660) || x.cmd.includes(d.dir) || (!d.pid && x.cmd.includes(`${d.bin} update`)))
        for (const x of hit) try { process.kill(x.id === x.group ? -x.id : x.id, 'SIGKILL') } catch {}
        n = hit.length
      }
      if (!n) return
      await nap(300)
    }
  }
  /** 그사이 사용자가 직접 깐 버전 — 그대로 둘 것이면 그 버전, 되돌려야 하면 '' */
  async function theirs(e, d) {
    let bin = d.bin, { v } = await verNow(bin)
    if (!v && d.stuck) { bin = o.bin(e); v = bin && bin !== d.bin ? (await verNow(bin)).v : '' } // 다른 방법으로 깔았을 수 있다
    if (!v) return ''
    // 올리던 바로 그 버전은 브리지가 놓다 만 것일 수 있다. 되돌리지 못해 「다시 설치」를 안내한 뒤라면, 확인해서 괜찮을 때 그대로 둔다
    if (v === d.got || v === d.to) return d.stuck && !(await check(e, bin, { lack: [], ...d })).why ? v : ''
    return cmpVer(v, d.to) > 0 || (d.stuck && cmpVer(v, d.was) >= 0) ? v : ''
  }
  /** 끝나지 않은 올리기를 마무리한다 — 켤 때, 그리고 되돌리지 못한 동안 1분마다. 제자리로 돌려놓은 것이 있으면 true */
  async function recover() {
    let did = false
    for (const e of Object.keys(PKG)) {
      const d = mem[e]?.doing
      if (!d || active === e) continue
      if (!d.done && !d.stuck) await stop(d)
      if (d.done || !d.moves) { await finish(e, d); if (!d.done) log(`${KO[e]} 새 버전을 받다가 꺼졌어요 — 쓰던 버전은 그대로예요`); continue }
      last = null
      const v = await theirs(e, d)
      if (v) { keep(e, { lost: undefined }); await finish(e, d); log(`${KO[e]} 는 지금 깔려 있는 버전(${v})을 그대로 써요`); did = true; continue }
      if (!d.stuck) log(`${KO[e]} 를 새 버전으로 올리다가 꺼졌어요 — 쓰던 버전(${d.was})으로 되돌려요`)
      await undo(e, d); if (!stuck(e)) did = true
    }
    return did
  }
  const pending = () => Object.keys(PKG).some((e) => mem[e]?.doing && active !== e)

  /**
   * 하나를 올린다 — 버전이 바뀌었으면 true. 던지지 않는다.
   * hold: 쓰던 AI 를 건드리기 직전에 부른다 — 일이 없을 때까지 기다렸다가, AI 를 새로 띄우지 못하게 막고 푸는 함수를 돌려준다. npm 은 다 받아 확인한 뒤에야 부른다
   */
  async function upgrade(e, hold = async () => () => {}) {
    const bin = o.bin(e), to = last?.[e]?.latest
    if (!bin || !to || active || mem[e]?.doing) return false
    active = e
    let open = null
    try {
      const h = howInstalled(e, bin, { home: o.home, win })
      if (await inUse(e, h)) { later[e] = now() + 3_600_000; log(`${KO[e]} 새 버전(${to})이 있지만 지금 쓰는 중이라 한 시간 뒤에 다시 봐요`); return false }
      const p = await plan(e, bin, h, to, await policy(e)), { v: was } = await verNow(bin)
      last = null // 끝나면 새로 본다
      if (!p || !was || cmpVer(was, to) >= 0) return false
      const base = { was, login: await loggedIn(e, bin), lack: await lacks(e, bin) }
      // mark — bad: 이 버전은 다시 하지 않는다 · seen: 깔아 보니 쓸 수 없었다(하루 뒤에 다시) · part: 실행 파일을 받지 못했다(하루 뒤에 다시)
      const no = (why, mark) => { if (mark) keep(e, { tried: { to, at: now(), [mark]: true } }); log(`${KO[e]} 를 ${to} 로 올리지 못했어요 — 쓰던 버전(${was})으로 계속해요: ${why}`); return false }
      // 먼저 적는다 — 도중에 꺼져도 켤 때마다 되풀이하지 않게. 적을 수 없으면 되돌릴 길을 잃을 수 있어 하지 않는다
      const d = { dir: p.dir, how: h.how, bin, to, ...base }, write = (v) => keep(e, { doing: Object.assign(d, v) })
      if (!keep(e, { tried: { to, at: now() } })) { later[e] = now() + DAY; return no('올리는 일을 적어 둘 수 없어요') }
      if (!base.lack) return no('쓰던 버전의 도움말을 읽지 못했어요')
      log(`${KO[e]} 를 새 버전으로 올려요 (${was} → ${to})`)
      const drop = async (why, mark) => { await finish(e, d); return no(why, mark) }, go = () => run(p.cmd[0], p.cmd[1], 10 * 60_000, process.env, (pid) => write({ pid, at: Date.now() }))
      if (!write({})) return no('올리는 일을 적어 둘 수 없어요')
      try {
        await rm(p.dir, { recursive: true, force: true, maxRetries: 5 }); mkdirSync(p.npm ? p.root : p.dir, { recursive: true })
        let r = null
        if (p.npm) {
          r = await go()
          if (r.code) return await drop(reason(r))
          const mods = win ? join(p.root, 'node_modules') : join(p.root, 'lib', 'node_modules'), names = (q) => readdirSync(q).filter((f) => f !== '.package-lock.json').join(), [scope, name] = PKG[e].split('/'), neu = join(mods, scope, name)
          const c = await check(e, win ? join(p.root, `${BIN[e]}.cmd`) : join(p.root, 'bin', BIN[e]), base, neu)
          if (c.why) return await drop(c.why, c.mark)
          if (names(mods) !== scope || names(join(mods, scope)) !== name || linkOf(neu) != null) return await drop('새 버전의 폴더 짜임이 달라요', 'bad')
          open = await hold(); if (asking) await asking
          if ((await verNow(bin)).v !== was) return await drop('그사이 버전이 바뀌었어요')
          // 실행 이름(bin)이 새 버전에서 달라졌을 때만 그것도 바꾼다. 원래 없던 것(예: 지워 둔 .ps1)은 만들지 않는다
          const shims = (win ? ['', '.cmd', '.ps1'].map((x) => [join(h.prefix, BIN[e] + x), join(p.root, BIN[e] + x)]) : [[join(h.prefix, 'bin', BIN[e]), join(p.root, 'bin', BIN[e])]]).filter(([a, b]) => there(a) && there(b) && (linkOf(a) ?? readFileSync(a, 'utf8')) !== (linkOf(b) ?? readFileSync(b, 'utf8')))
          if (!write({ got: c.v, moves: [[p.pkg, neu], ...shims].map(([at, n], i) => ({ at, neu: n, old: join(p.dir, `old${i}`) })) })) return await drop('올리는 일을 적어 둘 수 없어요')
          for (const m of d.moves) { await mv(m.at, m.old); await mv(m.neu, m.at) }
          const { v } = await verNow(bin)
          if (v === c.v) { await finish(e, d); if (cmpVer(v, to) >= 0) keep(e, { tried: undefined }); log(`${KO[e]} 를 올렸어요 (${was} → ${v})`); return true }
          no('자리를 바꾼 뒤 실행되지 않아요', 'seen'); await undo(e, d); return true
        }
        open = await hold(); if (asking) await asking
        const moves = []
        for (const [i, f] of p.files.entries()) { const old = join(p.dir, `old${i}`); await cp(f, old, { recursive: true, verbatimSymlinks: true, preserveTimestamps: true, mode: constants.COPYFILE_FICLONE }); if (!same(f, old)) return await drop('쓰던 버전을 보관하지 못했어요'); moves.push({ at: f, old }) }
        for (const l of p.links) moves.push({ at: l, link: linkOf(l) })
        if (!write({ moves })) return await drop('올리는 일을 적어 둘 수 없어요')
        r = await go()
        const c = await check(e, bin, base)
        if (!c.why) { await finish(e, d); if (cmpVer(c.v, to) >= 0) keep(e, { tried: undefined }); log(`${KO[e]} 를 올렸어요 (${was} → ${c.v})`); return true }
        no(c.v === was && r.code ? reason(r) : c.why, c.mark); write({ got: c.v === was ? undefined : c.v }); await undo(e, d); return c.v !== was
      } catch (x) {
        no(x?.message ?? x); if (d.moves) await undo(e, d); else await finish(e, d)
        return true
      }
    } finally { active = null; last = null; open?.() }
  }
  return { info, next, upgrade, recover, pending, stuck }
}
