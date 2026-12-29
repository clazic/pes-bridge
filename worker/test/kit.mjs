// 시험 도우미 — 임시 홈에 가짜 AI 를 여러 설치 방법의 꼴로 깔고, 브리지를 복사해 띄운다. 이 컴퓨터의 진짜 ~/.pes · 진짜 AI 는 건드리지 않는다
import { spawn } from 'node:child_process'
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { PKG, put, REAL_WIN, script } from './put.mjs'
export { PKG, put, REAL_WIN, script }
const HERE = dirname(fileURLToPath(import.meta.url))
// worker.mjs 는 불러오면 브리지가 켜진다 — AI 를 띄우는 두 함수만 떼어 온다
const part = /\/\/ ── AI 띄우기 ──.*\n([\s\S]*?)\/\/ ── \/AI 띄우기 ──/.exec(readFileSync(join(HERE, '..', 'worker.mjs'), 'utf8').replace(/\r/g, ''))[1] // Windows 의 git 은 줄 끝을 바꿔 받는다
export const { cmdLine, codexIn } = await import(`data:text/javascript,${encodeURIComponent(`${part}\nexport { cmdLine, codexIn }`)}`)
/** 가짜 npm — 브리지가 찾는 자리에 놓는다 */
export const npmAt = (home, win) => script(win ? join(home, '.pes', 'runtime', 'node', 'npm.cmd') : join(home, '.pes', 'runtime', 'bin', 'npm'), 'npm', win ? 'win' : 'unix')
// 홈 이름에 빈칸 · 한글을 넣는다 — 사용자 이름이 그런 컴퓨터가 있다
export const tempHome = () => { const d = join(realpathSync.native(mkdtempSync(join(tmpdir(), 'pes-cli-'))), '홍 길동'); mkdirSync(d); process.on('exit', () => { try { rmSync(dirname(d), { recursive: true, force: true, maxRetries: 5 }) } catch {} }); return d }
export const calls = (f) => (existsSync(f) ? readFileSync(f, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)) : [])
export const until = async (f, ms = 20_000, what = '') => { const t = Date.now(); for (;;) { const v = await f(); if (v) return v; if (Date.now() - t > ms) throw new Error(`기다리던 일이 없었다: ${what || f}`); await new Promise((r) => setTimeout(r, 50)) } }
// 진짜 Windows 에서 넘겨줄 최소한의 환경 — 러너의 다른 값(키 등)은 넘기지 않는다
const WIN_ENV = () => ({ PATH: `${process.env.SystemRoot}\\System32;${process.env.SystemRoot};${process.env.SystemRoot}\\System32\\WindowsPowerShell\\v1.0`, ...Object.fromEntries(['SystemRoot', 'SystemDrive', 'comspec', 'PATHEXT', 'TEMP', 'TMP', 'USERNAME', 'ProgramFiles', 'ProgramData'].filter((k) => process.env[k]).map((k) => [k, process.env[k]])) })
/** 브리지를 임시 홈에 복사해 띄운다. 고치기 전 판은 띄우지 않는다 — 예전 판의 되돌리기는 진짜 설치 스크립트를 불러 이 컴퓨터를 바꾼다 */
export function bridge(home, pes, { win = false, net = {}, env = {}, noOpencode = false, without = '' } = {}) {
  const dir = join(home, '.pes', 'bridge', 'worker'), acc = join(home, '.config', 'pes-bridge', 'accounts', 'a1')
  cpSync(join(HERE, '..'), dir, { recursive: true }); mkdirSync(acc, { recursive: true }); writeFileSync(join(acc, 'key'), `pes_${'a'.repeat(24)}`)
  // 조사 도구를 진짜로 받지 않게 — 부른 때만 적고, PES_FAKE_TOOLS_S 만큼 걸린다
  writeFileSync(join(dir, 'tools.sh'), `"${process.execPath}" "${join(HERE, 'fake-cli.mjs')}" tools x "$1"\n`); writeFileSync(join(dir, 'tools.ps1'), `& "${process.execPath}" "${join(HERE, 'fake-cli.mjs')}" tools x $args[0]\r\n`)
  if (without) rmSync(join(dir, without))
  // 이 컴퓨터의 진짜 opencode(/opt/homebrew/bin)가 끼어들지 않게 — 모델 하나를 답하는 가짜를 앞에 둔다
  const oc = win ? join(home, 'AppData', 'Roaming', 'npm', 'opencode.cmd') : join(home, '.pes', 'runtime', 'bin', 'opencode')
  mkdirSync(dirname(oc), { recursive: true })
  writeFileSync(oc, REAL_WIN ? `@ECHO off\r\nif "%~1"=="models" echo ${noOpencode ? '-' : 'x/y'}\r\n` : `#!/bin/sh\n[ "$1" = models ] && echo "${noOpencode ? '' : 'x/y'}"\nexit 0\n`); chmodSync(oc, 0o755)
  npmAt(home, win) // 이 컴퓨터의 진짜 npm 을 부르지 않게
  const netFile = join(home, 'net.json'), log = join(home, 'fake.log'), netLog = join(home, 'net.log'), plan = join(home, 'plan.json')
  writeFileSync(netFile, JSON.stringify(net))
  const p = spawn(process.execPath, ['--import', pathToFileURL(join(HERE, 'win-sim.mjs')).href, join(dir, 'worker.mjs')], { env: { ...(REAL_WIN ? { ...WIN_ENV(), USERPROFILE: home } : { PATH: '/usr/bin:/bin', comspec: 'cmd.exe' }), HOME: home, APPDATA: join(home, 'AppData', 'Roaming'), LOCALAPPDATA: join(home, 'AppData', 'Local'), PES_BASE: pes.base, PES_BRIDGE_REPO: 'none/none', PES_SIM_NET: netFile, PES_SIM_NETLOG: netLog, PES_FAKE_LOG: log, PES_FAKE_PLAN: plan, PES_FAKE_PREFIX: win ? join(home, 'AppData', 'Roaming', 'npm') : '', ...(win && !REAL_WIN ? { PES_SIM_WIN: '1' } : {}), ...env }, stdio: ['ignore', 'pipe', 'pipe'] })
  const b = { p, out: '', log, netLog, plan: (v) => writeFileSync(plan, JSON.stringify(v)), stop: () => p.kill('SIGKILL') }
  p.stdout.on('data', (d) => { b.out += d }); p.stderr.on('data', (d) => { b.out += d })
  return b
}
