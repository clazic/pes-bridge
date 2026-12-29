// 시험용 가짜 claude · codex · npm — node fake-cli.mjs <claude|codex|npm> <설치 정보 JSON> <인자…>
// 설치 정보: { version, noFlag(도움말에서 뺄 인자), broken(실행이 안 됨), login(false 면 로그아웃), native: {dir, link} }
// 새 버전의 성질은 PES_FAKE_PLAN(JSON 파일)로 준다: { to, noFlag, broken, login, muteHelp(도움말을 못 읽게 할 횟수), fail(글 — 설치가 실패로 끝남), failBack(예전 버전을 다시 까는 것이 실패), same(끝 코드 0 인데 그대로), slow(ms),
//   lower(npm 이 이 버전을 깐다 — 뒤처진 거울), lostExe(Windows: 쓰던 claude.exe 를 옮겨 놓고 실패), brokenExe(그 자리에 실행되지 않는 새것을 놓음) }
// 가짜 npm 은 진짜처럼 쓰던 패키지를 먼저 치우고(그 뒤 slow 만큼 걸린다) 새것을 놓는다 — 도중에 끊기면 없는 채로 남는다. 설정은 PES_FAKE_NPMRC(JSON)
import { spawn } from 'node:child_process'
import { appendFileSync, existsSync, readFileSync, realpathSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { codexPut, nativePut, npmPut, PKG } from './put.mjs'
const [kind, info, ...a] = process.argv.slice(2)
const read = (f) => { try { return JSON.parse(readFileSync(f, 'utf8')) } catch { return {} } }
const file = info?.includes('|') ? join(dirname(realpathSync(info.split('|')[0])), info.split('|')[1]) : info // 'script|길': 그 스크립트 자리에서 본 길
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
if (process.argv[1].endsWith('fake-cli.mjs')) {
  if (kind === 'tools') { if (a[0] === 'install') await wait(Number(process.env.PES_FAKE_TOOLS_S ?? 0) * 1000); note({ t: Date.now(), kind: 'tools-end', a }); process.exit(0) }
  if (kind === 'npm') {
    if (a[0] === '--version') { out(process.env.PES_FAKE_NPM ?? '11.20.0'); process.exit(0) }
    const p = plan(), rc = JSON.parse(process.env.PES_FAKE_NPMRC || '{}'), win = file === 'win'
    if (a[0] === 'config') { out(a.slice(2).filter((k) => !k.startsWith('-')).map((k) => `${k}=${rc[k] ?? { 'ignore-scripts': false, omit: '', optional: null, prefix: process.env.PES_FAKE_PREFIX }[k] ?? ''}`).join('\n')); process.exit(0) }
    const spec = a.find((x) => /^@.+@.+$/.test(x) && !x.startsWith('--')), i = spec.lastIndexOf('@'), pkg = spec.slice(0, i), want = spec.slice(i + 1), k = Object.keys(PKG).find((x) => PKG[x] === pkg)
    if (a[0] === 'view') { const v = rc[`view ${pkg}`] ?? { claude: '2.1.358', codex: '0.180.0' }[k]; if (!v) die('npm error code E404'); out(v); process.exit(0) }
    const prefix = a[a.indexOf('--prefix') + 1], dir = join(prefix, ...(win ? [] : ['lib']), 'node_modules', ...pkg.split('/')), had = existsSync(dir), back = /^\d/.test(want) && want !== p.to && had
    if (p.fail) { await wait(p.slow); die(p.fail) }
    if (p.failBack && back) { rmSync(dir, { recursive: true, force: true }); die('npm error network') }
    if (!win) process.title = `npm install ${pkg}` // 진짜 npm 도 제 이름을 바꿔 ps 에 폴더가 보이지 않는다
    if (p.same && had) process.exit(0)
    rmSync(dir, { recursive: true, force: true }); await wait(p.slow)
    const ver = p.lower ?? (/^\d/.test(want) ? want : p.to), shell = k === 'claude' && rc['ignore-scripts'] || /optional/.test(rc.omit ?? '')
    npmPut(prefix, win, k, { ...(back ? { version: want } : next(p, ver)), ...(shell ? { broken: true } : {}), ...(p.part ? { broken: true, optionalDependencies: { [`${pkg}-this-pc`]: ver } } : {}) }) // part: 이 컴퓨터용 실행 파일을 받지 못했는데 끝 코드는 0
    process.exit(0)
  }
  if (me.broken) die('Error: cannot run')
  if (a[0] === '--version') { out(kind === 'claude' ? `${me.version} (Claude Code)` : `codex-cli ${me.version}`); process.exit(0) }
  const mute = () => { const p = plan(); if (!(p.muteHelp > 0) || me.version !== p.to) return; writeFileSync(process.env.PES_FAKE_PLAN, JSON.stringify({ ...p, muteHelp: p.muteHelp - 1 })); die('Error: try again') }
  const help = (l) => { mute()
    out(l.filter((x) => x !== me.noFlag).map((x) => `  ${x} <v>   설명`).join('\n')); process.exit(0) }
  if (kind === 'claude') {
    if (a[0] === '--help') help(['--print', '--mcp-config', '--strict-mcp-config', '--allowedTools', '--tools', '--add-dir', '--restricted', '--model', '--effort', '--output-format', '--input-format', '--verbose', '--include-partial-messages', '--setting-sources'])
    if (a[0] === 'auth') { out(JSON.stringify({ loggedIn: me.login !== false }, null, 2)); process.exit(0) }
    if (a[0] === 'update' || a[0] === 'install') {
      const p = plan(); await wait(p.slow)
      if (a[0] === 'install') { nativePut(me.native, a[1], { version: a[1] }); process.exit(0) }
      if (p.fail) die(p.fail)
      if (p.brokenExe) { renameSync(p.brokenExe, `${p.brokenExe}.old.1700000000000`); writeFileSync(p.brokenExe, 'x'); process.exit(0) }
      if (p.lostExe) { renameSync(p.lostExe, `${p.lostExe}.old.1700000000000`); die('update failed') }
      if (!me.native) p.same || writeFileSync(file, JSON.stringify(next(p, p.to))) // Windows 공식 설치
      else if (!p.same) { nativePut(me.native, p.to, next(p, p.to)); if (p.prune) rmSync(join(me.native.dir, me.version), { force: true }) }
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
  if (a[0] === 'update') { const p = plan(); await wait(p.slow); if (p.fail) die(p.fail); codexPut(me.native, p.to, next(p, p.to)); if (p.prune) rmSync(dirname(file), { recursive: true, force: true }); process.exit(0) }
  if (a[0] === 'exec') { await work(); out(JSON.stringify({ type: 'item.completed', item: { type: 'agent_message', text: 'ok' } })); process.exit(0) }
  die('?')
}
