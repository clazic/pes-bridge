// 시험용 설치 꼴 — 가짜 AI 를 여러 설치 방법의 꼴로 놓는다. kit.mjs(시험)와 fake-cli.mjs(가짜 npm · claude update · codex update)가 함께 쓴다
import { execFileSync } from 'node:child_process'
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
export const FAKE = join(dirname(fileURLToPath(import.meta.url)), 'fake-cli.mjs')
export const PKG = { claude: '@anthropic-ai/claude-code', codex: '@openai/codex' }
export const REAL_WIN = process.platform === 'win32' && process.env.PES_SIM_WIN !== '1' // 진짜 Windows 에서 도는 중 — 흉내를 쓰지 않는다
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
// update 는 스크립트가 남아 있게 띄운다 — 진짜처럼 명령줄에 「<실행 파일> update」 가 보인다
const UPD = (fake, kind, info) => (info.startsWith('@') ? '' : `if [ "$1" = update ]; then "${process.execPath}" "${fake}" ${kind} "${info}" "$@"; exit $?; fi\n`)
export function script(file, kind, info) {
  mkdirSync(dirname(file), { recursive: true })
  // info 가 '@…' 면 그 스크립트 자리에서 본 길 — npm 패키지는 폴더째 자리가 바뀐다
  const at = info.startsWith('@'), rel = info.slice(1)
  if (REAL_WIN && /\.exe$/.test(file)) { copyFileSync(launcher(), file); writeFileSync(file + '.args', `${process.execPath}\n"${FAKE}" ${kind} "${info}"\n`) }
  else if (REAL_WIN) writeFileSync(file, `@ECHO off\r\nchcp 65001 >nul\r\nSETLOCAL\r\n"${process.execPath}" "${FAKE}" ${kind} "${at ? `%~f0|${rel}` : info}" %*\r\n`) // npm 이 만드는 .cmd 처럼 %* 로 넘긴다
  else { writeFileSync(file, `#!/bin/sh\n${kind === 'npm' ? '' : UPD(FAKE, kind, info)}exec "${process.execPath}" "${FAKE}" ${kind} "${at ? `$0|${rel}` : info}" "$@"\n`); chmodSync(file, 0o755) }
  return file
}
/** npm 전역 설치의 꼴. macOS · Linux: <prefix>/bin/<이름> → ../lib/node_modules/<패키지>/bin/… · Windows: <prefix>\\<이름>.cmd + <prefix>\\node_modules\\<패키지> */
export function npmPut(prefix, win, kind, info) {
  const pkg = join(prefix, ...(win ? [] : ['lib']), 'node_modules', ...PKG[kind].split('/')), pj = join(pkg, 'package.json'), bin = win ? join(prefix, `${kind}.cmd`) : join(prefix, 'bin', kind)
  mkdirSync(pkg, { recursive: true }); writeFileSync(pj, JSON.stringify(info)); writeFileSync(join(pkg, 'big.bin'), `${info.version}\n`.repeat(1000))
  if (win) script(bin, kind, `@${['node_modules', ...PKG[kind].split('/'), 'package.json'].join(REAL_WIN ? '\\' : '/')}`)
  else { script(join(pkg, 'bin', `${kind}.js`), kind, '@../package.json'); mkdirSync(dirname(bin), { recursive: true }); rmSync(bin, { force: true }); symlinkSync(join('..', 'lib', 'node_modules', ...PKG[kind].split('/'), 'bin', `${kind}.js`), bin) }
  return { bin, info: pj }
}
/** 설치 꼴 만들기 → {bin, info(설치 정보 파일)} */
export function put(home, kind, how, version, extra = {}) {
  const info = { version, ...extra }
  if (how.startsWith('npm')) { const prefix = how === 'npm' ? join(home, '.pes', 'runtime') : how === 'npm-user' ? join(home, 'npm-global') : join(home, 'AppData', 'Roaming', 'npm'); return { ...npmPut(prefix, how === 'npm-win', kind, info), prefix } }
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
  if (how === 'native') return codexPut({ root: join(home, '.codex', 'packages', 'standalone'), vis: REAL_WIN ? join(home, 'AppData', 'Local', 'Programs', 'OpenAI', 'Codex', 'bin') : join(home, '.local', 'bin', 'codex') }, version, info)
  const bin = join(home, '.local', 'bin', REAL_WIN ? `${kind}.exe` : kind), pj = join(home, `${kind}-other.json`); writeFileSync(pj, JSON.stringify(info)); return { bin: script(bin, kind, pj), info: pj }
}
/** 공식 설치기로 깐 꼴 — versions/<버전> 실행 파일 + ~/.local/bin/claude 링크 */
export function nativePut({ dir, link, state, self, node }, v, info) {
  mkdirSync(dir, { recursive: true })
  const f = join(dir, v)
  writeFileSync(join(state, `${v}.json`), JSON.stringify({ ...info, native: { dir, link, state, self, node } }))
  writeFileSync(f, `#!/bin/sh\n${UPD(self, 'claude', join(state, `${v}.json`))}exec "${node}" "${self}" claude "${join(state, `${v}.json`)}" "$@"\n`); chmodSync(f, 0o755)
  rmSync(link, { force: true }); symlinkSync(f, link)
}
/** Codex 공식 설치의 꼴 — releases/<버전>/bin/codex, current → 그 폴더, 보이는 자리(macOS: ~/.local/bin/codex, Windows: …\\Codex\\bin 폴더) → current 안 */
export function codexPut({ root, vis }, v, info) {
  const rel = join(root, 'releases', `${v}-x`), cur = join(root, 'current'), exe = REAL_WIN ? 'codex.exe' : 'codex', pj = join(rel, 'info.json')
  const link = (to, at) => { mkdirSync(dirname(at), { recursive: true }); try { unlinkSync(at) } catch {} symlinkSync(to, at, REAL_WIN ? 'junction' : undefined) }
  script(join(rel, 'bin', exe), 'codex', pj); writeFileSync(pj, JSON.stringify({ ...info, native: { root, vis } }))
  link(rel, cur); link(REAL_WIN ? join(cur, 'bin') : join(cur, 'bin', 'codex'), vis)
  return { bin: REAL_WIN ? join(vis, exe) : vis, info: pj }
}
