// 브리지를 통째로 띄워 보는 시험 — 가짜 PES 서버 · 가짜 AI · 임시 홈. Windows 는 흉내다(win-sim.mjs)
import { describe, test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdirSync, renameSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { bridge, calls, put, REAL_WIN, tempHome, until } from './kit.mjs'
import { fakePes } from './fake-pes.mjs'

// 진짜 Windows 에서는 Windows 갈래를 흉내 없이, 양쪽에 다 있는 규칙은 Windows 설치 꼴로 돌린다
const W = REAL_WIN, [CL, CX] = W ? ['native-win', 'npm-win'] : ['native', 'npm']
async function start(t, setup, o = {}) {
  const home = tempHome(), pes = await fakePes(o.pes)
  const made = setup(home)
  const b = bridge(home, pes, { win: W, ...o })
  if (o.plan) b.plan(o.plan)
  t.after(() => { b.stop(); pes.close(); if (process.env.PES_TEST_LOG || !t.passed) console.log(`── ${t.name}\n${b.out}\n버전 ${JSON.stringify(pes.models.map((x) => x?.cli))}\n부른 것 ${JSON.stringify(calls(b.log).filter((c) => c.kind === 'npm'))}`) })
  return { home, pes, b, made }
}

// 시험마다 홈 · 서버가 따로라 함께 돌린다
describe('브리지', { concurrency: 6 }, () => {
test('Windows: Codex · OpenCode 가 npm 으로 깔려 .cmd 여도 모델 목록을 올린다', async (t) => {
  const { pes } = await start(t, (h) => { put(h, 'claude', 'native-win', '2.1.358'); put(h, 'codex', 'npm-win', '0.180.0') }, { win: true })
  const m = await until(() => pes.models[0], 8000, '모델 목록')
  assert.deepEqual(m.list['claude-code'].map((x) => x.id), ['opus'])
  assert.deepEqual(m.list.codex.map((x) => x.id), ['gpt-new'])
  assert.equal(m.ready['claude-code'], true); assert.equal(m.ready.codex, true)
})
test('Windows: Claude Code 도 npm(.cmd)으로 깔린 컴퓨터', async (t) => {
  const { pes } = await start(t, (h) => { put(h, 'claude', 'npm-win', '2.1.358'); put(h, 'codex', 'npm-win', '0.180.0') }, { win: true })
  const m = await until(() => pes.models[0], 8000, '모델 목록')
  assert.deepEqual(m.list['claude-code'].map((x) => x.id), ['opus'])
})
test('macOS: 모델 목록을 올린다', { skip: W }, async (t) => {
  const { pes } = await start(t, (h) => { put(h, 'claude', 'native', '2.1.358'); put(h, 'codex', 'npm', '0.180.0') })
  const m = await until(() => pes.models[0], 8000, '모델 목록')
  assert.deepEqual(Object.keys(m.list).sort(), ['claude-code', 'codex', 'opencode'])
})
const C = 'https://downloads.claude.ai/claude-code-releases/latest', X = 'https://registry.npmjs.org/@openai/codex/latest'
// 올릴 것: macOS 는 공식 설치 Claude Code, Windows 는 npm Claude Code
const CK = 'claude-code', old = (h) => { put(h, 'claude', W ? 'npm-win' : 'native', '2.1.300'); put(h, 'codex', CX, '0.180.0') }
const NET = { [C]: '2.1.358', [X]: { version: '0.180.0' }, 'https://registry.npmjs.org/@anthropic-ai/claude-code/latest': { version: '2.1.358' } }, UP = W ? 'install' : 'update', FAST = { PES_BRIDGE_TICK_MS: '100' }
const did = (b, w) => calls(b.log).filter((c) => c.a[0] === w && !/^tools/.test(c.kind))
const spawned = (b) => calls(b.log).filter((c) => c.kind === 'claude' && c.a.includes('--mcp-config')) // 일로 띄운 claude

// ── 일 띄우기 ── 진짜로 도는 AI 처럼 표준 입력으로 지시문을 받고, 브리지가 만든 인자를 그대로 받는지
const alive = (pid) => { try { process.kill(pid, 0); return true } catch { return false } }
const round = (engine) => ({ pes: { engine, work: () => ({ new: [{ slug: 'p', stage: 'plan', engine, model: engine === 'codex' ? 'gpt-new' : 'opus[1m]', effort: 'low' }] }) } }) // 브리지는 한 번 띄운 뒤 새 알림이 있어야 다시 본다
// macOS 의 killTree 는 AI 자신만 끈다(그 아래 명령은 남을 수 있다 — 원래 동작). Windows 는 cmd.exe → node → AI 라 아래까지 모두 꺼져야 한다
for (const win of W ? [true] : [true, false])
  test(`응답이 없으면 멈춘다: ${win ? 'Windows — .cmd 아래까지 모두 꺼진다' : 'macOS — AI 가 꺼진다'}`, async (t) => {
    const { b } = await start(t, (h) => { put(h, 'claude', win ? 'native-win' : 'native', '2.1.358'); put(h, 'codex', win ? 'npm-win' : 'npm', '0.180.0') }, { net: NET, win, env: { PES_FAKE_HANG: '1', PES_BRIDGE_IDLE_MIN: '0.05' }, ...round('codex') })
    const p = await until(() => calls(b.log).find((c) => c.kind === 'prompt'), 15_000, '지시문'); t.after(() => { for (const x of p.pids) try { process.kill(x, 'SIGKILL') } catch {} })
    assert.equal(p.pids.length, 2); assert.ok(p.pids.every(alive))
    await until(() => /응답이 없어 멈췄어요 — 끝내요/.test(b.out), 20_000, '멈춤'); await until(() => !(win ? p.pids : p.pids.slice(0, 1)).some(alive), 10_000, '꺼짐')
  })
test('버전을 모델 목록과 함께 알리고, Codex 의 persistent 는 목록에서 뺀다', async (t) => {
  const { pes, b } = await start(t, old, { net: NET, env: { PES_BRIDGE_NO_AI_UPDATE: '1' } })
  const m = await until(() => pes.models[0], 8000, '모델 목록')
  assert.deepEqual(m.cli, { 'claude-code': { ver: '2.1.300', latest: '2.1.358', state: 'manual', how: W ? 'npm' : 'native', guide: 'off' }, codex: { ver: '0.180.0', latest: '0.180.0', state: 'ok', how: 'npm', guide: '' } })
  await until(() => /새 버전 2\.1\.358 — 업데이트를 꺼 두어 올리지 않아요/.test(b.out), 5000, '로그의 안내')
  assert.deepEqual(m.list.codex[0].efforts, ['low', 'ultra'])
})
test('모델 목록이 비어도 버전은 알리고 로그를 남긴다', async (t) => {
  const { pes, b } = await start(t, (h) => { put(h, 'claude', CL, '2.1.358', { noModels: true }); put(h, 'codex', CX, '0.180.0', { noModels: true }); }, { net: NET, noOpencode: true })
  const m = await until(() => pes.models[0], 8000, '버전')
  assert.deepEqual(m.list, {}); assert.equal('ready' in m, false); assert.equal(m.cli.codex.ver, '0.180.0')
  assert.match(b.out, /모델 목록이 비어 있어/); assert.match(b.out, /Codex 의 모델 목록을 읽지 못했어요: models unavailable/)
})
for (const [name, env] of [['PES_BRIDGE_NO_AI_UPDATE=1', { PES_BRIDGE_NO_AI_UPDATE: '1' }], ['PES_BRIDGE_NO_UPDATE=1', { PES_BRIDGE_NO_UPDATE: '1' }], ['시험 모드', { PES_BRIDGE_TEST: '1' }]])
  test(`올리지 않는다: ${name}`, async (t) => { const { pes, b } = await start(t, old, { net: NET, env: { ...FAST, ...env }, plan: { to: '2.1.358' } }); await until(() => pes.models[0]); await new Promise((r) => setTimeout(r, 1000)); assert.equal(did(b, UP).length, 0) })
test('일이 없으면 올리고, 바뀐 버전을 바로 알린다', async (t) => {
  const { pes, b } = await start(t, old, { net: NET, env: FAST, plan: { to: '2.1.358' } })
  const m = await until(() => pes.models.find((x) => x.cli['claude-code'].ver === '2.1.358'), 15_000, '새 버전')
  assert.equal(pes.models[0].cli['claude-code'].state, 'wait'); assert.equal(m.cli['claude-code'].state, 'ok'); assert.equal(did(b, UP).length, 1)
})
test('일하는 중에는 올리지 않고, 끝난 뒤에 올린다', async (t) => {
  let left = 1
  const { pes, b } = await start(t, old, { net: NET, env: { ...FAST, PES_FAKE_RUN_MS: '3000' }, plan: { to: '2.1.358' }, pes: { work: () => (left ? { chats: [{ slug: 'p', id: 1 }] } : {}) } })
  await until(() => spawned(b).length, 8000, '채팅 답 시작'); left = 0
  await until(() => pes.models[0]); await new Promise((r) => setTimeout(r, 1000)); assert.equal(did(b, UP).length, 0)
  await until(() => did(b, UP).length, 10_000, '올리기')
  assert.ok(did(b, UP)[0].t - spawned(b)[0].t >= 3000)
})
test('올리는 동안 들어온 일은 끝난 뒤에 시작한다(공식 설치)', async (t) => {
  let left = 0
  const { pes, b } = await start(t, (h) => { put(h, 'claude', CL, '2.1.300'); put(h, 'codex', CX, '0.180.0') }, { net: NET, env: FAST, plan: { to: '2.1.358', slow: 2500 }, pes: { work: () => (left ? { chats: [{ slug: 'p', id: 1 }] } : {}) } })
  const up = await until(() => did(b, 'update')[0], 20_000, '올리기'); left = 1; pes.notify('p chat')
  const s = await until(() => spawned(b)[0], 20_000, '채팅 답'); left = 0
  assert.ok(s.t - up.t >= 2500, `${s.t - up.t}`); assert.match(b.out, /끝나면 시작해요/)
  const w = pes.beats.filter((x) => /올리는 중/.test(x.tool)); assert.deepEqual(w, [{ slugs: ['p'], kind: 'chat', phase: 'start', tool: 'Claude Code 를 새 버전으로 올리는 중이에요. 끝나면 바로 시작해요.' }]); assert.ok(w[0].tool.length <= 60); assert.equal(pes.beats[0], w[0]) // 기다리는 이유를 한 번
})
test('npm 은 새 버전을 받는 동안에도 채팅에 바로 답하고, 답이 끝난 뒤에 자리를 바꾼다', async (t) => {
  let left = 0
  const { pes, b } = await start(t, (h) => { put(h, 'claude', W ? 'npm-win' : 'npm', '2.1.300'); put(h, 'codex', CX, '0.180.0') }, { net: NET, env: { ...FAST, PES_FAKE_RUN_MS: '5000' }, plan: { to: '2.1.358', slow: 4000 }, pes: { work: () => (left ? { chats: [{ slug: 'p', id: 1 }] } : {}) } })
  const up = await until(() => did(b, 'install')[0], 20_000, '받기'); left = 1; pes.notify('p chat')
  const s = await until(() => spawned(b)[0], 20_000, '채팅 답'); left = 0
  assert.ok(s.t - up.t < 4000, `받는 동안 시작해야 한다: ${s.t - up.t}`); await until(() => pes.beats.some((x) => x.phase === 'done'), 20_000, '답 끝')
  await until(() => pes.models.find((x) => x.cli['claude-code'].ver === '2.1.358'), 20_000, '새 버전')
  const end = b.out.indexOf('채팅 답 끝(0)'); assert.ok(end > 0 && end < b.out.indexOf('Claude Code 를 올렸어요'), '답하는 동안에는 자리를 바꾸지 않는다')
})
test('조사 도구를 설치하는 동안에는 올리지 않는다', async (t) => {
  const { b } = await start(t, old, { net: NET, env: { ...FAST, PES_FAKE_TOOLS_S: '4' }, plan: { to: '2.1.358' } })
  const up = await until(() => did(b, UP)[0], 30_000, '올리기'), end = calls(b.log).find((c) => c.kind === 'tools-end' && c.a[0] === 'install')
  assert.ok(end && up.t >= end.t, `${up.t} · ${end?.t}`)
})
test('올리다 꺼졌으면: 켜서 되돌린 뒤에야 조사 도구를 설치하고 AI 를 띄운다', async (t) => {
  const { pes, b } = await start(t, (h) => {
    const { prefix } = put(h, 'claude', W ? 'npm-win' : 'npm', '2.1.300'), mods = join(prefix, ...(W ? [] : ['lib']), 'node_modules'), at = join(mods, '@anthropic-ai', 'claude-code'), dir = join(mods, '.pes-claude'); put(h, 'codex', CX, '0.180.0')
    mkdirSync(dir); renameSync(at, join(dir, 'old0')); mkdirSync(join(h, '.config', 'pes-bridge'), { recursive: true })
    writeFileSync(join(h, '.config', 'pes-bridge', 'cli.json'), JSON.stringify({ 'claude-code': { tried: { to: '2.1.358', at: Date.now() }, doing: { dir, was: '2.1.300', to: '2.1.358', how: 'npm', bin: join(prefix, W ? 'claude.cmd' : 'bin/claude'), moves: [{ at, old: join(dir, 'old0'), neu: join(dir, 'new') }] } } }))
  }, { net: NET, env: FAST })
  const m = await until(() => pes.models[0], 20_000, '모델 목록'); assert.equal(m.cli['claude-code'].ver, '2.1.300'); assert.equal(m.cli['claude-code'].state, 'failed'); assert.ok(m.list['claude-code'].length)
  const l = calls(b.log), tools = l.findIndex((c) => c.kind === 'tools-end'), first = l.findIndex((c) => c.kind === 'claude'); assert.ok(first >= 0 && first < tools, '되돌리기가 먼저'); assert.match(b.out, /되돌렸어요/)
})
test('cli.mjs 가 없어도 브리지는 켜져 일한다 — AI 올리기만 꺼진다', async (t) => {
  const { pes, b } = await start(t, old, { net: NET, env: FAST, plan: { to: '2.1.358' }, without: 'cli.mjs', ...round('codex') })
  const m = await until(() => pes.models[0], 20_000, '모델 목록'); assert.ok(m.list.codex.length); assert.equal(m.ready.codex, true); await until(() => pes.beats.some((x) => x.phase === 'done'), 20_000, '일 끝')
  assert.equal(did(b, UP).length, 0); assert.match(b.out, /올리는 기능을 켜지 못했어요/)
})
test('올리다 실패하면 쓰던 버전으로 일하고, 실패를 되풀이하지 않는다', async (t) => {
  let left = 0
  const { pes, b } = await start(t, old, { net: NET, env: FAST, plan: { fail: 'network down' }, pes: { work: () => (left ? { chats: [{ slug: 'p', id: 1 }] } : {}) } })
  await until(() => pes.models.find((x) => x.cli['claude-code'].state === 'failed'), 15_000, 'failed'); await new Promise((r) => setTimeout(r, 1000)); assert.equal(did(b, UP).length, 1)
  left = 1; pes.notify('p chat'); await until(() => pes.beats.some((x) => x.phase === 'done'), 10_000, '채팅 답'); left = 0
})
test('Windows: 일이 없으면 npm 으로 깐 Codex 를 올린다', async (t) => {
  const { pes, b } = await start(t, (h) => { put(h, 'claude', 'native-win', '2.1.358'); put(h, 'codex', 'npm-win', '0.172.0') }, { win: true, net: NET, env: FAST, plan: { to: '0.180.0' } })
  await until(() => pes.models.find((x) => x.cli.codex.ver === '0.180.0'), 15_000, '새 버전'); assert.equal(did(b, 'install').length, 1)
})
for (const [name, win, claude, extra, flag] of [['--effort 가 있는 Codex', W, CL, {}, true], ['--effort 가 없는 옛 Codex', W, CL, { noFlag: '--effort' }, false], ...(W ? [] : [['Windows 흉내', true, 'native-win', {}, true]])])
  test(`Codex 일 띄우기: ${name}`, async (t) => {
    const { b, pes } = await start(t, (h) => { put(h, 'claude', claude, '2.1.358'); put(h, 'codex', win ? 'npm-win' : 'npm', '0.180.0', extra) }, { net: NET, win, ...round('codex') })
    const p = await until(() => calls(b.log).find((c) => c.kind === 'prompt'), 15_000, '지시문'); await until(() => pes.beats.some((x) => x.phase === 'done'), 10_000, '끝')
    const a = calls(b.log).find((c) => c.kind === 'codex' && c.a[0] === 'exec' && c.a[1] !== '--help').a
    assert.ok(p.text.startsWith('너는 PES(정책 연구보고서 작성 서비스)')); assert.ok(p.text.includes('\n7) 처리한 뒤') && p.text.includes('「확인하지 못함」') && p.text.trimEnd().endsWith('이 프로젝트만 본다.'))
    assert.ok(a.includes('shell_environment_policy.exclude=["PES_MCP_TOKEN"]'), a.join(' ')); assert.ok(a.includes(`mcp_servers.pes.url="${pes.base}/mcp"`)); assert.ok(a.includes('approval_policy="never"'))
    assert.equal(a[a.indexOf('-m') + 1], 'gpt-new')
    if (flag) assert.equal(a[a.indexOf('--effort') + 1], 'low'); else { assert.ok(a.includes('model_reasoning_effort="low"')); assert.equal(a.includes('--effort'), false) }
  })
for (const how of W ? ['npm-win', 'native-win'] : ['npm', 'npm-win'])
  test(`Claude Code 일 띄우기: ${how}`, async (t) => {
    const win = how.endsWith('win')
    const { b, home } = await start(t, (h) => { put(h, 'claude', how, '2.1.358'); put(h, 'codex', win ? 'npm-win' : 'npm', '0.180.0') }, { net: NET, win, ...round('claude-code') })
    const p = await until(() => calls(b.log).find((c) => c.kind === 'prompt'), 15_000, '지시문'), a = spawned(b)[0].a
    assert.ok(p.text.includes('\n1) pes MCP 의 pending_work')); assert.equal(a[a.indexOf('--mcp-config') + 1], join(home, '.config', 'pes-bridge', 'accounts', 'a1', 'mcp.json'))
    assert.ok(a.includes('--restricted') && a.includes('Bash(kosis:*)')); assert.equal(a[a.indexOf('--model') + 1], 'opus[1m]')
  })
test('로그아웃된 Codex 는 붙은 AI 로 알리지 않는다', async (t) => {
  const { pes } = await start(t, (h) => { put(h, 'claude', CL, '2.1.358'); put(h, 'codex', CX, '0.180.0', { login: false }) }, { net: NET })
  const m = await until(() => pes.models[0], 8000, '모델 목록'); assert.equal(m.ready.codex, false); assert.equal(m.ready[CK], true)
})
})
