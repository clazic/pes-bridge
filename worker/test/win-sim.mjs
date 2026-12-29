// 시험용 — macOS · Linux 에서 Windows 의 프로세스 띄우기를 흉내 낸다(진짜 Windows 가 아니다). 진짜 Windows 에서 시험할 때는 흉내를 켜지 않고 그대로 띄운다.
//   · .cmd · .bat 을 셸 없이 띄우면 Node 처럼 그 자리에서 EINVAL 을 던진다(node src/process_wrap.cc 의 IsWindowsBatchFile)
//   · cmd.exe /d /s /c "…" 는 줄을 Windows 규칙으로 잘라 첫 낱말(가짜 .cmd — 실행 권한이 있는 스크립트)을 띄운다
//   · powershell.exe · taskkill 은 흉내만 낸다
// 브리지를 통째로 시험할 때는 node --import win-sim.mjs worker.mjs 로 끼운다(PES_SIM_WIN=1). homedir · fetch 도 여기서 바꾼다.
import cp from 'node:child_process'
import os from 'node:os'
import { appendFileSync, readFileSync } from 'node:fs'
import { syncBuiltinESMExports } from 'node:module'

const real = { spawn: cp.spawn, execFile: cp.execFile }

/** Windows 프로그램이 명령줄을 인자로 자르는 규칙(CommandLineToArgv) */
export function splitArgs(line) {
  const out = []
  let cur = '', q = false, has = false
  for (let i = 0; i < line.length; i++) {
    let bs = 0
    while (line[i] === '\\') { bs++; i++ }
    if (line[i] === '"') {
      cur += '\\'.repeat(bs >> 1)
      if (bs % 2) cur += '"'
      else if (q && line[i + 1] === '"') { cur += '"'; i++ }
      else { q = !q; has = true }
      continue
    }
    cur += '\\'.repeat(bs)
    if (i >= line.length) break
    if (!q && /\s/.test(line[i])) { if (cur || has) out.push(cur); cur = ''; has = false } else cur += line[i]
  }
  if (cur || has) out.push(cur)
  return out
}
const einval = (f) => Object.assign(new Error('spawn EINVAL'), { errno: -4071, code: 'EINVAL', syscall: 'spawn', path: f })
/** [실제로 띄울 파일, 인자]. 셸 없는 .cmd 면 던진다 */
function resolve(file, args, opts) {
  if (/powershell(\.exe)?$/i.test(file)) return ['/bin/sh', ['-c', args.join(' ').includes('Win32.Registry') ? process.env.PES_SIM_REG || 'echo LocalMachine none; echo CurrentUser none' : process.env.PES_SIM_PS || ':']]
  if (/taskkill$/i.test(file)) { const i = args.indexOf('/pid'); return ['/bin/sh', ['-c', `/usr/bin/pkill -9 -P ${Number(args[i + 1])}; kill -9 ${Number(args[i + 1])}`]] }
  if (opts?.shell) { const t = splitArgs([file, ...args].join(' ')); return [t[0], t.slice(1)] }
  if (/\.(cmd|bat)$/i.test(file)) throw einval(file)
  if (/cmd(\.exe)?$/i.test(file)) {
    if (!opts?.windowsVerbatimArguments) throw new Error('시험: cmd.exe 는 windowsVerbatimArguments 로 불러야 한다')
    const line = args[args.length - 1].replace(/%%cd:~,%|%(\w+)%/g, (m, v) => (v ? process.env[v] ?? m : '%')) // cmd.exe 는 따옴표 안의 %이름% 도 푼다
    const t = splitArgs(line.replace(/^"|"$/g, ''))
    return [t[0], t.slice(1)]
  }
  return [file, args]
}
const plain = (o) => { const { shell, windowsVerbatimArguments, ...r } = o ?? {}; return r }
export function winSpawn(file, args = [], opts = {}) { const [f, a] = resolve(file, args, opts); return real.spawn(f, a, plain(opts)) }
export function winExecFile(file, args, opts, cb) {
  if (typeof args === 'function') return winExecFile(file, [], {}, args)
  if (typeof opts === 'function') return winExecFile(file, args, {}, opts)
  const [f, a] = resolve(file, args ?? [], opts); return real.execFile(f, a, plain(opts), cb)
}

if (process.env.PES_SIM_WIN === '1') {
  Object.defineProperty(process, 'platform', { value: 'win32' })
  cp.spawn = winSpawn; cp.execFile = winExecFile
}
// 브리지의 홈만 시험 폴더로 — 자식(AI)의 HOME 은 그대로 둘 수 있다
if (process.env.PES_SIM_HOME) os.homedir = () => process.env.PES_SIM_HOME
if (process.env.PES_SIM_WIN === '1' || process.env.PES_SIM_HOME) syncBuiltinESMExports()
// 바깥 주소는 부르지 않는다 — PES_SIM_NET(JSON 파일: {주소: 본문})에 있는 것만 답하고, 나머지는 끊긴 것으로 친다. 부른 주소는 PES_SIM_NETLOG 에 적는다
if (process.env.PES_SIM_NET) {
  const go = globalThis.fetch
  globalThis.fetch = async (u, o) => {
    const s = String(u)
    if (/^http:\/\/127\.0\.0\.1[:/]/.test(s)) return go(u, o)
    if (process.env.PES_SIM_NETLOG) appendFileSync(process.env.PES_SIM_NETLOG, s + '\n')
    const v = JSON.parse(readFileSync(process.env.PES_SIM_NET, 'utf8'))[s]
    if (v == null) throw new TypeError('fetch failed')
    return new Response(typeof v === 'string' ? v : JSON.stringify(v))
  }
}
