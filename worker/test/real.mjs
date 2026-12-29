// 진짜 Claude Code · Codex 로 보는 확인 — GitHub Actions 의 버리는 컴퓨터에서만 돈다(설치를 바꾸므로 개발 컴퓨터에서는 돌지 않는다). 로그인 · 비밀값은 쓰지 않는다.
//   node real.mjs run                    최신 버전을 npm 으로 깔고 브리지를 가짜 PES 서버에 붙여, 모델 목록을 읽고 일을 띄우면 「로그인」 오류까지 가는지
//   node real.mjs up <claude|codex> <npm|native>   한 판 앞 버전을 깔고 브리지의 코드로 올렸다가, 새 버전을 못 쓰는 것으로 만들어 되돌리는지
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { existsSync, mkdirSync, realpathSync } from 'node:fs'
import { homedir } from 'node:os'
import { delimiter, dirname, join } from 'node:path'
import { cmdLine, cmpVer, createCli, verOf } from '../cli.mjs'
import { fakePes } from './fake-pes.mjs'
import { bridge, PKG, tempHome, until } from './kit.mjs'

if (process.env.GITHUB_ACTIONS !== 'true') { console.error('GitHub Actions 에서만 돌린다 — 이 컴퓨터의 설치를 바꾸지 않게'); process.exit(2) }
const W = process.platform === 'win32', [mode, kind, how] = process.argv.slice(2)
delete process.env.PSModulePath // 러너의 PowerShell 7 값을 물려받으면 Windows PowerShell 5.1 이 제 모듈(Get-FileHash)을 못 찾는다 — 사용자 컴퓨터의 새 창과 같게
const findNpm = () => (W ? join(dirname(process.execPath), 'npm.cmd') : join(dirname(process.execPath), 'npm'))
const sh = (bin, args, env = {}) => { const [f, a, x] = cmdLine(bin, args); console.log('$', bin, args.join(' ')); return execFileSync(f, a, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 64 << 20, env: { ...process.env, ...env }, ...x }) }
const npmPut = (prefix, spec) => { mkdirSync(prefix, { recursive: true }); console.log(sh(findNpm(), ['install', '-g', spec, '--prefix', prefix, '--no-fund', '--no-audit'])) }
const npmBin = (prefix, k) => (W ? join(prefix, `${k}.cmd`) : join(prefix, 'bin', k))

if (mode === 'run') {
  const home = tempHome(), prefix = W ? join(home, 'AppData', 'Roaming', 'npm') : join(home, '.pes', 'runtime')
  for (const k of ['claude', 'codex']) npmPut(prefix, `${PKG[k]}@latest`)
  const bad = []
  for (const engine of ['codex', 'claude-code']) {
    const pes = await fakePes({ engine, work: () => ({ new: [{ slug: 'demo', stage: 'plan', engine, model: engine === 'codex' ? 'gpt-6-luna' : 'haiku', effort: 'low' }] }) })
    const b = bridge(home, pes, { env: { PES_SIM_NET: '', PES_BRIDGE_NO_UPDATE: '1', PES_BRIDGE_ROUND_MAX_MIN: '2' } })
    try {
      const m = await until(() => pes.models[0], 90_000, '모델 목록'), e = await until(() => pes.beats.find((x) => x.phase === 'error' || x.phase === 'done'), 150_000, '일의 끝')
      console.log(`== ${engine}: 끝 ${JSON.stringify(e)}\n   cli ${JSON.stringify(m.cli)}\n   모델 ${JSON.stringify(Object.fromEntries(Object.entries(m.list).map(([k, l]) => [k, l.map((x) => x.id)])))}\n   ready ${JSON.stringify(m.ready)}`)
      if (engine === 'codex') { assert.ok(m.list.codex?.length > 0, 'codex debug models 로 목록을 읽는다'); assert.equal(m.ready.codex, false, '로그인하지 않은 Codex') }
      for (const k of ['claude-code', 'codex']) { assert.match(m.cli[k].ver, /^\d+\.\d+\.\d+/); assert.equal(m.cli[k].how, 'npm'); assert.equal(m.cli[k].state, 'ok') }
      assert.equal(e.phase, 'error'); assert.match(e.error, /401|unauthorized|not logged in|log ?in|authenticat/i, '로그인 오류여야 한다(설정 · 인자 오류가 아니라)')
    } catch (x) { bad.push(`${engine}: ${x.message}`) } finally { console.log(b.out); b.stop(); pes.close(); await new Promise((r) => setTimeout(r, 1500)) }
  }
  if (bad.length) { console.error('실패\n' + bad.join('\n')); process.exit(1) }
  console.log('통과'); process.exit(0)
}

