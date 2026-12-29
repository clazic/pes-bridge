// 진짜 Claude Code · Codex 로 보는 확인 — GitHub Actions 의 버리는 컴퓨터에서만 돈다(설치를 바꾸므로 개발 컴퓨터에서는 돌지 않는다). 로그인 · 비밀값은 쓰지 않는다.
//   node real.mjs run                    최신 버전을 npm 으로 깔고 브리지를 가짜 PES 서버에 붙여, 모델 목록을 읽고 일을 띄우면 「로그인」 오류까지 가는지
//   node real.mjs up <claude|codex> <npm|native>   한 판 앞 버전을 깔고 브리지의 코드로 올렸다가, 새 버전을 못 쓰는 것으로 만들어 그대로 두는지
//   node real.mjs cut <claude|codex> <npm|native>  올리는 도중에 브리지를 강제로 끄고(받는 중 · 자리를 바꾸는 중), 다시 켰을 때 쓰던 버전으로 도는지
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync } from 'node:fs'
import { createServer } from 'node:http'
import { homedir } from 'node:os'
import { delimiter, dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { cmpVer, createCli, verOf } from '../cli.mjs'
import { fakePes } from './fake-pes.mjs'
import { bridge, cmdLine, codexIn, PKG, tempHome, until } from './kit.mjs'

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
      for (const k of ['claude-code', 'codex']) { assert.match(m.cli[k].ver, /^\d+\.\d+\.\d+/); assert.equal(m.cli[k].how, 'npm'); assert.equal(m.cli[k].state, 'ok'); assert.equal(m.cli[k].guide, '') }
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
const ps = (c, env) => sh('powershell.exe', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', c], env), prefix = join(tempHome(), 'npm 폴더')
const bin = how === 'npm' ? npmBin(prefix, kind) : kind === 'claude' ? join(home, '.local', 'bin', W ? 'claude.exe' : 'claude') : W ? join(process.env.LOCALAPPDATA, 'Programs', 'OpenAI', 'Codex', 'bin', 'codex.exe') : join(home, '.local', 'bin', 'codex')
const version = () => { try { return verOf(sh(bin, ['--version'])) } catch { return '' } }
/** 앞 버전을 깐다 — 사용자가 까는 방법 그대로 */
function put() {
  if (how === 'npm') npmPut(prefix, `${PKG[kind]}@${prev}`)
  else if (kind === 'codex') { const env = { CODEX_RELEASE: prev, CODEX_NON_INTERACTIVE: '1' }; console.log(W ? ps('irm https://chatgpt.com/codex/install.ps1 | iex', env) : sh('/bin/sh', ['-c', 'curl -fsSL https://chatgpt.com/codex/install.sh | sh'], env)) }
  else if (existsSync(bin)) console.log(sh(bin, ['install', prev]))
  else console.log(W ? ps(`& ([scriptblock]::Create((irm https://claude.ai/install.ps1))) ${prev}`) : sh('/bin/bash', ['-c', `curl -fsSL https://claude.ai/install.sh | bash -s ${prev}`]))
}
/** 앞 버전이 정말 깔릴 때까지 — Windows 의 Claude Code 는 파일을 바꾸지 못하고도 「깔았다」고 끝나는 때가 있다. 앞 시험이 남긴 프로그램이 있으면 그것은 브리지의 잘못이므로 다시 하지 않는다 */
function ready() {
  for (let i = 1; ; i++) {
    put(); const v = version(); if (v === prev) return
    console.log(`앞 버전을 깔지 못했다(${i}번째): ${v || '없음'}`, readdirSync(dirname(bin), { withFileTypes: true }).map((f) => `${f.name} ${f.isFile() ? lstatSync(join(dirname(bin), f.name)).size : ''}`))
    if (W) { const left = ps(`Get-Process ${kind} -ErrorAction SilentlyContinue | ForEach-Object { "$($_.Id) $($_.StartTime) $($_.Path)" }`).trim(); assert.equal(left, '', '남은 프로그램이 없다') }
    assert.ok(i < 3, `앞 버전 ${prev} 을 깔지 못했다`)
  }
}
if (how === 'native') process.env.PATH = dirname(bin) + delimiter + process.env.PATH
ready(); console.log('실제 자리:', realpathSync(bin))
const logs = [], state = join(tempHome(), 'cli.json')
let part = null // 값이 있으면 새 버전을 받는 npm 에 이 환경을 준다 — 이 컴퓨터용 실행 파일만 주지 않는 저장소
let spoil = false // 참이면 새 버전의 도움말에서 브리지가 쓰는 인자 하나를 지워 「인자가 없어진 새 버전」으로 보이게 한다 — 되돌리기는 진짜로 돈다
const GONE = kind === 'claude' ? '--restricted' : '--ignore-rules'
const make = () => createCli({ file: state, home, off: false, bin: (x) => (x === e && existsSync(bin) ? bin : null), npm: findNpm, cmdLine, codexIn, log: (s) => { logs.push(s); console.log(new Date().toISOString(), s) },
  spawn: (f, a, o) => {
    const line = [f, ...a].join(' '), c = spawn(f, a, part && / install\b|"install"/.test(line) && line.includes('.pes-') ? { ...o, env: { ...o.env, ...part } } : o)
    if (!spoil || !/--help/.test(line) || !(how === 'npm' ? line.includes('.pes-') : version() === latest)) return c
    const on = c.stdout.on.bind(c.stdout); let all = ''
    c.stdout.on = (ev, g) => { if (ev !== 'data') return on(ev, g); on('data', (d) => { all += d }); c.on('close', () => g(all.replaceAll(GONE, '--x'))); return c.stdout }
    return c
  } })
const look = async (c) => { const v = (await c.info())[e]; console.log('상태', JSON.stringify(v)); return v }
// 보관하는 폴더와 크기
const at0 = realpathSync(bin), keepDir = join(how === 'npm' ? join(prefix, ...(W ? [] : ['lib']), 'node_modules') : kind === 'codex' ? join(/^(.*[\\/]standalone)[\\/]/.exec(at0)[1]) : W ? dirname(bin) : dirname(dirname(at0)), `.pes-${kind}`)
const sizeOf = (p) => { try { const s = lstatSync(p); return s.isDirectory() ? readdirSync(p).reduce((n, f) => n + sizeOf(join(p, f)), 0) : s.size } catch { return 0 } }, mb = (n) => `${(n / 1e6).toFixed(1)}MB`

if (mode === 'up') {
  let c = make(), v = await look(c)
  assert.equal(v.ver, prev); assert.equal(v.how, how); assert.equal(v.state, 'wait', '한 판 앞이면 올릴 것이 있다')
  assert.equal(await c.upgrade(e), true); v = await look(c)
  assert.equal(v.state, 'ok'); assert.ok(cmpVer(v.ver, prev) > 0); assert.equal(existsSync(keepDir), false); console.log(`올리기 통과: ${prev} → ${v.ver}`)
  // 되돌리기 — 다시 앞 버전에서 시작해, 새 버전을 못 쓰는 것으로 만든다
  ready(); c = make(); assert.equal((await look(c)).ver, prev)
  spoil = true; await c.upgrade(e); spoil = false
  v = await look(c); assert.equal(v.ver, prev, '앞 버전으로 돈다'); assert.equal(v.state, 'failed'); assert.equal(v.how, how); assert.equal(v.guide, 'bad', '못 쓰는 버전을 받으라고 안내하지 않는다')
  assert.ok(logs.some((l) => l.includes('인자가 없어졌어요'))); if (how === 'native') assert.ok(logs.some((l) => /되돌렸어요/.test(l)))
  assert.equal(version(), prev); assert.equal(existsSync(keepDir), false); console.log(`되돌리기 통과: ${latest} → ${v.ver}`)
  if (how === 'npm') { // 실행 파일을 받지 못한 새 버전 — 쓰던 것은 그대로고, 그 버전을 굳히지 않는다
    let hid = 0; const reg = createServer((q, r) => { if (/(darwin|linux|win32)-[^/]*\.tgz$/.test(q.url)) { hid++; r.writeHead(404).end() } else r.writeHead(302, { location: `https://registry.npmjs.org${q.url}` }).end() })
    await new Promise((ok) => reg.listen(0, '127.0.0.1', ok))
    rmSync(state, { force: true }); logs.length = 0; c = make(); await look(c); part = { npm_config_registry: `http://127.0.0.1:${reg.address().port}/`, npm_config_cache: join(tempHome(), 'npm-cache') }; await c.upgrade(e); part = null; reg.close(); v = await look(c)
    assert.ok(hid > 0, '실행 파일을 주지 않은 적이 있다')
    assert.ok(logs.some((l) => l.includes('실행 파일을 받지 못했어요')), logs.join('\n')); assert.deepEqual([v.ver, v.state, v.guide], [prev, 'failed', 'other']); assert.equal(version(), prev)
    const m = JSON.parse(readFileSync(state, 'utf8'))[e]; assert.equal(m.tried.bad, undefined); assert.equal(m.tried.part, true); assert.equal(existsSync(keepDir), false); console.log('실행 파일을 받지 못한 때 통과')
  }
  process.exit(0)
}

// ── 도중에 끊기 ──
const doing = () => { try { return JSON.parse(readFileSync(state, 'utf8'))[e]?.doing } catch { return null } }
const start = (at) => {
  rmSync(state, { force: true }); let out = ''
  const p = spawn(process.execPath, [fileURLToPath(new URL('./crash.mjs', import.meta.url)), JSON.stringify({ e, at, o: { home, e, bin, npm: findNpm(), win: W, net: 'real', file: state, say: 1 } })], { stdio: ['ignore', 'pipe', 'inherit'] })
  p.stdout.on('data', (d) => { out += d }); const r = { p, over: false }; r.end = new Promise((ok) => p.on('close', () => { r.over = true; ok(Number(/끝 (\d+)/.exec(out)?.[1] ?? 0)) })); return r
}
let most = 0
/** 다시 켠 것처럼 되돌리고 본다 */
async function back(what) {
  const d = doing(), size = sizeOf(keepDir); most = Math.max(most, size)
  const c = make(), hurt = c.stuck(e); await c.recover()
  const v = version(); console.log(`== ${what}: 자리를 건드린 뒤 ${hurt} · 보관 폴더 ${mb(size)} · 다시 켠 뒤 ${v || '없음'}`)
  assert.ok(v === prev || (v === latest && !hurt && (!d || d.done)), `${what}: 버전 「${v}」`); assert.equal(existsSync(keepDir), false, '보관한 폴더가 남지 않는다'); assert.equal(c.pending(), false)
  await new Promise((ok) => setTimeout(ok, 5000)); assert.equal(version(), v, '남은 명령이 나중에 바꾸지 않는다'); assert.equal(existsSync(keepDir), false, '치운 폴더가 다시 생기지 않는다')
  if (v !== prev) ready()
  return { hurt, v }
}
console.log(`쓰던 것의 크기 ${mb(sizeOf(how === 'npm' ? join(dirname(keepDir), ...PKG[kind].split('/')) : kind === 'codex' ? /^(.*[\\/]releases[\\/][^\\/]+)/.exec(at0)[1] : at0))}`)
let cuts = 0
for (const ms of [500, 1500, 4000, 8000]) { // 받는 중
  const r = start(0); await until(() => doing() || r.over, 180_000, '올리기 시작'); await new Promise((ok) => setTimeout(ok, ms))
  if (how === 'npm' && !r.over) {
    const l = JSON.parse(sh(findNpm(), ['ls', '-g', '--json', '--prefix', prefix])); assert.deepEqual(Object.keys(l.dependencies ?? {}), [PKG[kind]], 'npm 에 다른 패키지로 보이지 않는다')
    const v = version(); if (!r.over && doing() && !doing().moves) assert.equal(v, prev, '받는 동안에도 쓰던 버전이 돈다') // 본 뒤에도 아직 받는 중일 때만
  }
  const cut = !r.over; r.p.kill('SIGKILL'); await r.end; if (cut) cuts++
  await back(cut ? `올리기 시작 ${ms}ms 뒤 끊음` : `${ms}ms 전에 이미 끝남`)
}
assert.ok(cuts > 0, '한 번은 받는 중에 끊어야 한다')
const n = await start(0).end; console.log(`파일을 바꾼 횟수 ${n}`); assert.ok(n > 8); assert.equal(version(), latest); ready()
let hurts = 0
for (let at = Math.max(1, n - 9); at <= n; at++) { assert.equal(await start(at).end, 0, '꺼져야 한다'); if ((await back(`${at}/${n}번째 파일을 바꾸기 직전에 끊음`)).hurt) hurts++ }
assert.ok(hurts >= 2, `자리를 건드린 뒤 끊은 횟수 ${hurts}`)
console.log(`끊기 통과: 받는 중 ${cuts}번 · 자리를 건드린 뒤 ${hurts}번 · 보관 폴더가 가장 컸을 때 ${mb(most)}`); process.exit(0)
