// 브리지를 통째로 띄워 보는 시험 — 가짜 PES 서버 · 가짜 AI · 임시 홈. Windows 는 흉내다(win-sim.mjs)
import { describe, test } from 'node:test'
import assert from 'node:assert/strict'
import { join } from 'node:path'
import { bridge, calls, put, script, tempHome, until } from './kit.mjs'
import { fakePes } from './fake-pes.mjs'

const src = process.env.PES_TEST_SRC // 고치기 전 판의 worker 폴더를 주면 그것으로 돌린다(재현용)
async function start(t, setup, o = {}) {
  const home = tempHome(), pes = await fakePes(o.pes)
  const made = setup(home)
  const b = bridge(home, pes, { ...o, ...(src ? { src } : {}) })
  if (o.plan) b.plan(o.plan)
  t.after(() => { b.stop(); pes.close(); if (process.env.PES_TEST_LOG) console.log(b.out) })
  return { home, pes, b, made }
}

// 시험마다 홈 · 서버가 따로라 함께 돌린다
describe('브리지', { concurrency: 4 }, () => {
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
test('macOS: 모델 목록을 올린다', async (t) => {
  const { pes } = await start(t, (h) => { put(h, 'claude', 'native', '2.1.358'); put(h, 'codex', 'npm', '0.180.0') })
  const m = await until(() => pes.models[0], 8000, '모델 목록')
  assert.deepEqual(Object.keys(m.list).sort(), ['claude-code', 'codex', 'opencode'])
})
if (!src) {
const C = 'https://downloads.claude.ai/claude-code-releases/latest', X = 'https://registry.npmjs.org/@openai/codex/latest'
const old = (h) => { put(h, 'claude', 'native', '2.1.300'); put(h, 'codex', 'npm', '0.180.0') }
const NET = { [C]: '2.1.358', [X]: { version: '0.180.0' } }, FAST = { PES_BRIDGE_TICK_MS: '100' }
const did = (b, w) => calls(b.log).filter((c) => c.a[0] === w)
const spawned = (b) => calls(b.log).filter((c) => c.kind === 'claude' && c.a.includes('--mcp-config')) // 일로 띄운 claude

test('버전을 모델 목록과 함께 알리고, Codex 의 persistent 는 목록에서 뺀다', async (t) => {
  const { pes } = await start(t, old, { net: NET, env: { PES_BRIDGE_NO_AI_UPDATE: '1' } })
  const m = await until(() => pes.models[0], 8000, '모델 목록')
  assert.deepEqual(m.cli, { 'claude-code': { ver: '2.1.300', latest: '2.1.358', state: 'manual', how: 'native' }, codex: { ver: '0.180.0', latest: '0.180.0', state: 'ok', how: 'npm' } })
  assert.deepEqual(m.list.codex[0].efforts, ['low', 'ultra'])
})
test('모델 목록이 비어도 버전은 알리고 로그를 남긴다', async (t) => {
  const { pes, b } = await start(t, (h) => { put(h, 'claude', 'native', '2.1.358', { noModels: true }); put(h, 'codex', 'npm', '0.180.0', { noModels: true }); }, { net: NET, noOpencode: true })
  const m = await until(() => pes.models[0], 8000, '버전')
  assert.deepEqual(m.list, {}); assert.equal('ready' in m, false); assert.equal(m.cli.codex.ver, '0.180.0')
  assert.match(b.out, /모델 목록이 비어 있어/); assert.match(b.out, /Codex 의 모델 목록을 읽지 못했어요: models unavailable/)
})
for (const [name, env] of [['PES_BRIDGE_NO_AI_UPDATE=1', { PES_BRIDGE_NO_AI_UPDATE: '1' }], ['PES_BRIDGE_NO_UPDATE=1', { PES_BRIDGE_NO_UPDATE: '1' }], ['시험 모드', { PES_BRIDGE_TEST: '1' }]])
  test(`올리지 않는다: ${name}`, async (t) => { const { pes, b } = await start(t, old, { net: NET, env: { ...FAST, ...env }, plan: { to: '2.1.358' } }); await until(() => pes.models[0]); await new Promise((r) => setTimeout(r, 1000)); assert.equal(did(b, 'update').length, 0) })
test('일이 없으면 올리고, 바뀐 버전을 바로 알린다', async (t) => {
  const { pes, b } = await start(t, old, { net: NET, env: FAST, plan: { to: '2.1.358' } })
  const m = await until(() => pes.models.find((x) => x.cli['claude-code'].ver === '2.1.358'), 15_000, '새 버전')
  assert.equal(pes.models[0].cli['claude-code'].state, 'wait'); assert.equal(m.cli['claude-code'].state, 'ok'); assert.equal(did(b, 'update').length, 1)
})
test('일하는 중에는 올리지 않고, 끝난 뒤에 올린다', async (t) => {
  let left = 1
  const { pes, b } = await start(t, old, { net: NET, env: { ...FAST, PES_FAKE_RUN_MS: '3000' }, plan: { to: '2.1.358' }, pes: { work: () => (left ? { chats: [{ slug: 'p', id: 1 }] } : {}) } })
  await until(() => spawned(b).length, 8000, '채팅 답 시작'); left = 0
  await until(() => pes.models[0]); await new Promise((r) => setTimeout(r, 1000)); assert.equal(did(b, 'update').length, 0)
  await until(() => did(b, 'update').length, 10_000, '올리기')
  assert.ok(did(b, 'update')[0].t - spawned(b)[0].t >= 3000)
})
test('올리는 동안 들어온 일은 끝난 뒤에 시작한다', async (t) => {
  let left = 0
  const { pes, b } = await start(t, old, { net: NET, env: FAST, plan: { to: '2.1.358', slow: 2500 }, pes: { work: () => (left ? { chats: [{ slug: 'p', id: 1 }] } : {}) } })
  const up = await until(() => did(b, 'update')[0], 10_000, '올리기'); left = 1; pes.notify('p chat')
  const s = await until(() => spawned(b)[0], 10_000, '채팅 답'); left = 0
  assert.ok(s.t - up.t >= 2500, `${s.t - up.t}`); assert.match(b.out, /끝나면 시작해요/)
})
test('올리다 실패하면 쓰던 버전으로 일하고, 실패를 되풀이하지 않는다', async (t) => {
  let left = 0
  const { pes, b } = await start(t, old, { net: NET, env: FAST, plan: { fail: 'network down' }, pes: { work: () => (left ? { chats: [{ slug: 'p', id: 1 }] } : {}) } })
  await until(() => pes.models.find((x) => x.cli['claude-code'].state === 'failed'), 15_000, 'failed'); await new Promise((r) => setTimeout(r, 1000)); assert.equal(did(b, 'update').length, 1)
  left = 1; pes.notify('p chat'); await until(() => pes.beats.some((x) => x.phase === 'done'), 10_000, '채팅 답'); left = 0
})
test('Windows: 일이 없으면 npm 으로 깐 Codex 를 올린다', async (t) => {
  const { pes, b } = await start(t, (h) => { put(h, 'claude', 'native-win', '2.1.358'); put(h, 'codex', 'npm-win', '0.172.0'); script(join(h, '.pes', 'runtime', 'node', 'npm.cmd'), 'npm', 'x') }, { win: true, net: NET, env: FAST, plan: { to: '0.180.0' } })
  await until(() => pes.models.find((x) => x.cli.codex.ver === '0.180.0'), 15_000, '새 버전'); assert.equal(did(b, 'install').length, 1)
})
}
})