// ── 올리기 · 되돌리기 ──
const e = kind === 'claude' ? 'claude-code' : 'codex', home = homedir()
const vers = JSON.parse(sh(findNpm(), ['view', PKG[kind], 'versions', '--json'])).filter((v) => /^\d+\.\d+\.\d+$/.test(v)).sort(cmpVer)
const latest = verOf(sh(findNpm(), ['view', PKG[kind], 'dist-tags.latest'])), prev = vers.filter((v) => cmpVer(v, latest) < 0).at(-1)
let bin
if (how === 'npm') { const prefix = join(tempHome(), 'npm 폴더'); npmPut(prefix, `${PKG[kind]}@${prev}`); bin = npmBin(prefix, kind) }
else {
  const ps = (c, env) => sh('powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', c], env)
  if (kind === 'claude') { console.log(W ? ps(`& ([scriptblock]::Create((irm https://claude.ai/install.ps1))) ${prev}`) : sh('/bin/bash', ['-c', `curl -fsSL https://claude.ai/install.sh | bash -s ${prev}`])); bin = join(home, '.local', 'bin', W ? 'claude.exe' : 'claude') }
  else {
    const env = { CODEX_RELEASE: prev, CODEX_NON_INTERACTIVE: '1' }
    console.log(W ? ps('irm https://chatgpt.com/codex/install.ps1 | iex', env) : sh('/bin/sh', ['-c', 'curl -fsSL https://chatgpt.com/codex/install.sh | sh'], env)); bin = W ? join(process.env.LOCALAPPDATA, 'Programs', 'OpenAI', 'Codex', 'bin', 'codex.exe') : join(home, '.local', 'bin', 'codex')
  }
  process.env.PATH = dirname(bin) + delimiter + process.env.PATH
}
assert.ok(existsSync(bin), `깔린 자리: ${bin}`); console.log('실제 자리:', realpathSync(bin))
const logs = [], state = join(tempHome(), 'cli.json')
let spoil = false // 참이면 최신 버전의 도움말을 가려 「인자가 없어진 새 버전」으로 보이게 한다 — 되돌리기 명령은 진짜로 돈다
const make = () => createCli({ file: state, home, off: false, bin: (x) => (x === e && existsSync(bin) ? bin : null), npm: findNpm, settings: () => null, log: (s) => { logs.push(s); console.log(new Date().toISOString(), s) },
  spawn: (f, a, o) => { if (spoil && /--help/.test(a.join(' ')) && verOf(version()) === latest) return spawn(process.execPath, ['-e', ''], { ...o, windowsVerbatimArguments: false }); return spawn(f, a, o) } })
const version = () => { try { return sh(bin, ['--version']) } catch { return '' } }
const look = async (c) => { const v = (await c.info())[e]; console.log('상태', JSON.stringify(v)); return v }

let c = make(), v = await look(c)
assert.equal(v.ver, prev); assert.equal(v.how, how); assert.equal(v.state, 'wait', '한 판 앞이면 올릴 것이 있다')
assert.equal(await c.upgrade(e), true); v = await look(c)
assert.equal(v.state, 'ok'); assert.ok(cmpVer(v.ver, prev) > 0); console.log(`올리기 통과: ${prev} → ${v.ver}`)
// 되돌리기 — 다시 앞 버전에서 시작해, 새 버전을 못 쓰는 것으로 만든다
const put = how === 'npm' ? () => npmPut(W ? dirname(bin) : dirname(dirname(bin)), `${PKG[kind]}@${prev}`)
  : kind === 'claude' ? () => sh(bin, ['install', prev]) : () => (W ? sh('powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', 'irm https://chatgpt.com/codex/install.ps1 | iex'], { CODEX_RELEASE: prev, CODEX_NON_INTERACTIVE: '1' }) : sh('/bin/sh', ['-c', 'curl -fsSL https://chatgpt.com/codex/install.sh | sh'], { CODEX_RELEASE: prev, CODEX_NON_INTERACTIVE: '1' }))
put(); c = make(); assert.equal((await look(c)).ver, prev)
spoil = true; await c.upgrade(e); spoil = false
v = await look(c); assert.equal(v.ver, prev, '앞 버전으로 돌아왔다'); assert.equal(v.state, 'failed'); assert.ok(logs.some((l) => /되돌렸어요/.test(l)))
console.log(`되돌리기 통과: ${latest} → ${v.ver}`)
