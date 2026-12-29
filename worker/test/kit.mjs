// 시험 도우미 — 임시 홈에 가짜 AI 를 여러 설치 방법의 꼴로 깔고, 브리지를 복사해 띄운다. 이 컴퓨터의 진짜 ~/.pes · 진짜 AI 는 건드리지 않는다
import { execFileSync, spawn } from 'node:child_process'
import { chmodSync, copyFileSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'
import { nativePut } from './fake-cli.mjs'
const HERE = dirname(fileURLToPath(import.meta.url)), FAKE = join(HERE, 'fake-cli.mjs')
export const PKG = { claude: '@anthropic-ai/claude-code', codex: '@openai/codex' }
export const REAL_WIN = process.platform === 'win32' // 진짜 Windows 에서 도는 중 — 흉내를 쓰지 않는다
// 홈 이름에 빈칸 · 한글을 넣는다 — 사용자 이름이 그런 컴퓨터가 있다
export const tempHome = () => { const d = join(realpathSync.native(mkdtempSync(join(tmpdir(), 'pes-cli-'))), '홍 길동'); mkdirSync(d); process.on('exit', () => { try { rmSync(dirname(d), { recursive: true, force: true, maxRetries: 5 }) } catch {} }); return d }
// 진짜 Windows 의 .exe 흉내 — 옆의 <이름>.exe.args 에 적힌 명령에 받은 인자를 그대로 붙여 띄우는 작은 프로그램(Windows 에 늘 있는 csc.exe 로 만든다)
let exe = null
function launcher() {
  if (exe) return exe
  const d = mkdtempSync(join(tmpdir(), 'pes-exe-')), cs = join(d, 'l.cs'); exe = join(d, 'l.exe')
  writeFileSync(cs, `using System; using System.Diagnostics; using System.IO; using System.Reflection;
class L { static int Main() {
  var c = Environment.CommandLine; int i = c[0] == '"' ? c.IndexOf('"', 1) + 1 : c.IndexOf(' '); var rest = i <= 0 || i >= c.Length ? "" : c.Substring(i);
  var l = File.ReadAllLines(Assembly.GetExecutingAssembly().Location + ".args");
  var p = Process.Start(new ProcessStartInfo(l[0], l[1] + rest) { UseShellExecute = false }); p.WaitForExit(); return p.ExitCode; } }`)
  execFileSync(join(process.env.SystemRoot, 'Microsoft.NET', 'Framework64', 'v4.0.30319', 'csc.exe'), ['/nologo', `/out:${exe}`, cs])
  return exe
}
export function script(file, kind, info) {
  mkdirSync(dirname(file), { recursive: true })
  if (REAL_WIN && /\.exe$/.test(file)) { copyFileSync(launcher(), file); writeFileSync(file + '.args', `${process.execPath}\n"${FAKE}" ${kind} "${info}"\n`) }
  else if (REAL_WIN) writeFileSync(file, `@ECHO off\r\nchcp 65001 >nul\r\nSETLOCAL\r\n"${process.execPath}" "${FAKE}" ${kind} "${info}" %*\r\n`) // npm 이 만드는 .cmd 처럼 %* 로 넘긴다
  else { writeFileSync(file, `#!/bin/sh\nexec "${process.execPath}" "${FAKE}" ${kind} "${info}" "$@"\n`); chmodSync(file, 0o755) }
  return file
}
/** 설치 꼴 만들기 → {bin, info(설치 정보 파일)} */
export function put(home, kind, how, version, extra = {}) {
  const info = { version, ...extra }
  if (how === 'npm') { // macOS · Linux: <prefix>/bin/<이름> → ../lib/node_modules/<패키지>/…
    const prefix = join(home, '.pes', 'runtime'), pkg = join(prefix, 'lib', 'node_modules', ...PKG[kind].split('/')), pj = join(pkg, 'package.json'), bin = join(prefix, 'bin', kind)
    script(join(pkg, 'bin', `${kind}.js`), kind, pj); writeFileSync(pj, JSON.stringify(info)); mkdirSync(dirname(bin), { recursive: true }); rmSync(bin, { force: true }); symlinkSync(join(pkg, 'bin', `${kind}.js`), bin)
    return { bin, info: pj, prefix }
  }
  if (how === 'npm-win') { // Windows: <prefix>\<이름>.cmd + <prefix>\node_modules\<패키지>
    const prefix = join(home, 'AppData', 'Roaming', 'npm'), pj = join(prefix, 'node_modules', ...PKG[kind].split('/'), 'package.json')
    mkdirSync(dirname(pj), { recursive: true }); writeFileSync(pj, JSON.stringify(info))
    return { bin: script(join(prefix, `${kind}.cmd`), kind, pj), info: pj, prefix }
  }
  if (how === 'brew') { // Caskroom 의 실행 파일로 가는 링크
    const real = join(home, 'brew', 'Caskroom', kind === 'claude' ? 'claude-code' : 'codex', version, kind), pj = real + '.json'
    script(real, kind, pj); writeFileSync(pj, JSON.stringify(info)); const bin = join(home, '.local', 'bin', kind); mkdirSync(dirname(bin), { recursive: true }); symlinkSync(real, bin)
    return { bin, info: pj }
  }
  if (how === 'native' && kind === 'claude') {
    const link = join(home, '.local', 'bin', 'claude'), dir = join(home, '.local', 'share', 'claude', 'versions'), state = join(home, 'state')
    mkdirSync(dirname(link), { recursive: true }); mkdirSync(state, { recursive: true }); nativePut({ dir, link, state, self: FAKE, node: process.execPath }, version, info)
    return { bin: link, info: join(state, `${version}.json`) }
  }
  if (how === 'native-win') { // %USERPROFILE%\.local\bin\claude.exe + .local\share\claude
    const bin = join(home, '.local', 'bin', 'claude.exe'), pj = join(home, 'claude-win.json'); mkdirSync(join(home, '.local', 'share', 'claude'), { recursive: true }); writeFileSync(pj, JSON.stringify(info))
    return { bin: script(bin, kind, pj), info: pj }
  }
  if (how === 'native') { // Codex: ~/.codex/packages/standalone/releases/<버전>-<대상>/bin/codex
    const real = join(home, '.codex', 'packages', 'standalone', 'releases', `${version}-x`, 'bin', 'codex'), pj = join(home, 'codex-native.json')
    script(real, kind, pj); writeFileSync(pj, JSON.stringify(info)); const bin = join(home, '.local', 'bin', 'codex'); mkdirSync(dirname(bin), { recursive: true }); symlinkSync(real, bin)
    return { bin, info: pj }
  }
  const bin = join(home, '.local', 'bin', REAL_WIN ? `${kind}.exe` : kind), pj = join(home, `${kind}-other.json`); writeFileSync(pj, JSON.stringify(info)); return { bin: script(bin, kind, pj), info: pj }
}
export const calls = (f) => (existsSync(f) ? readFileSync(f, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)) : [])
export const until = async (f, ms = 20_000, what = '') => { const t = Date.now(); for (;;) { const v = await f(); if (v) return v; if (Date.now() - t > ms) throw new Error(`기다리던 일이 없었다: ${what || f}`); await new Promise((r) => setTimeout(r, 50)) } }
// 진짜 Windows 에서 넘겨줄 최소한의 환경 — 러너의 다른 값(키 등)은 넘기지 않는다
const WIN_ENV = () => ({ PATH: `${process.env.SystemRoot}\\System32;${process.env.SystemRoot};${process.env.SystemRoot}\\System32\\WindowsPowerShell\\v1.0`, ...Object.fromEntries(['SystemRoot', 'SystemDrive', 'comspec', 'PATHEXT', 'TEMP', 'TMP', 'USERNAME', 'ProgramFiles', 'ProgramData'].filter((k) => process.env[k]).map((k) => [k, process.env[k]])) })
/** 브리지를 임시 홈에 복사해 띄운다. src 로 다른 판(예: 고치기 전)도 띄울 수 있다 */
export function bridge(home, pes, { win = false, net = {}, env = {}, noOpencode = false, src = join(HERE, '..') } = {}) {
  const dir = join(home, '.pes', 'bridge', 'worker'), acc = join(home, '.config', 'pes-bridge', 'accounts', 'a1')
  cpSync(src, dir, { recursive: true }); mkdirSync(acc, { recursive: true }); writeFileSync(join(acc, 'key'), `pes_${'a'.repeat(24)}`)
  writeFileSync(join(dir, 'tools.sh'), 'exit 0\n'); writeFileSync(join(dir, 'tools.ps1'), 'exit 0\r\n') // 조사 도구를 진짜로 받지 않게
  // 이 컴퓨터의 진짜 opencode(/opt/homebrew/bin)가 끼어들지 않게 — 모델 하나를 답하는 가짜를 앞에 둔다
  const oc = win ? join(home, 'AppData', 'Roaming', 'npm', 'opencode.cmd') : join(home, '.pes', 'runtime', 'bin', 'opencode')
  mkdirSync(dirname(oc), { recursive: true })
  writeFileSync(oc, REAL_WIN ? `@ECHO off\r\nif "%~1"=="models" echo ${noOpencode ? '-' : 'x/y'}\r\n` : `#!/bin/sh\n[ "$1" = models ] && echo "${noOpencode ? '' : 'x/y'}"\nexit 0\n`); chmodSync(oc, 0o755)
  const netFile = join(home, 'net.json'), log = join(home, 'fake.log'), netLog = join(home, 'net.log'), plan = join(home, 'plan.json')
  writeFileSync(netFile, JSON.stringify(net))
  const p = spawn(process.execPath, ['--import', pathToFileURL(join(HERE, 'win-sim.mjs')).href, join(dir, 'worker.mjs')], { env: { ...(REAL_WIN ? { ...WIN_ENV(), USERPROFILE: home } : { PATH: '/usr/bin:/bin', comspec: 'cmd.exe' }), HOME: home, APPDATA: join(home, 'AppData', 'Roaming'), LOCALAPPDATA: join(home, 'AppData', 'Local'), PES_BASE: pes.base, PES_BRIDGE_REPO: 'none/none', PES_SIM_NET: netFile, PES_SIM_NETLOG: netLog, PES_FAKE_LOG: log, PES_FAKE_PLAN: plan, ...(win && !REAL_WIN ? { PES_SIM_WIN: '1' } : {}), ...env }, stdio: ['ignore', 'pipe', 'pipe'] })
  const b = { p, out: '', log, netLog, plan: (v) => writeFileSync(plan, JSON.stringify(v)), stop: () => p.kill('SIGKILL') }
  p.stdout.on('data', (d) => { b.out += d }); p.stderr.on('data', (d) => { b.out += d })
  return b
}
