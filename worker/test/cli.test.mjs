// cli.mjs 시험 — 깔린 방법 알아내기 · 최신 확인 · 올리기 · 되돌리기. 실행 파일은 모두 가짜이고 바깥 주소는 부르지 않는다. Windows 갈래는 흉내다(win-sim.mjs)
import test from 'node:test'
import assert from 'node:assert/strict'
import { chmodSync, existsSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { cmdLine, codexIn, cmpVer, createCli, howInstalled, verOf } from '../cli.mjs'
import { winSpawn } from './win-sim.mjs'
import { execFileSync, spawn } from 'node:child_process'
import { calls, put, REAL_WIN, script, tempHome } from './kit.mjs'

// 진짜 Windows 에서는 Windows 갈래만 흉내 없이 돌린다. macOS 갈래(심볼릭 링크 · 셸 스크립트)는 macOS 에서만
const here = (win) => ({ skip: REAL_WIN && !win ? 'macOS 갈래' : false })
const W = REAL_WIN // 양쪽에 다 있는 규칙을 볼 때 쓰는 설치 꼴
const NPMISH = W ? { how: 'npm-win', win: true } : { how: 'npm' }, NATIVEISH = W ? { how: 'native-win', win: true } : {}

const NATIVE = 'https://downloads.claude.ai/claude-code-releases/', NPM = 'https://registry.npmjs.org/', DAY = 86_400_000
/** 가짜 설치 하나와 createCli 를 묶는다 */
function rig({ kind = 'claude', how = 'native', ver = '2.1.300', extra, win = false, net, plan = {}, settings = null, off = false, env = {} } = {}) {
  const home = tempHome(), e = kind === 'claude' ? 'claude-code' : 'codex', it = put(home, kind, how, ver, extra), log = join(home, 'fake.log'), planFile = join(home, 'plan.json')
  const npm = script(join(home, 'node', win ? 'npm.cmd' : 'npm'), 'npm', 'x')
  const r = { home, e, it, logs: [], asked: [], t: Date.now(), net: net ?? {}, bin: it.bin }
  r.plan = (v) => writeFileSync(planFile, JSON.stringify(v)); r.plan(plan)
  Object.assign(process.env, { PES_FAKE_LOG: log, PES_FAKE_PLAN: planFile, PES_FAKE_NPM: '11.20.0', PES_SIM_PS: ':', ...(W ? {} : { comspec: 'cmd.exe' }), DISABLE_AUTOUPDATER: '', DISABLE_UPDATES: '', ...env })
  r.make = () => createCli({ file: join(home, 'cli.json'), home, off, win, spawn: win && !W ? winSpawn : undefined, now: () => r.t, log: (s) => r.logs.push(s), settings: () => settings, npm: () => npm,
    bin: (x) => (x === e && existsSync(r.bin) ? r.bin : null),
    fetch: async (u) => { r.asked.push(String(u)); const v = r.net[u]; if (v == null) throw new TypeError('fetch failed'); return new Response(typeof v === 'string' ? v : JSON.stringify(v)) } })
  r.cli = r.make(); r.calls = () => calls(log); r.did = (k, w) => r.calls().filter((c) => c.kind === k && c.a[0] === w)
  r.look = async () => (await r.cli.info())[e]
  return r
}
const LATEST = { [`${NATIVE}latest`]: '2.1.358', [`${NATIVE}stable`]: '2.1.352', [`${NPM}@anthropic-ai/claude-code/latest`]: { version: '2.1.358' }, [`${NPM}@openai/codex/latest`]: { version: '0.180.0' }, 'https://releases.openai.com/codex/channels/latest': { tag_name: 'rust-v0.180.0' },
  'https://formulae.brew.sh/api/cask/claude-code.json': { version: '2.1.352' }, 'https://formulae.brew.sh/api/cask/codex.json': { version: '0.180.0' } }

test('버전 글자 읽기 · 견주기', () => {
  assert.equal(verOf('2.1.358 (Claude Code)'), '2.1.358'); assert.equal(verOf('codex-cli 0.180.0'), '0.180.0'); assert.equal(verOf('rust-v0.181.0-alpha.2'), '0.181.0-alpha.2'); assert.equal(verOf('<html>'), '')
  assert.ok(cmpVer('2.1.99', '2.1.100') < 0); assert.ok(cmpVer('0.180.0', '0.172.3') > 0); assert.equal(cmpVer('1.2.3', '1.2.3'), 0); assert.ok(cmpVer('0.181.0-alpha.2', '0.181.0') < 0)
})
test('Windows .cmd 는 cmd.exe 로 싼다 — 그 밖은 받은 그대로', () => {
  const args = ['-p', '']
  const [f, a, o] = cmdLine('C:\\Users\\홍 길동\\npm\\codex.cmd', args, true)
  assert.match(f, /cmd(\.exe)?$/i); assert.equal(o.windowsVerbatimArguments, true); assert.equal(a.at(-1), '""C:\\Users\\홍 길동\\npm\\codex.cmd" "-p" """')
  assert.deepEqual(cmdLine('C:\\x\\claude.exe', args, true), ['C:\\x\\claude.exe', args, {}]); assert.deepEqual(cmdLine('/x/a.cmd', args, false), ['/x/a.cmd', args, {}])
  assert.throws(() => cmdLine('C:\\x\\a.cmd', ['a\r\nb'], true)); assert.throws(() => cmdLine('C:\\x\\a.cmd', ['a\nb'], true))
})
// 진짜 Windows 에서는 진짜 cmd.exe 를 거친다
const TOUGH = ['', ' ', '빈칸 든 글', 'shell_environment_policy.exclude=["PES_MCP_TOKEN"]', 'mcp_servers.pes.url="https://x.test/mcp?a=1&b=2"', 'permissions.pes={filesystem={":root"="read"}}', '%PATH%', '100%', '%%', '%PES_CANARY%', '!PES_CANARY!', '^', '^^&', 'a&b', 'a|b', 'a>b<c', '(x)', 'Bash(kosis:*)', 'opus[1m]', "it's", '"', '""', 'a"b', '\\', 'C:\\끝 폴더\\', '\\"', 'a\\\\"b', '`$(x)`', '*', '?', ';,=']
test('Windows .cmd: 까다로운 인자가 글자 그대로 닿는다', { timeout: 60_000 }, async () => {
  process.env.PES_CANARY = 'LEAK'
  const h = tempHome(), log = join(h, 'fake.log'), bin = script(join(h, 'A & B (x) %PES_CANARY%', 'codex.cmd'), 'codex', join(h, 'none.json')); process.env.PES_FAKE_LOG = log
  const go = (args) => new Promise((ok) => { const [f, a, x] = cmdLine(bin, args, true); const c = (W ? spawn : winSpawn)(f, a, { stdio: 'ignore', ...x }); c.on('close', ok) })
  await go(TOUGH); assert.deepEqual(calls(log)[0]?.a, TOUGH)
})
test('Windows .cmd: 모델 이름 자리에 셸 명령을 끼워 넣어도 돌지 않는다', { timeout: 60_000 }, async () => {
  const h = tempHome(), log = join(h, 'fake.log'), bin = script(join(h, 'codex.cmd'), 'codex', join(h, 'none.json')), made = join(h, 'made.txt'); process.env.PES_FAKE_LOG = log
  const evil = [`" & echo x> "${made}`, `& echo x>${made}`, `"&echo x>${made}&"`, `^" & echo x>${made}`, `%comspec:~-1%"&echo x>${made}`, `\\"&echo x>${made}`, `x"|echo x>${made}`]
  for (const e of evil) await new Promise((ok) => { const [f, a, x] = cmdLine(bin, ['-m', e], true); (W ? spawn : winSpawn)(f, a, { stdio: 'ignore', cwd: h, ...x }).on('close', ok) })
  assert.equal(existsSync(made), false); assert.deepEqual(calls(log).map((c) => c.a[1]), evil)
})
test('Codex 로그인 판정', () => { assert.equal(codexIn('Logged in using ChatGPT'), true); assert.equal(codexIn('Not logged in\n'), false); assert.equal(codexIn(''), false) })
for (const [kind, how, want, win] of [['claude', 'native', 'native'], ['claude', 'npm', 'npm'], ['claude', 'brew', 'brew'], ['claude', 'other', 'other'], ['codex', 'native', 'native'], ['codex', 'npm', 'npm'], ['codex', 'brew', 'brew'], ['codex', 'other', 'other'],
  ['claude', 'native-win', 'native', true], ['claude', 'npm-win', 'npm', true], ['codex', 'npm-win', 'npm', true], ['codex', 'native', 'native', true], ['claude', 'other', 'other', true]])
  test(`깔린 방법: ${win ? 'Windows' : 'macOS'} ${kind} ${how} → ${want}`, here(win && how !== 'native' && how !== 'other'), () => { const h = tempHome(), { bin, prefix } = put(h, kind, how, '1.0.0'), r = howInstalled(kind === 'claude' ? 'claude-code' : 'codex', bin, { home: h, win: !!win }); assert.equal(r.how, want); assert.equal(r.prefix, prefix) })

for (const [name, o, to, cmd] of [
  ['macOS claude 공식 설치', {}, '2.1.358', ['claude', ['update']]],
  ['macOS claude npm', { how: 'npm' }, '2.1.358', ['npm', ['install', '-g', '@anthropic-ai/claude-code@latest', '--prefix']]],
  ['macOS codex 공식 설치', { kind: 'codex', ver: '0.172.0' }, '0.180.0', ['codex', ['update']]],
  ['macOS codex npm', { kind: 'codex', how: 'npm', ver: '0.172.0' }, '0.180.0', ['npm', ['install', '-g', '@openai/codex@latest', '--prefix']]],
  ['Windows claude npm', { how: 'npm-win', win: true }, '2.1.358', ['npm', ['install', '-g', '@anthropic-ai/claude-code@latest', '--prefix']]],
  ['Windows codex npm', { kind: 'codex', how: 'npm-win', win: true, ver: '0.172.0' }, '0.180.0', ['npm', ['install', '-g', '@openai/codex@latest', '--prefix']]],
])
  test(`올리기: ${name}`, here(o.win), async () => {
    const r = rig({ ...o, net: LATEST, plan: { to } }), was = o.ver ?? '2.1.300', how = (o.how ?? 'native').replace('-win', '')
    assert.deepEqual(await r.look(), { ver: was, latest: to, state: 'wait', how }); assert.equal(r.cli.next(), r.e)
    assert.equal(await r.cli.upgrade(r.e), true)
    assert.deepEqual(await r.look(), { ver: to, latest: to, state: 'ok', how }); assert.equal(r.cli.next(), null)
    const c = r.did(cmd[0], cmd[1][0]); assert.equal(c.length, 1); assert.deepEqual(c[0].a.slice(0, cmd[1].length), cmd[1])
    if (cmd[0] === 'npm') assert.equal(c[0].a[c[0].a.indexOf('--prefix') + 1], r.it.prefix)
  })
test('최신이면 아무것도 하지 않는다', async () => { const r = rig({ ...NATIVEISH, ver: '2.1.358', net: LATEST }); assert.equal((await r.look()).state, 'ok'); assert.equal(r.cli.next(), null) })
test('설치되지 않은 AI 는 알리지 않는다', async () => { const r = rig({ ...NATIVEISH, net: LATEST }); assert.deepEqual(Object.keys(await r.cli.info()), ['claude-code']) })
for (const [name, o] of [['Homebrew claude', { mac: true, how: 'brew' }], ['Homebrew codex', { mac: true, kind: 'codex', how: 'brew', ver: '0.172.0' }], ['알 수 없는 방법', { how: 'other', win: W }], ['끄기', { ...NATIVEISH, off: true }], ['Claude Code 업데이트를 꺼 둔 사용자', { ...NATIVEISH, settings: { env: { DISABLE_AUTOUPDATER: '1' } } }], ['update 명령이 없는 옛 Codex', { mac: true, kind: 'codex', ver: '0.100.0', extra: { noUpdate: true } }],
  ['npm 12.0 의 claude', { ...NPMISH, env: { PES_FAKE_NPM: '12.0.1' } }]])
  test(`사람이 올려야 함: ${name}`, here(!o.mac), async () => {
    const r = rig({ ...o, net: LATEST }), v = await r.look()
    assert.equal(v.state, 'manual'); assert.equal(r.cli.next(), null); assert.equal(await r.cli.upgrade(r.e), false)
    assert.equal(r.calls().some((c) => c.a[0] === 'update' || c.a[0] === 'install'), false)
  })
test('쓰기 권한이 없는 npm 폴더는 manual — 관리자 권한을 쓰지 않는다', async (t) => {
  const r = rig({ kind: 'codex', ...NPMISH, ver: '0.172.0', net: LATEST }), d = join(r.it.prefix, ...(W ? [] : ['lib']), 'node_modules', '@openai')
  if (W) { execFileSync('icacls', [d, '/deny', '*S-1-1-0:(WD,AD)']); t.after(() => execFileSync('icacls', [d, '/remove:d', '*S-1-1-0'])) } else { chmodSync(d, 0o555); t.after(() => chmodSync(d, 0o755)) }
  assert.equal((await r.look()).state, 'manual')
})
test('npm 12.1 부터는 Claude Code 의 설치 스크립트만 허용한다', async () => { const r = rig({ ...NPMISH, net: LATEST, plan: { to: '2.1.358' }, env: { PES_FAKE_NPM: '12.1.0' } }); await r.look(); await r.cli.upgrade(r.e); assert.ok(r.did('npm', 'install')[0].a.includes('--allow-scripts=@anthropic-ai/claude-code')) })
test('stable 채널을 고른 사용자는 stable 버전을 따른다', async () => { const r = rig({ ...NATIVEISH, ver: '2.1.352', net: LATEST, settings: { autoUpdatesChannel: 'stable' } }); assert.deepEqual(await r.look(), { ver: '2.1.352', latest: '2.1.352', state: 'ok', how: 'native' }) })

test('최신을 확인하지 못하면 ok · 빈 글 — 하루 뒤에만 다시 묻고, 다시 켜져도 그렇다', async () => {
  const r = rig({ ...NATIVEISH, net: {} })
  assert.deepEqual(await r.look(), { ver: '2.1.300', latest: '', state: 'ok', how: 'native' }); assert.equal(r.asked.length, 1)
  r.net = LATEST; r.t += 2 * 3_600_000; r.cli = r.make(); assert.equal((await r.look()).latest, ''); assert.equal(r.asked.length, 1)
  r.t += DAY; r.cli = r.make(); assert.equal((await r.look()).state, 'wait'); assert.equal(r.asked.length, 2)
})
test('웹 화면 같은 엉뚱한 답은 버전으로 읽지 않는다', async () => { const r = rig({ kind: 'codex', ...NPMISH, ver: '0.172.0', net: { [`${NPM}@openai/codex/latest`]: '<html>9.9.9</html>' } }); assert.equal((await r.look()).latest, '') })
test('올리다 실패 → 쓰던 버전 그대로 failed, 같은 버전은 하루 뒤에만 다시', async () => {
  const r = rig({ kind: 'codex', how: 'npm-win', win: true, ver: '0.172.0', net: LATEST, plan: { to: '0.180.0', fail: 'npm error code EBUSY' } })
  await r.look(); await r.cli.upgrade(r.e)
  assert.deepEqual(await r.look(), { ver: '0.172.0', latest: '0.180.0', state: 'failed', how: 'npm' }); assert.equal(r.cli.next(), null); assert.ok(r.logs.some((l) => /EBUSY/.test(l)))
  r.cli = r.make(); assert.equal((await r.look()).state, 'failed')
  r.t += DAY + 1; r.plan({ to: '0.180.0' }); assert.equal((await r.look()).state, 'wait'); await r.cli.upgrade(r.e); assert.equal((await r.look()).state, 'ok')
})
test('명령은 끝났는데 버전이 그대로면 failed', async () => { const r = rig({ ...NPMISH, net: LATEST, plan: { same: true } }); await r.look(); assert.equal(await r.cli.upgrade(r.e), false); assert.equal((await r.look()).state, 'failed') })
for (const [name, o, plan] of [['실행되지 않는 새 버전(npm)', NPMISH, { broken: true }], ['인자가 없어진 새 버전(공식 설치)', { mac: true }, { noFlag: '--restricted' }], ['로그인이 풀린 새 버전(npm)', NPMISH, { login: false }], ['인자가 없어진 새 버전(Windows npm)', { how: 'npm-win', win: true }, { noFlag: '--strict-mcp-config' }]])
  test(`쓰던 버전으로 되돌린다: ${name}`, here(!o.mac), async () => {
    const r = rig({ ...o, net: LATEST, plan: { to: '2.1.358', ...plan } })
    await r.look(); await r.cli.upgrade(r.e)
    const v = await r.look(); assert.equal(v.ver, '2.1.300'); assert.equal(v.state, 'failed'); assert.ok(r.logs.some((l) => /되돌렸어요/.test(l)), r.logs.join('\n'))
    r.t += 3 * DAY; assert.equal((await r.look()).state, 'failed') // 이 버전은 다시 하지 않는다
    r.net = { ...LATEST, [`${NATIVE}latest`]: '2.1.359', [`${NPM}@anthropic-ai/claude-code/latest`]: { version: '2.1.359' } }; r.t += DAY; assert.equal((await r.look()).state, 'wait') // 다음 버전은 한다
  })
test('원래 없던 인자 · 원래 로그아웃이면 되돌리지 않는다', async () => { const r = rig({ ...NPMISH, extra: { noFlag: '--restricted', login: false }, net: LATEST, plan: { to: '2.1.358', noFlag: '--restricted', login: false } }); await r.look(); await r.cli.upgrade(r.e); assert.equal((await r.look()).state, 'ok') })
test('Windows: 터미널에서 쓰는 중이면 건드리지 않고 한 시간 뒤에 다시 본다', async (t) => {
  const r = rig({ kind: 'codex', how: 'npm-win', win: true, ver: '0.172.0', net: LATEST, plan: { to: '0.180.0' } })
  const using = join(r.it.prefix, 'node_modules', '@openai', 'codex', 'vendor', 'codex.exe')
  process.env.PES_SIM_PS = `echo '${using}'`
  if (W) { // 진짜로 그 자리의 codex.exe 를 띄워 둔다
    script(using, 'codex', 'none'); writeFileSync(using + '.args', `${process.execPath}\n-e "setInterval(() => {}, 1000)"\n`)
    const c = spawn(using, [], { stdio: 'ignore' }), over = new Promise((ok) => c.on('close', ok)); r.kill = () => { try { execFileSync('taskkill', ['/pid', String(c.pid), '/T', '/F'], { stdio: 'ignore' }) } catch {} return over }; t.after(r.kill)
    await new Promise((ok) => setTimeout(ok, 1000))
  }
  await r.look(); assert.equal(await r.cli.upgrade(r.e), false); assert.equal(r.did('npm', 'install').length, 0); assert.equal(r.cli.next(), null)
  await r.kill?.()
  process.env.PES_SIM_PS = "echo 'C:/Program Files/WindowsApps/Codex/codex.exe'"; r.t += 3_700_000; await r.look(); assert.equal(r.cli.next(), 'codex'); assert.equal(await r.cli.upgrade(r.e), true)
})
test('Windows: claude update 가 claude.exe 를 옮겨 놓고 실패하면 이름을 되돌린다', async () => {
  const r = rig({ how: 'native-win', win: true, net: LATEST }); r.plan({ to: '2.1.358', lostExe: r.bin })
  await r.look(); await r.cli.upgrade(r.e); assert.ok(existsSync(r.bin)); assert.equal((await r.look()).state, 'failed'); assert.equal((await r.look()).ver, '2.1.300')
})
test('적어 두는 파일이 깨져 있어도 돈다', async () => { const r = rig({ ...NATIVEISH, net: LATEST }); writeFileSync(join(r.home, 'cli.json'), '{깨짐'); r.cli = r.make(); assert.equal((await r.look()).state, 'wait') })
