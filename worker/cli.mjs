// Claude Code · Codex 의 버전 — 새 버전 확인 · 올리기 · PES 에 알릴 값(POST /mcp/models 의 cli). worker.mjs 가 쓴다.
//
// 지키는 것
//   · 깔린 방법을 실제 파일 자리로 알아내고(howInstalled), 그 방법의 공식 업데이트 명령만 돌린다. sudo · 관리자 권한은 쓰지 않는다.
//       claude  native: claude update                        npm: npm install -g @anthropic-ai/claude-code@latest
//       codex   native: codex update                         npm: npm install -g @openai/codex@latest
//     Homebrew(다른 프로그램까지 바뀔 수 있다) · 알 수 없는 방법 · 쓰기 권한이 없는 자리는 manual — 사람이 올린다.
//   · 최신 버전은 하루에 한 번만 묻는다. 올리다 실패하면 같은 버전은 하루 뒤에 다시 하고, 새 버전이 제대로 돌지 않아 되돌렸으면 그 버전은 다시 하지 않는다
//     (브리지가 다시 켜져도 이어지게 파일에 적어 둔다).
//   · 올린 뒤 --version · 브리지가 쓰는 인자 · 로그인이 그대로인지 본다. 아니면 쓰던 버전으로 되돌린다. 로그인 파일은 열지 않는다(AI 의 상태 명령만 부른다).
// 언제 올릴지(일이 없을 때)는 worker.mjs 가 정한다.
import { spawn, execFile } from 'node:child_process'
import { accessSync, constants, existsSync, mkdtempSync, readdirSync, readFileSync, realpathSync, renameSync, rmdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'

const DAY = 24 * 3_600_000
const PKG = { 'claude-code': '@anthropic-ai/claude-code', codex: '@openai/codex' }
const KO = { 'claude-code': 'Claude Code', codex: 'Codex' }
const BIN = { 'claude-code': 'claude', codex: 'codex' }

/**
 * Windows 의 .cmd · .bat(npm 으로 깐 프로그램)은 바로 띄울 수 없다 — Node 가 그 자리에서 EINVAL 을 던진다. cmd.exe 로 띄우되, 인자가 글자 그대로 닿게 싼다.
 * 싸는 법은 Rust 표준 라이브러리(append_bat_arg)와 같다: 인자마다 따옴표로 싸 & | < > ^ 를 글자로 두고, 안의 " 는 "" 로, %이름% 은 풀리지 않게 %%cd:~,% 로 바꾼다.
 * 줄바꿈이 든 인자는 cmd.exe 가 줄을 끊으므로 받지 않는다(던진다). 돌려주는 것: [파일, 인자, 더할 옵션]. 그 밖에는 받은 그대로
 */
export function cmdLine(bin, args, win = process.platform === 'win32') {
  if (!win || !/\.(cmd|bat)$/i.test(bin)) return [bin, args, {}]
  const q = (v) => {
    const a = String(v)
    if (/[\r\n\0]/.test(a)) throw new Error('줄바꿈이 든 인자는 넘길 수 없어요')
    return `"${a.replace(/(\\*)("|$)/g, (_, b, e) => b + b + (e && '""')).replace(/%/g, '%%cd:~,%')}"`
  }
  return [process.env.comspec || 'cmd.exe', ['/e:ON', '/v:OFF', '/d', '/s', '/c', `"${[bin, ...args].map(q).join(' ')}"`], { windowsVerbatimArguments: true }]
}
/** codex login status 의 글 → 로그인됨(「Not logged in」 은 아니다) */
export const codexIn = (t) => /logged in/i.test(t) && !/not logged in/i.test(t)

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

/**
 * o: { file(적어 두는 파일), home, off(올리지 않음), bin(engine) → 실행 파일 | null, npm() → npm | null, settings() → ~/.claude/settings.json 의 값, log,
 *      win · spawn · ps · fetch · now — 시험에서 바꾼다 }
 */
export function createCli(o) {
  const win = o.win ?? process.platform === 'win32', now = o.now ?? Date.now, get = o.fetch ?? ((...a) => fetch(...a)), sp = o.spawn ?? spawn
  let mem = null
  try { mem = JSON.parse(readFileSync(o.file, 'utf8')) } catch {}
  if (!mem || typeof mem !== 'object') mem = {}
  const keep = (e, v) => { mem[e] = { ...mem[e], ...v }; try { writeFileSync(o.file, JSON.stringify(mem, null, 2) + '\n', { mode: 0o600 }) } catch {} }
  let last = null, lastAt = 0, asking = null
  const later = {} // 쓰는 중이라 미룬 때(engine → 다시 볼 시각)

  /** 명령 하나 — 던지지 않는다. 시간이 넘으면 자식까지 끈다 */
  function run(bin, args, ms, env = process.env) {
    return new Promise((res) => {
      let out = '', err = '', done = false, c = null
      const end = (code) => { if (done) return; done = true; clearTimeout(t); res({ code, out, err }) }
      const t = setTimeout(() => {
        err += '\n시간이 넘어 멈췄어요'
        if (win) execFile('taskkill', ['/pid', String(c?.pid), '/T', '/F'], { windowsHide: true }, () => {})
        else try { process.kill(-c.pid, 'SIGKILL') } catch {}
        setTimeout(() => end(1), 3000)
      }, ms)
      try {
        const [f, a, x] = cmdLine(bin, args, win)
        c = sp(f, a, { env, cwd: o.home, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true, detached: !win, ...x })
      } catch (e) { err = String(e?.message ?? e); return end(1) }
      c.stdout.on('data', (d) => { if (out.length < 1 << 20) out += d }); c.stderr.on('data', (d) => { if (err.length < 1 << 20) err += d })
      c.on('error', (e) => { err += String(e?.message ?? e); end(1) }); c.on('close', (code) => end(code ?? 1))
    })
  }
  const version = async (bin) => verOf((await run(bin, ['--version'], 60_000)).out)
  const tail = (r) => (r.err.trim() || r.out.trim()).split(/\r?\n/).pop().slice(0, 200)

  // Claude Code 의 내 설정: 업데이트 채널(stable · latest) · 업데이트를 꺼 둔 것 — 사용자가 고른 대로 따른다
  const channel = (e) => (e === 'claude-code' && o.settings()?.autoUpdatesChannel === 'stable' ? 'stable' : 'latest')
  const userOff = (e) => e === 'claude-code' && ['DISABLE_AUTOUPDATER', 'DISABLE_UPDATES'].some((k) => [process.env[k], o.settings()?.env?.[k]].some((v) => /^(1|true|yes|on)$/i.test(String(v ?? ''))))

  /** 최신 버전을 묻는 곳 — 깔린 방법이 실제로 받아 오는 곳에 묻는다. [주소, 본문 → 버전 글자] */
  function sources(e, h) {
    const j = (f) => (t) => f(JSON.parse(t))
    if (h.how === 'brew') return [h.cask ? [`https://formulae.brew.sh/api/cask/${h.cask}.json`, j((x) => x.version)] : [`https://formulae.brew.sh/api/formula/${h.formula}.json`, j((x) => x.versions?.stable)]]
    if (h.how === 'npm') return [[`https://registry.npmjs.org/${PKG[e]}/${channel(e)}`, j((x) => x.version)]]
    return e === 'claude-code' ? [[`https://downloads.claude.ai/claude-code-releases/${channel(e)}`, (t) => t]]
      : [['https://releases.openai.com/codex/channels/latest', j((x) => x.tag_name)], ['https://api.github.com/repos/openai/codex/releases/latest', j((x) => x.tag_name)]]
  }
  /** 최신 버전 — 하루에 한 번 묻는다(못 물었어도 하루 뒤). 모르면 앞서 확인한 것, 그것도 없으면 '' */
  async function latestOf(e, h) {
    const src = sources(e, h), m = mem[e]?.src === src[0][0] ? mem[e] : {}
    if (m.at && now() - m.at < DAY && now() >= m.at) return m.latest ?? ''
    let v = ''
    for (const [url, read] of src) {
      try {
        const r = await get(url, { headers: { 'user-agent': 'pes-bridge' }, signal: AbortSignal.timeout(15_000) })
        if (r.ok) v = verOf(read(await r.text()))
      } catch {}
      if (v) break
    }
    if (!v) o.log(`${KO[e]} 최신 버전을 확인하지 못했어요 — 쓰던 버전으로 계속하고, 내일 다시 확인해요`)
    keep(e, { src: src[0][0], at: now(), latest: v || (m.latest ?? '') })
    return mem[e].latest
  }

  /** 올리는 명령 — [실행 파일, 인자]. 브리지가 올릴 수 없으면 null */
  async function command(e, bin, h, want) {
    if (h.how === 'npm') {
      const npm = o.npm()
      const mods = win ? join(h.prefix, 'node_modules') : join(h.prefix, 'lib', 'node_modules')
      if (!npm || ![join(mods, dirname(PKG[e])), win ? h.prefix : join(h.prefix, 'bin')].every(canWrite)) return null
      // npm 12 부터는 설치 스크립트를 기본으로 돌리지 않는다 — Claude Code 는 그 스크립트가 실행 파일을 놓으므로 이 패키지만 허용한다. 12.0 은 그 길도 없다
      const [maj, min] = (verOf((await run(npm, ['--version'], 60_000)).out) || '0.0.0').split('.').map(Number)
      if (!maj || (e === 'claude-code' && maj === 12 && min === 0)) return null
      return [npm, ['install', '-g', `${PKG[e]}@${want ?? channel(e)}`, '--prefix', h.prefix, '--no-fund', '--no-audit', ...(e === 'claude-code' && maj >= 12 ? [`--allow-scripts=${PKG[e]}`] : [])]]
    }
    if (h.how !== 'native') return null
    if (e === 'claude-code') return want ? [h.real, ['install', want]] : [bin, ['update']]
    if (want) { // Codex 공식 설치기에 버전을 주어 되돌린다
      const env = { ...process.env, CODEX_RELEASE: want, CODEX_NON_INTERACTIVE: '1' }
      return win ? ['powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', 'irm https://chatgpt.com/codex/install.ps1 | iex'], env] : ['/bin/sh', ['-c', 'curl -fsSL https://chatgpt.com/codex/install.sh | sh'], env]
    }
    // update 명령이 없는 옛 Codex 에 codex update 를 주면 물음으로 알아듣는다 — 있을 때만
    return /^\s+update\s/m.test((await run(bin, ['--help'], 60_000)).out) ? [bin, ['update']] : null
  }

  /** 지금 상태 {ver, latest, state, how} — 깔려 있지 않으면 null */
  async function look(e) {
    const bin = o.bin(e)
    if (!bin) return null
    const h = howInstalled(e, bin, { home: o.home, win }), [ver, latest] = [await version(bin), await latestOf(e, h)]
    const tried = mem[e]?.tried, r = { ver, latest, state: 'ok', how: h.how }
    if (!ver) r.state = tried ? 'failed' : 'ok'
    else if (latest && cmpVer(ver, latest) < 0) r.state = tried?.to === latest && (tried.bad || now() - tried.at < DAY) ? 'failed' : o.off || userOff(e) || !(await command(e, bin, h)) ? 'manual' : 'wait'
    return r
  }
  /** PES 에 알릴 값 — 깔린 AI 만. 50분 동안은 다시 보지 않는다 */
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
  const next = () => (asking ? null : Object.keys(last ?? {}).find((e) => last[e].state === 'wait' && !(later[e] > now())) ?? null)

  /** Windows: npm 은 쓰는 중인 실행 파일을 바꾸지 못하고 반쯤 바꾸다 멈출 수 있다 — 사용자가 터미널에서 쓰고 있으면 건드리지 않는다 */
  async function inUse(e, h) {
    if (!win || h.how !== 'npm') return false
    // 경로 견주기는 PowerShell 안에서 하고 수만 받는다 — 한글 사용자 이름이 든 경로는 출력에서 글자가 깨진다. Get-Process 는 처음 부를 때 모듈을 훑느라 오래 걸릴 수 있어 .NET 으로 본다
    const ps = `$n = 0; foreach ($p in [Diagnostics.Process]::GetProcessesByName('${BIN[e]}')) { try { if ($p.MainModule.FileName.StartsWith($env:PES_AI_ROOT, [StringComparison]::OrdinalIgnoreCase)) { $n++ } } catch {} }; $n`
    const r = await run('powershell.exe', ['-NoProfile', '-Command', ps], 60_000, { ...process.env, PES_AI_ROOT: h.prefix.replace(/[\\/]+$/, '') + '\\' })
    return Number(r.out.trim()) > 0
  }
  const loggedIn = async (e, bin) => { const r = await run(bin, e === 'codex' ? ['login', 'status'] : ['auth', 'status'], 60_000), t = r.out + r.err; return e === 'codex' ? codexIn(t) : /"loggedIn":\s*true/.test(t) }
  /** 도움말에 없는 인자들 */
  async function lacks(e, bin) {
    const miss = []
    for (const [args, flags] of FLAGS[e]) {
      if (win && args[0] === 'sandbox') continue // 권한 프로필은 macOS · Linux 에서만 쓴다
      const r = await run(bin, args, 60_000), t = r.out + r.err
      miss.push(...flags.filter((f) => !new RegExp(`(^|[\\s,])${f}(?![\\w-])`, 'm').test(t)))
    }
    return miss
  }
  /** 쓰던 버전으로 되돌린다 — 명령의 결과 {code, out, err} */
  async function putBack(e, bin, h, was) {
    const link = join(o.home, '.local', 'bin', 'claude')
    if (e === 'claude-code' && h.how === 'native' && !win && existsSync(h.real)) { // 앞 버전의 파일이 남아 있다 — 공식 문서대로 실행 링크를 그 파일로 돌린다(claude install <버전> 은 링크를 바꾸지 않을 때가 있다)
      try { const t = `${link}.pes`; rmSync(t, { force: true }); symlinkSync(h.real, t); renameSync(t, link); return { code: 0, out: '', err: '' } } catch (x) { return { code: 1, out: '', err: String(x?.message ?? x) } }
    }
    const c = await command(e, bin, h, was)
    return c ? run(c[0], c[1], 10 * 60_000, c[2]) : { code: 1, out: '', err: '되돌리는 명령을 쓸 수 없어요' }
  }
  /** Windows 의 claude update 는 쓰던 claude.exe 를 claude.exe.old.<때> 로 옮겨 두고 새것을 놓는다 — 놓지 못해 없어졌으면 공식 안내대로 이름을 되돌린다 */
  function restoreExe(bin) {
    if (existsSync(bin)) return
    try { const l = readdirSync(dirname(bin)).filter((f) => f.startsWith(`${basename(bin)}.old.`)).sort(); if (l.length) renameSync(join(dirname(bin), l[l.length - 1]), bin) } catch {}
  }

  /** 하나를 올린다 — 버전이 바뀌었으면 true. 부르는 쪽이 그동안 AI 를 새로 띄우지 않는다. 실패해도 던지지 않는다 */
  async function upgrade(e) {
    const bin = o.bin(e), to = last?.[e]?.latest
    if (!bin || !to || o.off || userOff(e)) return false
    const h = howInstalled(e, bin, { home: o.home, win })
    if (await inUse(e, h)) { later[e] = now() + 3_600_000; o.log(`${KO[e]} 새 버전(${to})이 있지만 지금 쓰는 중이라 한 시간 뒤에 다시 봐요`); return false }
    const cmd = await command(e, bin, h), was = await version(bin)
    last = null // 끝나면 새로 본다
    if (!cmd || !was || cmpVer(was, to) >= 0) return false
    const login = await loggedIn(e, bin), lack = await lacks(e, bin)
    keep(e, { tried: { to, at: now() } }) // 먼저 적는다 — 도중에 꺼져도 켤 때마다 되풀이하지 않게
    o.log(`${KO[e]} 를 새 버전으로 올려요 (${was} → ${to})`)
    const r = await run(cmd[0], cmd[1], 10 * 60_000, cmd[2])
    if (win && e === 'claude-code' && h.how === 'native') restoreExe(bin)
    /** 무엇이 잘못됐나 — 괜찮으면 '' */
    const check = async (v) => {
      if (!v) return '실행되지 않아요'
      const gone = (await lacks(e, bin)).filter((f) => !lack.includes(f))
      return gone.length ? `브리지가 쓰는 인자가 없어졌어요(${gone.join(' ')})` : login && !(await loggedIn(e, bin)) ? '로그인이 풀렸어요' : ''
    }
    const is = (await version(bin)) || (await version(bin)), bad = await check(is) // 처음 띄울 때 백신 검사로 늦을 수 있어 한 번 더
    if (!bad) {
      if (cmpVer(is, was) > 0) { if (cmpVer(is, to) >= 0) keep(e, { tried: undefined }); o.log(`${KO[e]} 를 올렸어요 (${was} → ${is})`); return true }
      o.log(`${KO[e]} 를 올리지 못했어요 — 쓰던 버전(${is})으로 계속해요: ${r.code ? tail(r) : '명령은 끝났는데 버전이 그대로예요'}`)
      return false
    }
    keep(e, { tried: { to, at: now(), bad: true } })
    o.log(`${KO[e]} 새 버전(${is || to})을 쓸 수 없어요 — ${bad}. 쓰던 버전(${was})으로 되돌려요`)
    const back = await putBack(e, bin, h, was), end = await version(bin), left = end === was ? await check(end) : `지금 버전 ${end || '없음'}${tail(back) ? ` · ${tail(back)}` : ''}`
    o.log(left ? `${KO[e]} 를 되돌리지 못했어요 — ${left}. 직접 다시 설치해 주세요` : `${KO[e]} 를 쓰던 버전(${was})으로 되돌렸어요 — 이 새 버전은 다시 올리지 않아요`)
    return true
  }
  return { info, next, upgrade }
}
