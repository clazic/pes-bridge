// cli.mjs 시험 — 깔린 방법 알아내기 · 최신 확인 · 올리기 · 되돌리기. 실행 파일은 모두 가짜이고 바깥 주소는 부르지 않는다. Windows 갈래는 흉내다(win-sim.mjs)
import test from 'node:test'
import assert from 'node:assert/strict'
import { chmodSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { winSpawn } from './win-sim.mjs'
import { execFileSync, spawn } from 'node:child_process'
import { calls, cmdLine, codexIn, npmAt, put, REAL_WIN, script, tempHome } from './kit.mjs'
import { options } from './rig.mjs'
import { cmpVer, createCli, howInstalled, verOf } from '../cli.mjs'

// 진짜 Windows 에서는 Windows 갈래만 흉내 없이 돌린다. macOS 갈래(심볼릭 링크 · 셸 스크립트)는 macOS 에서만
const here = (win) => ({ skip: REAL_WIN && !win ? 'macOS 갈래' : false })
const W = REAL_WIN // 양쪽에 다 있는 규칙을 볼 때 쓰는 설치 꼴
const NPMISH = W ? { how: 'npm-win', win: true } : { how: 'npm' }, NATIVEISH = W ? { how: 'native-win', win: true } : {}

const NATIVE = 'https://downloads.claude.ai/claude-code-releases/', NPM = 'https://registry.npmjs.org/', DAY = 86_400_000
/** 가짜 설치 하나와 createCli 를 묶는다 */
function rig({ kind = 'claude', how = 'native', ver = '2.1.300', extra, win = false, net, plan = {}, env = {}, rc = {}, ...more } = {}) {
  const home = tempHome(), e = kind === 'claude' ? 'claude-code' : 'codex', it = put(home, kind, how, ver, extra), log = join(home, 'fake.log'), planFile = join(home, 'plan.json'), npm = npmAt(home, win)
  const r = { home, e, it, logs: [], asked: [], t: Date.now(), net: { ...net }, bin: it.bin }
  r.plan = (v) => writeFileSync(planFile, JSON.stringify(v)); r.plan(plan); r.rc = (v) => { process.env.PES_FAKE_NPMRC = JSON.stringify(v) }
  // 함께 도는 시험이 없으니(한 파일 안은 차례로 돈다) 환경 변수로 준다
  r.env = { PES_FAKE_LOG: log, PES_FAKE_PLAN: planFile, PES_FAKE_NPM: '11.20.0', PES_FAKE_NPMRC: JSON.stringify(rc), PES_FAKE_PREFIX: it.prefix ?? '', PES_SIM_PS: ':', PES_SIM_REG: '', ...(W ? {} : { comspec: 'cmd.exe' }), DISABLE_AUTOUPDATER: '', DISABLE_UPDATES: '', CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: '', CLAUDE_CONFIG_DIR: '', CODEX_HOME: '', ...env }
  Object.assign(process.env, r.env)
  r.o = { home, e, bin: r.bin, npm, win, net: r.net }
  r.make = () => createCli({ ...options({ ...r.o, net: r.net, log: (s) => r.logs.push(s), asked: r.asked }), now: () => r.t, ...more })
  r.cli = r.make(); r.calls = () => calls(log); r.did = (k, w) => r.calls().filter((c) => c.kind === k && c.a[0] === w)
  r.look = async () => (await r.cli.info())[e]
  r.up = async () => { await r.look(); return r.cli.upgrade(e) }
  r.put = (f, v) => { mkdirSync(dirname(join(home, f)), { recursive: true }); writeFileSync(join(home, f), typeof v === 'string' ? v : JSON.stringify(v)) }
  /** 보관한 폴더(.pes-*)가 남았나 */
  r.left = () => { const l = [], go = (d, n) => { for (const x of readdirSync(d, { withFileTypes: true })) { if (/^\.pes-/.test(x.name)) l.push(x.name); else if (x.isDirectory() && n) go(join(d, x.name), n - 1) } }; go(home, 6); return l }
  /** AI 가 실제로 도는지 — 버전 */
  r.runs = () => { try { const [f, a, x] = cmdLine(r.bin, ['--version'], REAL_WIN); return verOf(execFileSync(f, a, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'], ...x })) } catch { return '' } }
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
  ['macOS claude npm', { how: 'npm' }, '2.1.358', ['npm', ['install', '-g', '@anthropic-ai/claude-code@2.1.358', '--prefix']]],
  ['macOS codex 공식 설치', { kind: 'codex', ver: '0.172.0' }, '0.180.0', ['codex', ['update']]],
  ['macOS codex npm', { kind: 'codex', how: 'npm', ver: '0.172.0' }, '0.180.0', ['npm', ['install', '-g', '@openai/codex@0.180.0', '--prefix']]],
  ['Windows claude npm', { how: 'npm-win', win: true }, '2.1.358', ['npm', ['install', '-g', '@anthropic-ai/claude-code@2.1.358', '--prefix']]],
  ['Windows codex npm', { kind: 'codex', how: 'npm-win', win: true, ver: '0.172.0' }, '0.180.0', ['npm', ['install', '-g', '@openai/codex@0.180.0', '--prefix']]],
])
  test(`올리기: ${name}`, here(o.win), async () => {
    const r = rig({ ...o, net: LATEST, plan: { to } }), was = o.ver ?? '2.1.300', how = (o.how ?? 'native').replace('-win', '')
    assert.deepEqual(await r.look(), { ver: was, latest: to, state: 'wait', how, guide: '' }); assert.equal(r.cli.next(), r.e)
    assert.equal(await r.cli.upgrade(r.e), true)
    assert.deepEqual(await r.look(), { ver: to, latest: to, state: 'ok', how, guide: '' }); assert.equal(r.cli.next(), null)
    const c = r.did(cmd[0], cmd[1][0]); assert.equal(c.length, 1); assert.deepEqual(c[0].a.slice(0, cmd[1].length), cmd[1])
    if (cmd[0] === 'npm') assert.match(c[0].a[c[0].a.indexOf('--prefix') + 1], /node_modules[\\/]\.pes-(claude|codex)[\\/]new$/) // 쓰던 자리에 바로 깔지 않는다
    assert.equal(r.runs(), to); assert.deepEqual(r.left(), [])
  })
test('최신이면 아무것도 하지 않는다', async () => { const r = rig({ ...NATIVEISH, ver: '2.1.358', net: LATEST }); assert.equal((await r.look()).state, 'ok'); assert.equal(r.cli.next(), null) })
test('설치되지 않은 AI 는 알리지 않는다', async () => { const r = rig({ ...NATIVEISH, net: LATEST }); assert.deepEqual(Object.keys(await r.cli.info()), ['claude-code']) })
for (const [name, o] of [['Homebrew claude', { mac: true, how: 'brew' }], ['Homebrew codex', { mac: true, kind: 'codex', how: 'brew', ver: '0.172.0' }], ['알 수 없는 방법', { how: 'other', win: W }], ['끄기', { ...NATIVEISH, off: true }], ['update 명령이 없는 옛 Codex', { mac: true, kind: 'codex', ver: '0.100.0', extra: { noUpdate: true } }],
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
test('stable 채널을 고른 사용자는 stable 버전을 따른다', async () => { const r = rig({ ...NATIVEISH, ver: '2.1.352', net: LATEST }); r.put('.claude/settings.json', { autoUpdatesChannel: 'stable' }); assert.deepEqual(await r.look(), { ver: '2.1.352', latest: '2.1.352', state: 'ok', how: 'native', guide: '' }) })

test('최신을 확인하지 못하면 ok · 빈 글 — 하루 뒤에만 다시 묻고, 다시 켜져도 그렇다', async () => {
  const r = rig({ ...NATIVEISH, net: {} })
  assert.deepEqual(await r.look(), { ver: '2.1.300', latest: '', state: 'ok', how: 'native', guide: '' }); assert.equal(r.asked.length, 1)
  r.net = LATEST; r.t += 2 * 3_600_000; r.cli = r.make(); assert.equal((await r.look()).latest, ''); assert.equal(r.asked.length, 1)
  r.t += DAY; r.cli = r.make(); assert.equal((await r.look()).state, 'wait'); assert.equal(r.asked.length, 2)
})
test('웹 화면 같은 엉뚱한 답은 버전으로 읽지 않는다', async () => { const r = rig({ kind: 'codex', ...NPMISH, ver: '0.172.0', rc: { 'view @openai/codex': '<html>9.9.9</html>' } }); assert.equal((await r.look()).latest, '') })
test('올리다 실패 → 쓰던 버전 그대로 failed, 같은 버전은 하루 뒤에만 다시', async () => {
  const r = rig({ kind: 'codex', how: 'npm-win', win: true, ver: '0.172.0', net: LATEST, plan: { to: '0.180.0', fail: 'npm error code EBUSY' } })
  await r.look(); await r.cli.upgrade(r.e)
  assert.deepEqual(await r.look(), { ver: '0.172.0', latest: '0.180.0', state: 'failed', how: 'npm', guide: 'cmd' }); assert.equal(r.cli.next(), null); assert.ok(r.logs.some((l) => /EBUSY/.test(l)))
  r.cli = r.make(); assert.equal((await r.look()).state, 'failed')
  r.t += DAY + 1; r.plan({ to: '0.180.0' }); assert.equal((await r.look()).state, 'wait'); await r.cli.upgrade(r.e); assert.equal((await r.look()).state, 'ok')
})
test('명령은 끝났는데 버전이 그대로면 failed', async () => { const r = rig({ ...NATIVEISH, net: LATEST, plan: { same: true } }); await r.look(); assert.equal(await r.cli.upgrade(r.e), false); assert.equal((await r.look()).state, 'failed') })
for (const [name, o, plan] of [['인자가 없어진 새 버전(공식 설치)', { mac: true }, { noFlag: '--restricted' }], ['로그인이 풀린 새 버전(npm)', NPMISH, { login: false }], ['인자가 없어진 새 버전(Windows npm)', { how: 'npm-win', win: true }, { noFlag: '--strict-mcp-config' }]])
  test(`쓰던 버전으로 되돌린다: ${name}`, here(!o.mac), async () => {
    const r = rig({ ...o, net: LATEST, plan: { to: '2.1.358', ...plan } })
    await r.look(); await r.cli.upgrade(r.e)
    const v = await r.look(); assert.equal(v.ver, '2.1.300'); assert.equal(v.state, 'failed'); assert.ok(r.logs.some((l) => /되돌렸어요|쓰던 버전\(2\.1\.300\)으로 계속해요/.test(l)), r.logs.join('\n'))
    r.t += 3 * DAY; assert.equal((await r.look()).state, 'failed') // 이 버전은 다시 하지 않는다
    r.net[`${NATIVE}latest`] = '2.1.359'; r.rc({ 'view @anthropic-ai/claude-code': '2.1.359' }); r.t += DAY; assert.equal((await r.look()).state, 'wait') // 다음 버전은 한다
  })
for (const [name, plan, guide] of [['실행되지 않음', { broken: true }, 'bad'], ['실행 파일을 받지 못함(끝 코드 0)', { part: true }, 'other']]) for (const [e, o] of [['Claude Code', NPMISH], ['Codex', { kind: 'codex', ver: '0.172.0', ...NPMISH }]])
  test(`npm 새 버전을 굳히지 않고 하루 뒤에 다시 받는다: ${e} ${name}`, async () => {
    const to = o.ver ? '0.180.0' : '2.1.358', r = rig({ ...o, net: LATEST, plan: { to, ...plan } }); await r.up()
    const v = await SAFE(r, o.ver); assert.deepEqual([v.state, v.guide], ['failed', guide]); if (plan.part) assert.ok(r.logs.some((l) => /실행 파일을 받지 못했어요/.test(l)), r.logs.join('\n'))
    assert.equal(r.cli.next(), null); r.t += DAY + 1; r.plan({ to }); assert.equal((await r.look()).state, 'wait'); await r.cli.upgrade(r.e); assert.equal(r.runs(), to)
  })
test('원래 없던 인자 · 원래 로그아웃이면 되돌리지 않는다', async () => { const r = rig({ ...NPMISH, extra: { noFlag: '--restricted', login: false }, net: LATEST, plan: { to: '2.1.358', noFlag: '--restricted', login: false } }); await r.look(); await r.cli.upgrade(r.e); assert.equal((await r.look()).state, 'ok') })
test('Windows: 터미널에서 쓰는 중이면 건드리지 않고 한 시간 뒤에 다시 본다', async (t) => {
  const r = rig({ kind: 'codex', how: 'npm-win', win: true, ver: '0.172.0', net: LATEST, plan: { to: '0.180.0' } })
  const using = join(r.it.prefix, 'node_modules', '@openai', 'codex', 'vendor', 'codex.exe')
  process.env.PES_SIM_PS = 'echo 1'
  if (W) { // 진짜로 그 자리의 codex.exe 를 띄워 둔다
    script(using, 'codex', 'none'); writeFileSync(using + '.args', `${process.execPath}\n-e "setInterval(() => {}, 1000)"\n`)
    const c = spawn(using, [], { stdio: 'ignore' }), over = new Promise((ok) => c.on('close', ok)); r.kill = () => { try { execFileSync('taskkill', ['/pid', String(c.pid), '/T', '/F'], { stdio: 'ignore' }) } catch {} return over }; t.after(r.kill)
    await new Promise((ok) => setTimeout(ok, 1000))
  }
  await r.look(); assert.equal(await r.cli.upgrade(r.e), false); assert.equal(r.did('npm', 'install').length, 0); assert.equal(r.cli.next(), null)
  await r.kill?.()
  process.env.PES_SIM_PS = 'echo 0'; r.t += 3_700_000; await r.look(); assert.equal(r.cli.next(), 'codex'); assert.equal(await r.cli.upgrade(r.e), true)
})
test('Windows: claude update 가 claude.exe 를 옮겨 놓고 실패하면 이름을 되돌린다', async () => {
  const r = rig({ how: 'native-win', win: true, net: LATEST }); r.plan({ to: '2.1.358', lostExe: r.bin })
  await r.look(); await r.cli.upgrade(r.e); assert.ok(existsSync(r.bin)); assert.equal((await r.look()).state, 'failed'); assert.equal((await r.look()).ver, '2.1.300')
})
test('적어 두는 파일이 깨져 있어도 돈다', async () => { const r = rig({ ...NATIVEISH, net: LATEST }); writeFileSync(join(r.home, 'cli.json'), '{깨짐'); r.cli = r.make(); assert.equal((await r.look()).state, 'wait') })

// ── 어떤 길로 실패해도 쓰던 AI 가 남는다 ──
const SAFE = async (r, was = '2.1.300') => { assert.equal(r.runs(), was, `쓰던 버전이 돌아야 한다\n${r.logs.join('\n')}`); assert.deepEqual(r.left(), []); const v = await r.look(); assert.equal(v.ver, was); return v }
const CODEX = { kind: 'codex', ver: '0.172.0' }
test('설치 스크립트를 꺼 둔 npm: Claude Code 는 올리지 않는다(manual)', async () => { const r = rig({ ...NPMISH, net: LATEST, plan: { to: '2.1.358' }, rc: { 'ignore-scripts': true } }); await r.up(); assert.equal((await SAFE(r)).state, 'manual'); assert.equal(r.did('npm', 'install').length, 0); assert.ok(r.logs.some((l) => /설치 스크립트/.test(l))) })
test('설치 스크립트를 꺼 둔 npm: 스크립트가 없는 Codex 는 올린다', async () => { const r = rig({ ...CODEX, ...NPMISH, net: LATEST, plan: { to: '0.180.0' }, rc: { 'ignore-scripts': true } }); await r.up(); assert.equal(r.runs(), '0.180.0') })
for (const rc of [{ omit: 'optional' }, { omit: 'dev,optional' }, { optional: false }]) for (const o of [{ ...NPMISH }, { ...CODEX, ...NPMISH }])
  test(`선택 의존성을 받지 않는 npm(${JSON.stringify(rc)}): ${o.kind ?? 'claude'} 는 manual`, async () => { const r = rig({ ...o, net: LATEST, plan: { to: '2.1.358' }, rc }); await r.up(); assert.equal((await SAFE(r, o.ver)).state, 'manual'); assert.equal(r.did('npm', 'install').length, 0) })
test('새 버전도 못 쓰고 예전 버전을 다시 받을 수도 없는 때(npm)', async () => { const r = rig({ ...NPMISH, net: LATEST, plan: { to: '2.1.358', broken: true, failBack: true } }); await r.up(); assert.equal((await SAFE(r)).state, 'failed') })
test('뒤처진 npm 거울이 낮은 버전을 깐다 → 그대로 두고, 매일 되풀이하지 않는다', async () => {
  const r = rig({ ...NPMISH, net: LATEST, plan: { to: '2.1.358', lower: '2.1.290' } }); await r.up(); assert.equal((await SAFE(r)).state, 'failed')
  const n = r.did('npm', 'install').length; r.t += 2 * DAY; assert.equal((await r.look()).state, 'failed'); assert.equal(r.cli.next(), null); assert.equal(r.did('npm', 'install').length, n)
})
test('npm 판의 최신은 그 npm 에 묻는다 — 거울이 더 낮으면 할 일이 없다', async () => { const r = rig({ ...NPMISH, net: LATEST, plan: { to: '2.1.358', lower: '2.1.290' }, rc: { 'view @anthropic-ai/claude-code': '2.1.290' } }); await r.up(); const v = await SAFE(r); assert.equal(v.state, 'ok'); assert.equal(v.latest, '2.1.290'); assert.equal(r.did('npm', 'install').length, 0) })
test('Windows 공식 설치: 새 claude.exe 가 실행되지 않으면 보관한 것을 놓는다', async () => { const r = rig({ how: 'native-win', win: true, net: LATEST }); r.plan({ to: '2.1.358', brokenExe: r.bin }); await r.up(); assert.equal((await SAFE(r)).state, 'failed') })
for (const [name, o] of [['macOS Claude Code', {}], ['Codex', { ...CODEX, win: W }]])
  test(`공식 설치 ${name}: 새것은 실행되지 않고 예전 것은 이미 지워졌어도 되돌린다`, here(o.win), async () => { const r = rig({ ...o, net: LATEST, plan: { to: o.ver ? '0.180.0' : '2.1.358', broken: true, prune: true } }); await r.up(); assert.equal((await SAFE(r, o.ver)).state, 'failed') })
for (const o of [NPMISH, { ...CODEX, win: W }]) test(`디스크에 자리가 모자라면 올리지 않는다: ${o.how ?? '공식 설치'}`, async () => { const r = rig({ ...o, net: LATEST, plan: { to: '2.1.358' }, free: () => 100 * 1024 ** 2 }); await r.up(); assert.equal((await SAFE(r, o.ver)).state, 'manual') })
test('도움말을 한 번 못 읽은 것은 다시 보고 올린다', async () => { const r = rig({ ...NPMISH, net: LATEST, plan: { to: '2.1.358', muteHelp: 1 } }); await r.up(); assert.equal(r.runs(), '2.1.358') })
test('도움말을 끝내 못 읽으면 쓰던 버전으로 두고, 하루 뒤에 다시 한다', async () => {
  const r = rig({ ...NPMISH, net: LATEST, plan: { to: '2.1.358', muteHelp: 9 } }); await r.up(); assert.equal((await SAFE(r)).state, 'failed')
  r.t += DAY + 1; r.plan({ to: '2.1.358' }); await r.up(); assert.equal(r.runs(), '2.1.358')
})
test('npm 실패: 진짜 이유를 남기고 홈 경로 · 주소 속 비밀번호는 남기지 않는다', async () => {
  const r = rig({ ...NPMISH, net: LATEST }); r.plan({ to: '2.1.358', fail: `npm warn x\nnpm error code ECONNRESET\nnpm error syscall read\nnpm error network aborted https://me:hunter2@npm.corp.test/x\nnpm error path ${r.home}\nnpm error A complete log of this run can be found in: ${join(r.home, '.npm', '_logs', 'x.log')}` })
  await r.up(); const l = r.logs.join('\n'); assert.match(l, /ECONNRESET/); assert.match(l, /network aborted/); assert.equal(/complete log|_logs|hunter2/.test(l) || l.includes('홍 길동'), false, l)
})
test('실패 글에 홈 경로가 있으면 ~ 로 바꾼다', async () => { const r = rig({ ...NPMISH, net: LATEST }); r.plan({ to: '2.1.358', fail: `npm error code EACCES\nnpm error mkdir '${join(r.home, 'x')}'` }); await r.up(); assert.ok(r.logs.some((l) => /EACCES · mkdir '~/.test(l)), r.logs.join('\n')) })

// ── 사용자 · 회사가 정한 것 ──
const B64 = (v) => Buffer.from(typeof v === 'string' ? v : JSON.stringify(v)).toString('base64'), OFF = { env: { DISABLE_AUTOUPDATER: '1', SECRET: 'hunter2' } }
for (const [name, f, want = 'manual', o = {}] of [
  ['내 설정', (r) => r.put('.claude/settings.json', OFF)],
  ['환경 변수 DISABLE_UPDATES', () => { process.env.DISABLE_UPDATES = '1' }],
  ['CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC', () => { process.env.CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC = '1' }],
  ['CLAUDE_CONFIG_DIR 의 설정', (r) => { process.env.CLAUDE_CONFIG_DIR = join(r.home, 'work'); r.put('work/settings.json', OFF) }],
  ['CLAUDE_CONFIG_DIR 를 쓰면 ~/.claude 는 보지 않는다', (r) => { process.env.CLAUDE_CONFIG_DIR = join(r.home, 'work'); r.put('.claude/settings.json', OFF) }, 'wait'],
  ['설정의 env 로 옮긴 CLAUDE_CONFIG_DIR', (r) => { r.put('.claude/settings.json', { env: { CLAUDE_CONFIG_DIR: join(r.home, 'work') } }); r.put('work/settings.json', OFF) }],
  ['관리 설정 파일', (r) => r.put('sys/claude/managed-settings.json', { env: { DISABLE_UPDATES: '1' } })],
  ['managed-settings.d', (r) => r.put('sys/claude/managed-settings.d/10-x.json', OFF)],
  ['서버가 준 관리 설정의 사본', (r) => r.put('.claude/remote-settings.json', { settings: OFF })],
  ['깨진 관리 설정', (r) => r.put('sys/claude/managed-settings.json', '{깨짐')],
  ['읽을 수 없는 관리 설정', (r) => mkdirSync(join(r.home, 'sys/claude/managed-settings.json'), { recursive: true })],
  ['깨진 내 설정', (r) => r.put('.claude/settings.json', '{깨짐')],
  ['policyHelper', (r) => r.put('sys/claude/managed-settings.json', { policyHelper: { path: '/x' } })],
  ['회사가 허용한 버전보다 높다', (r) => r.put('sys/claude/managed-settings.json', { requiredMaximumVersion: '2.1.340' })],
  ['업데이트와 상관없는 관리 설정', (r) => r.put('sys/claude/managed-settings.json', { model: 'x' }), 'wait'],
  ['macOS 프로필', (r) => { r.put('sys/prefs/com.anthropic.claudecode.plist', '<?xml version="1.0"?><plist version="1.0"><dict><key>env</key><dict><key>DISABLE_AUTOUPDATER</key><string>1</string></dict></dict></plist>') }, 'manual', { mac: true }],
  ['깨진 macOS 프로필', (r) => r.put('sys/prefs/com.anthropic.claudecode.plist', 'x'), 'manual', { mac: true }],
  ['Windows 정책(흉내)', () => { process.env.PES_SIM_REG = `echo LocalMachine ${B64(OFF)}; echo CurrentUser none` }, 'manual', { how: 'native-win', win: true, sim: true }],
  ['Windows 정책을 읽지 못함(흉내)', () => { process.env.PES_SIM_REG = 'echo LocalMachine bad; echo CurrentUser none' }, 'manual', { how: 'native-win', win: true, sim: true }],
]) test(`Claude Code 업데이트 설정: ${name} → ${want}`, { skip: (o.mac && process.platform !== 'darwin') || (o.sim && W) ? '이 컴퓨터의 갈래가 아님' : false }, async () => {
  const r = rig({ ...NATIVEISH, ...o, net: LATEST }); f(r); assert.equal((await r.look()).state, want, r.logs.join('\n')); assert.equal(r.logs.join().includes('hunter2'), false)
})
test('Windows 정책 레지스트리를 진짜로 읽는다', { skip: !W && 'Windows 만' }, async (t) => {
  const k = 'HKCU\\SOFTWARE\\Policies\\ClaudeCode'; t.after(() => execFileSync('reg', ['delete', k, '/f'], { stdio: 'ignore' }))
  execFileSync('reg', ['add', k, '/v', 'Settings', '/t', 'REG_SZ', '/d', JSON.stringify({ 메모: '한글', ...OFF }), '/f'], { stdio: 'ignore' })
  const r = rig({ ...NATIVEISH, net: LATEST }); assert.equal((await r.look()).state, 'manual')
  execFileSync('reg', ['add', k, '/v', 'Settings', '/t', 'REG_SZ', '/d', '{x', '/f'], { stdio: 'ignore' }); r.cli = r.make(); assert.equal((await r.look()).state, 'manual')
  execFileSync('reg', ['add', k, '/v', 'Settings', '/t', 'REG_SZ', '/d', '{"model":"x"}', '/f'], { stdio: 'ignore' }); r.cli = r.make(); assert.equal((await r.look()).state, 'wait')
})
test('채널: 회사 설정이 내 설정보다 앞선다', async () => { const r = rig({ ...NATIVEISH, net: LATEST }); r.put('.claude/settings.json', { autoUpdatesChannel: 'latest' }); r.put('sys/claude/managed-settings.json', { autoUpdatesChannel: 'stable' }); assert.equal((await r.look()).latest, '2.1.352') })
for (const f of ['.codex/config.toml', 'sys/codex/requirements.toml', 'sys/codex/managed_config.toml']) test(`Codex 업데이트를 회사가 맡는다: ${f} → manual`, async () => { const r = rig({ ...CODEX, ...NPMISH, net: LATEST }); r.put(f, 'model = "x"\ncheck_for_update_on_startup = false\n'); assert.equal((await r.look()).state, 'manual') })

// ── 사람에게 할 안내(guide) ── 겹치면 reinstall · bad · off · perm · other · rt · cmd 순서로 앞의 것. how 는 늘 실제로 깔린 방법
const HOW = async (r, state, how, guide) => { const v = await r.look(); assert.deepEqual([v.state, v.how, v.guide], [state, how, guide], r.logs.join('\n')) }
const USER = W ? NPMISH : { how: 'npm-user' }, NAT = NATIVEISH, NAT_X = { ...CODEX, win: W }, BREW = { mac: true, how: 'brew' }, OLD_X = { mac: true, kind: 'codex', ver: '0.100.0', extra: { noUpdate: true } }, NPM12 = { PES_FAKE_NPM: '12.1.0' }
const MAX = (r) => r.put('sys/claude/managed-settings.json', { requiredMaximumVersion: '2.1.340' }), TORN = (r) => r.put('sys/claude/managed-settings.json', '{깨짐'), STABLE = (r) => { r.put('.claude/settings.json', { autoUpdatesChannel: 'stable' }); r.rc({ 'view @anthropic-ai/claude-code': '2.1.352' }) }
/** 그 폴더에 쓰지 못하게 한다 */
const LOCK = (...f) => (r, t) => { const d = join(...f.map((x) => (typeof x === 'function' ? x(r) : x))); if (W) { execFileSync('icacls', [d, '/deny', '*S-1-1-0:(WD,AD)']); t.after(() => execFileSync('icacls', [d, '/remove:d', '*S-1-1-0'])) } else { chmodSync(d, 0o555); t.after(() => chmodSync(d, 0o755)) } }
const NPM_AT = (s) => LOCK((r) => r.it.prefix, ...(W ? [] : ['lib']), 'node_modules', s), VERS = LOCK((r) => r.home, '.local', 'share', 'claude'), CASK = LOCK((r) => r.home, 'brew', 'Caskroom', 'claude-code')
const BAD = (r) => writeFileSync(join(r.home, 'cli.json'), JSON.stringify({ [r.e]: { tried: { to: '2.1.358', at: r.t, bad: true } } }))
for (const [guide, name, how, o, f, state = o.plan ? 'failed' : 'manual'] of [ // plan 이 있으면 한 번 올려 보고 실패한 뒤를 본다
  ['cmd', '공식 설치 Codex(update 가 실패한 뒤)', 'native', { ...NAT_X, plan: { fail: 'network' } }],
  ['cmd', 'npm Claude Code(받기에 실패한 뒤)', 'npm', { ...USER, plan: { to: '2.1.358', fail: 'npm error code ECONNRESET' } }],
  ['cmd', 'npm Codex — 설치 스크립트를 꺼 두었어도 된다', 'npm', { ...CODEX, ...USER, rc: { 'ignore-scripts': true }, plan: { to: '0.180.0', fail: 'npm error code ECONNRESET' } }],
  ['cmd', 'npm 12 의 Codex', 'npm', { ...CODEX, ...USER, env: NPM12, plan: { to: '0.180.0', fail: 'npm error code ECONNRESET' } }],
  ['cmd', 'Homebrew Claude Code', 'brew', BREW], ['cmd', 'Homebrew Codex', 'brew', { ...CODEX, ...BREW }],
  ['rt', '~/.pes/runtime 의 Codex', 'npm', { ...CODEX, mac: true, how: 'npm', plan: { to: '0.180.0', fail: 'npm error code ECONNRESET' } }],
  ['other', '~/.pes/runtime 의 Claude Code — npm 12', 'npm', { mac: true, how: 'npm', env: NPM12, plan: { to: '2.1.358', fail: 'x' } }],
  ['other', '설치 스크립트를 끈 npm 의 Claude Code', 'npm', { ...USER, rc: { 'ignore-scripts': true } }], ['other', '선택 의존성을 받지 않는 npm 의 Claude Code', 'npm', { ...USER, rc: { omit: 'optional' } }], ['other', '선택 의존성을 받지 않는 npm 의 Codex', 'npm', { ...CODEX, ...USER, rc: { optional: false } }],
  ['other', 'npm 12.0 의 Claude Code', 'npm', { ...USER, env: { PES_FAKE_NPM: '12.0.1' } }], ['other', 'npm 의 전역 폴더가 다른 곳', 'npm', { ...USER, rc: { prefix: join('/', 'x') }, plan: { to: '2.1.358', fail: 'x' } }],
  ['other', 'stable 채널의 npm', 'npm', { ...USER, plan: { to: '2.1.352', fail: 'x' } }, STABLE],
  ['other', '디스크가 모자란 npm', 'npm', { ...USER, free: () => 1 }], ['other', '디스크가 모자란 공식 설치', 'native', { ...NAT, free: () => 1 }], ['other', '관리 설정을 읽지 못함', 'native', NAT, TORN], ['other', 'update 가 없는 옛 Codex', 'native', OLD_X],
  ['perm', '쓸 수 없는 npm 폴더(Claude Code)', 'npm', USER, NPM_AT('@anthropic-ai')], ['perm', '쓸 수 없는 npm 폴더(Codex)', 'npm', { ...CODEX, ...USER }, NPM_AT('@openai')], ['perm', '쓸 수 없는 공식 설치', 'native', { mac: true }, VERS], ['perm', '쓸 수 없는 Homebrew', 'brew', BREW, CASK],
  ['off', '브리지의 AI 올리기를 끔', 'npm', { ...USER, off: true }], ['off', 'Claude Code 설정', 'native', NAT, (r) => r.put('.claude/settings.json', { env: { DISABLE_AUTOUPDATER: '1' } })], ['off', 'Codex 를 회사가 맡음', 'npm', { ...CODEX, ...USER }, (r) => r.put('.codex/config.toml', 'check_for_update_on_startup = false\n')],
  ['off', '회사가 허용한 버전보다 높다(npm)', 'npm', USER, MAX], ['off', '회사가 허용한 버전보다 높다(공식 설치)', 'native', NAT, MAX], ['off', '회사가 허용한 버전보다 높다(Homebrew)', 'brew', BREW, MAX],
  ['bad', '실행되지 않는 새 버전', 'npm', { ...USER, plan: { to: '2.1.358', broken: true } }], ['bad', '인자가 없어진 새 버전(공식 설치)', 'native', { mac: true, plan: { to: '2.1.358', noFlag: '--restricted' } }], ['bad', '확인하지 못한 새 버전', 'npm', { ...USER, plan: { to: '2.1.358', muteHelp: 9 } }],
  // 겹침
  ['bad', 'bad + off', 'npm', { ...USER, off: true }, BAD, 'failed'], ['off', 'off + perm + other', 'npm', { ...USER, off: true, rc: { 'ignore-scripts': true } }, NPM_AT('@anthropic-ai')], ['perm', 'perm + other', 'npm', { ...USER, rc: { 'ignore-scripts': true } }, NPM_AT('@anthropic-ai')],
  ['perm', 'perm + rt', 'npm', { ...CODEX, mac: true, how: 'npm' }, NPM_AT('@openai')], ['other', 'other + rt', 'npm', { ...CODEX, mac: true, how: 'npm', rc: { omit: 'optional' } }],
]) test(`안내 ${guide}: ${name}`, here(!o.mac), async (t) => {
  const r = rig({ net: LATEST, ...o }); f?.(r, t); r.cli = r.make()
  if (o.plan) await r.up()
  await HOW(r, state, how, guide); assert.equal(r.runs(), o.ver ?? '2.1.300')
})
test('안내 other: 알 수 없는 방법', async () => { const r = rig({ how: 'other', win: W, net: LATEST }); await HOW(r, 'manual', 'other', 'other') })
test('안내 other: 이름이 다른 Homebrew 설치', { skip: W && 'macOS 갈래' }, async () => {
  const r = rig({ how: 'brew', net: { 'https://formulae.brew.sh/api/cask/my-claude.json': { version: '2.1.358' } } }), room = join(r.home, 'brew', 'Caskroom')
  renameSync(join(room, 'claude-code'), join(room, 'my-claude')); rmSync(r.bin); symlinkSync(join(room, 'my-claude', '2.1.300', 'claude'), r.bin)
  script(join(room, 'my-claude', '2.1.300', 'claude'), 'claude', join(room, 'my-claude', '2.1.300', 'claude.json')); await HOW(r, 'manual', 'brew', 'other')
})
for (const [name, o] of [['npm', USER], ['공식 설치', NAT], ['끈 컴퓨터', { ...USER, off: true }]]) test(`안내 reinstall: 올린 적이 없어도 실행되지 않으면 ok 가 아니다 — ${name}`, async () => {
  const r = rig({ ...o, net: LATEST, extra: { broken: true } }), v = await r.look(); assert.deepEqual([v.ver, v.state, v.guide], ['', 'failed', 'reinstall']); assert.equal(r.cli.next(), null)
})
test('안내 빈 글: 최신이거나 브리지가 올릴 것이면 할 일이 없다', async () => { await HOW(rig({ ...USER, net: LATEST }), 'wait', 'npm', ''); await HOW(rig({ ...USER, off: true, ver: '2.1.358', net: LATEST }), 'ok', 'npm', '') })

// ── 도중에 꺼짐 ── 브리지를 따로 띄워 진짜로 죽인다
const CRASH = fileURLToPath(new URL('./crash.mjs', import.meta.url))
const go = (r, at) => new Promise((ok) => { let out = ''; const p = spawn(process.execPath, [CRASH, JSON.stringify({ o: r.o, e: r.e, at })], { env: { ...process.env, ...r.env }, stdio: ['ignore', 'pipe', 'inherit'] }); r.child = p; p.stdout.on('data', (d) => { out += d }); p.on('close', () => ok(Number(/끝 (\d+)/.exec(out)?.[1] ?? 0))) })
for (const [name, o, to] of W ? [['Windows npm', { ...CODEX, ...NPMISH }, '0.180.0'], ['Windows Claude Code 공식 설치', { how: 'native-win', win: true }, '2.1.358'], ['Windows Codex 공식 설치', { ...CODEX, win: true }, '0.180.0']]
  : [['npm', NPMISH, '2.1.358'], ['Claude Code 공식 설치', {}, '2.1.358'], ['Codex 공식 설치', CODEX, '0.180.0'], ['Windows 흉내 npm', { how: 'npm-win', win: true }, '2.1.358']]) {
  const was = o.ver ?? '2.1.300', exeOnly = o.how === 'native-win' // 가짜 claude.exe 는 버전을 옆 파일에 적는다 — 버전 대신 도는지를 본다
  test(`어디서 꺼져도 다시 켜면 AI 가 돈다: ${name}`, { timeout: 600_000 }, async () => {
    const n = await go(rig({ ...o, net: LATEST, plan: { to } }), 0); assert.ok(n > 8, `바꾼 횟수 ${n}`)
    let back = 0
    for (let at = 1; at <= n; at++) {
      const r = rig({ ...o, net: LATEST, plan: { to, prune: true } }); assert.equal(await go(r, at), 0, '꺼져야 한다')
      const cli = r.make(), hurt = cli.stuck(r.e); if (hurt) back++
      await cli.recover(); r.cli = cli
      const v = r.runs(), ok = [was, ...(hurt && !exeOnly ? [] : [to])]; assert.ok(ok.includes(v), `${at}/${n}번째에서 꺼짐: 버전 「${v}」 — ${r.logs.join('\n')}`)
      assert.deepEqual(r.left().filter(() => existsSync(join(r.home, 'cli.json')) && /doing/.test(readFileSync(join(r.home, 'cli.json'), 'utf8'))), [], `${at}/${n}`); assert.equal(cli.stuck(r.e), false); assert.notEqual((await r.look()).ver, '')
    }
    assert.ok(back >= 2, `되돌린 횟수 ${back}`)
  })
}
for (const [name, o, to] of [['npm', { ...NPMISH }, '2.1.358'], ...(W ? [] : [['공식 설치', {}, '2.1.358']]), ['Codex 공식 설치', { ...CODEX, win: W }, '0.180.0']])
  test(`명령이 도는 중에 브리지만 꺼짐: ${name} — 되돌리고, 남은 명령이 나중에 바꾸지도 않는다`, { timeout: 60_000 }, async () => {
    const r = rig({ ...o, net: LATEST, plan: { to, slow: 3000 } }), end = go(r, 0)
    for (let i = 0; i < 300 && !r.calls().some((c) => c.a[0] === 'update' || c.a[0] === 'install'); i++) await new Promise((ok) => setTimeout(ok, 50))
    await new Promise((ok) => setTimeout(ok, 500)); r.child.kill('SIGKILL'); await end
    r.cli = r.make(); await r.cli.recover(); await SAFE(r, o.ver ?? '2.1.300'); await new Promise((ok) => setTimeout(ok, 3500)); assert.equal(r.runs(), o.ver ?? '2.1.300'); assert.deepEqual(r.left(), [], '치운 폴더가 다시 생기지 않는다')
    assert.equal((await r.look()).state, 'failed') // 켤 때마다 되풀이하지 않는다
  })
// ── 그사이 사용자가 직접 깐 것 ──
const KINDS = W ? [['npm', { ...CODEX, ...NPMISH }], ['Claude Code 공식 설치', { how: 'native-win', win: true }], ['Codex 공식 설치', { ...CODEX, win: true }]] : [['npm', NPMISH], ['Claude Code 공식 설치', {}], ['Codex 공식 설치', CODEX]]
for (const [name, o] of KINDS) {
  const [was, to, up] = o.ver ? ['0.172.0', '0.180.0', '0.181.0'] : ['2.1.300', '2.1.358', '2.1.359']
  /** 쓰던 것을 보관한 뒤 꺼진 모습을 만든다 */
  const cut = async () => { for (let at = 8; at < 20; at++) { const r = rig({ ...o, net: LATEST, plan: { to } }); await go(r, at); r.cli = r.make(); if (r.cli.stuck(r.e) && existsSync(join(JSON.parse(readFileSync(join(r.home, 'cli.json'), 'utf8'))[r.e].doing.dir, 'old0'))) return r } assert.fail('쓰던 것을 보관한 때가 없다') }
  const install = (r, v, extra) => put(r.home, o.kind ?? 'claude', o.how ?? 'native', v, extra)
  /** 되돌리지 못한 채로 있는 것으로 적는다 — 그때는 남은 명령을 이미 껐다. 가짜 명령이 끝나기를 기다린 뒤 사용자가 깐다 */
  const stuck = async (r, v, extra) => { await new Promise((ok) => setTimeout(ok, 1500)); install(r, v.got, extra); const f = join(r.home, 'cli.json'), m = JSON.parse(readFileSync(f, 'utf8')); Object.assign(m[r.e].doing, { stuck: true, ...v }); writeFileSync(f, JSON.stringify(m)); r.cli = r.make() }
  test(`꺼진 사이에 더 높은 버전을 직접 깔았으면 그대로 둔다: ${name}`, { timeout: 120_000 }, async () => { const r = await cut(); install(r, up); assert.equal(await r.cli.recover(), true); await SAFE(r, up); assert.equal(r.cli.pending(), false) })
  test(`되돌리지 못해 직접 다시 깔았으면(올리던 버전) 그대로 둔다: ${name}`, { timeout: 120_000 }, async () => { const r = await cut(); await stuck(r, { got: to }); assert.equal(await r.cli.recover(), true); await SAFE(r, to); assert.equal((await r.look()).state, 'ok') })
  test(`되돌리지 못한 새 버전이 브리지와 맞지 않으면 되돌린다: ${name}`, { timeout: 120_000 }, async () => { const r = await cut(); await stuck(r, { got: to }, { noFlag: o.ver ? '--ignore-rules' : '--restricted' }); assert.equal(await r.cli.recover(), true); if (o.how !== 'native-win') await SAFE(r, was); else assert.ok(r.runs()) })
}
test('사용자가 직접 친 update 는 끄지 않는다', { timeout: 60_000 }, async () => {
  const r = rig({ ...NATIVEISH, net: LATEST, plan: { to: '2.1.358', slow: 3000 } }), end = go(r, 0)
  for (let i = 0; i < 300 && !r.did('claude', 'update').length; i++) await new Promise((ok) => setTimeout(ok, 50))
  await new Promise((ok) => setTimeout(ok, 300)); r.child.kill('SIGKILL'); await end
  const mine = spawn(r.bin, ['update'], { stdio: 'ignore' }), over = new Promise((ok) => mine.on('close', (code, sig) => ok([code, sig]))) // 명령줄이 브리지의 것과 같다
  await new Promise((ok) => setTimeout(ok, 500)); r.cli = r.make(); await r.cli.recover(); assert.deepEqual(await over, [0, null]); assert.equal(r.did('claude', 'update').length, 2)
})
test('적어 둔 번호를 다른 프로그램이 쓰고 있으면 끄지 않는다', async (t) => {
  const r = rig({ ...NPMISH, net: LATEST }), other = spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], { stdio: 'ignore', detached: true }); t.after(() => other.kill('SIGKILL'))
  await new Promise((ok) => setTimeout(ok, 300))
  for (const at of [Date.now() - 60_000, 1000]) { // 띄운 때가 다르다 · 그 뒤에 컴퓨터를 다시 켰다
    writeFileSync(join(r.home, 'cli.json'), JSON.stringify({ 'claude-code': { doing: { dir: join(r.home, '.pes-claude'), was: '2.1.300', to: '2.1.358', how: 'npm', bin: r.bin, pid: other.pid, at } } }))
    r.cli = r.make(); await r.cli.recover(); assert.equal(other.exitCode ?? other.signalCode, null)
  }
})
test('제자리에 놓지 못하는 동안은 AI 를 띄우지 않고 failed 로 알리다가, 풀리면 되돌린다', { skip: W && 'macOS 갈래' }, async () => {
  const r = rig({ ...NPMISH, net: LATEST, plan: { to: '2.1.358' } }), pkg = join(r.it.prefix, 'lib', 'node_modules', '@anthropic-ai', 'claude-code'), keep = join(r.it.prefix, 'lib', 'node_modules', '.pes-claude')
  mkdirSync(keep); renameSync(pkg, join(keep, 'old0')); await r.look() // 자리를 바꾸다 꺼진 모습
  writeFileSync(join(r.home, 'cli.json'), JSON.stringify({ 'claude-code': { latest: '2.1.358', at: r.t, doing: { dir: keep, was: '2.1.300', to: '2.1.358', how: 'npm', bin: r.bin, moves: [{ at: pkg, old: join(keep, 'old0'), neu: join(keep, 'new') }] } } }))
  chmodSync(dirname(pkg), 0o555); r.cli = r.make(); assert.equal(await r.cli.recover(), false)
  assert.equal(r.cli.stuck(r.e), true); assert.equal(r.cli.pending(), true); assert.deepEqual(await r.look(), { ver: '', latest: '2.1.358', state: 'failed', how: 'npm', guide: 'reinstall' })
  chmodSync(dirname(pkg), 0o755); assert.equal(await r.cli.recover(), true); assert.equal(r.cli.stuck(r.e), false); await SAFE(r)
})
test('올리다 AI 가 없어졌고 보관한 것도 없으면 failed 로 알린다', async () => {
  const r = rig({ ...NPMISH, net: LATEST }), pkg = dirname(r.it.info), dir = join(dirname(dirname(pkg)), '.pes-claude'); rmSync(pkg, { recursive: true }); rmSync(r.bin)
  writeFileSync(join(r.home, 'cli.json'), JSON.stringify({ 'claude-code': { latest: '2.1.358', at: r.t, doing: { dir, was: '2.1.300', how: 'npm', bin: r.bin, moves: [{ at: pkg, old: join(dir, 'old0') }] } } })); r.cli = r.make(); await r.cli.recover()
  assert.deepEqual(await r.look(), { ver: '', latest: '2.1.358', state: 'failed', how: 'npm', guide: 'reinstall' }); assert.equal(r.cli.stuck(r.e), false)
})
test('npm 은 다 받아 확인한 뒤에야 AI 를 막는다', async () => {
  const r = rig({ ...NPMISH, net: LATEST, plan: { to: '2.1.358' } }); await r.look(); let seen = null, freed = false
  await r.cli.upgrade(r.e, async () => { seen = [r.did('npm', 'install').length, r.runs()]; return () => { freed = true } }); assert.deepEqual(seen, [1, '2.1.300']); assert.equal(freed, true); assert.equal(r.runs(), '2.1.358')
})
