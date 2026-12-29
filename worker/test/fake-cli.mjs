// 시험용 가짜 claude · codex · npm — node fake-cli.mjs <claude|codex|npm> <설치 정보 JSON> <인자…>
// 설치 정보: { version, noFlag(도움말에서 뺄 인자), broken(실행이 안 됨), login(false 면 로그아웃), native: {dir, link} }
// 새 버전의 성질은 PES_FAKE_PLAN(JSON 파일)로 준다: { to, noFlag, broken, login, fail(글 — 설치가 실패로 끝남), same(끝 코드 0 인데 그대로), slow(ms) }
import { spawn } from 'node:child_process'
import { appendFileSync, chmodSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
const [kind, file, ...a] = process.argv.slice(2)
const read = (f) => { try { return JSON.parse(readFileSync(f, 'utf8')) } catch { return {} } }
const me = read(file), plan = () => read(process.env.PES_FAKE_PLAN ?? '')
const out = (s) => process.stdout.write(s + '\n')
const die = (s, c = 1) => { process.stderr.write(s + '\n'); process.exit(c) }
const note = (v) => { if (process.env.PES_FAKE_LOG) appendFileSync(process.env.PES_FAKE_LOG, JSON.stringify(v) + '\n') }
note({ t: Date.now(), kind, a })
/** 일로 띄운 것 — 받은 지시문을 적고, PES_FAKE_HANG 이면 자식까지 띄워 놓고 멈춘다 */
async function work() {
  let text = ''; process.stdin.setEncoding('utf8'); for await (const d of process.stdin) text += d
  const c = process.env.PES_FAKE_HANG ? spawn(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], { stdio: 'inherit' }) : null
  note({ kind: 'prompt', a: [], text, pids: [process.pid, ...(c ? [c.pid] : [])] })
  if (c) await new Promise(() => {})
  await wait(Number(process.env.PES_FAKE_RUN_MS ?? 300))
}
const wait = (ms) => new Promise((r) => setTimeout(r, ms ?? 0))
const next = (p, v) => ({ version: v, ...(p.noFlag ? { noFlag: p.noFlag } : {}), ...(p.broken ? { broken: true } : {}), ...(p.login === false ? { login: false } : {}) })
/** 공식 설치기로 깐 꼴 — versions/<버전> 실행 파일 + ~/.local/bin/claude 링크 */
export function nativePut({ dir, link, state, self, node }, v, info) {
  mkdirSync(dir, { recursive: true })
  const f = join(dir, v)
  writeFileSync(join(state, `${v}.json`), JSON.stringify({ ...info, native: { dir, link, state, self, node } }))
  writeFileSync(f, `#!/bin/sh\nexec "${node}" "${self}" claude "${join(state, `${v}.json`)}" "$@"\n`); chmodSync(f, 0o755)
  rmSync(link, { force: true }); symlinkSync(f, link)
}
if (process.argv[1].endsWith('fake-cli.mjs')) {
  if (kind === 'npm') {
    if (a[0] === '--version') { out(process.env.PES_FAKE_NPM ?? '11.20.0'); process.exit(0) }
    const p = plan(), prefix = a[a.indexOf('--prefix') + 1], spec = a.find((x) => /^@.+@.+$/.test(x) && !x.startsWith('--')), i = spec.lastIndexOf('@'), pkg = spec.slice(0, i), want = spec.slice(i + 1)
    await wait(p.slow)
    if (p.fail) die(p.fail)
    const pj = [join(prefix, 'lib', 'node_modules'), join(prefix, 'node_modules')].map((d) => join(d, ...pkg.split('/'), 'package.json')).find(existsSync)
    if (/^\d/.test(want)) writeFileSync(pj, JSON.stringify({ version: want }))
    else if (!p.same) writeFileSync(pj, JSON.stringify(next(p, p.to)))
    process.exit(0)
  }
  if (me.broken) die('Error: native binary not installed.')
  if (a[0] === '--version') { out(kind === 'claude' ? `${me.version} (Claude Code)` : `codex-cli ${me.version}`); process.exit(0) }
  const help = (l) => { out(l.filter((x) => x !== me.noFlag).map((x) => `  ${x} <v>   설명`).join('\n')); process.exit(0) }
  if (kind === 'claude') {
    if (a[0] === '--help') help(['--print', '--mcp-config', '--strict-mcp-config', '--allowedTools', '--tools', '--add-dir', '--restricted', '--model', '--effort', '--output-format', '--input-format', '--verbose', '--include-partial-messages', '--setting-sources'])
    if (a[0] === 'auth') { out(JSON.stringify({ loggedIn: me.login !== false }, null, 2)); process.exit(0) }
    if (a[0] === 'update' || a[0] === 'install') {
      const p = plan(); await wait(p.slow)
      if (a[0] === 'install') { nativePut(me.native, a[1], { version: a[1] }); process.exit(0) }
      if (p.fail) die(p.fail)
      if (p.lostExe) { renameSync(p.lostExe, `${p.lostExe}.old.1700000000000`); die('update failed') }
      if (!p.same) nativePut(me.native, p.to, next(p, p.to))
      process.exit(0)
    }
    if (a.includes('--input-format')) {
      process.stdin.once('data', () => out(JSON.stringify({ type: 'control_response', response: { subtype: 'success', request_id: 'models', response: { models: me.noModels ? [] : [{ value: 'default', displayName: 'Default' }, { value: 'opus', displayName: 'Opus', description: 'd', supportedEffortLevels: ['low', 'high'] }], account: { ok: 1 } } } })))
      process.stdin.on('end', () => process.exit(0)); await new Promise(() => {})
    }
    await work()
    out(JSON.stringify({ type: 'result', subtype: 'success', result: 'ok' })); process.exit(0)
  }
  if (a[0] === '--help') { out(`Commands:\n  exec    x\n${me.noUpdate ? '' : '  update            Update Codex\n'}`); process.exit(0) }
  if (a[0] === 'exec' && a[1] === '--help') help(['--json', '--skip-git-repo-check', '--ignore-user-config', '--ignore-rules', '--disable', '--config', '--model', '--sandbox', '--add-dir', '--cd', '--effort'])
  if (a[0] === 'sandbox') help(['--permission-profile'])
  if (a[0] === 'login') { process.stderr.write(me.login === false ? 'Not logged in\n' : 'Logged in using ChatGPT\n'); process.exit(0) }
  if (a[0] === 'debug') {
    if (me.noModels) die('models unavailable')
    out(JSON.stringify({ models: [
      { slug: 'gpt-new', display_name: 'New', description: 'n', visibility: 'list', priority: 1, default_reasoning_level: 'low', supported_reasoning_levels: [{ effort: 'low' }, { effort: 'ultra' }, { effort: 'persistent' }] },
      { slug: 'gpt-hide', visibility: 'hide', supported_reasoning_levels: [] }] })); process.exit(0)
  }
  if (a[0] === 'update') { const p = plan(); await wait(p.slow); if (p.fail) die(p.fail); writeFileSync(file, JSON.stringify(next(p, p.to))); process.exit(0) }
  if (a[0] === 'exec') { await work(); out(JSON.stringify({ type: 'item.completed', item: { type: 'agent_message', text: 'ok' } })); process.exit(0) }
  die('?')
}
