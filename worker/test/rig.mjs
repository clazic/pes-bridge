// createCli 에 줄 것을 만든다 — cli.test.mjs 와 crash.mjs 가 함께 쓴다. 이 컴퓨터의 관리 설정은 보지 않는다. net: 주소마다 줄 답(real.mjs 는 'real' — 진짜 주소)
import { existsSync } from 'node:fs'
import { join } from 'node:path'
import { cmdLine, codexIn, REAL_WIN } from './kit.mjs'
import { winSpawn } from './win-sim.mjs'
export const options = ({ home, e, bin, npm, win, off = false, net = {}, log = () => {}, asked = [], ...more }) => ({
  file: join(home, 'cli.json'), home, off, win, spawn: win && !REAL_WIN ? winSpawn : undefined, log, cmdLine, codexIn, npm: () => npm,
  sys: { claude: join(home, 'sys', 'claude'), codex: join(home, 'sys', 'codex'), prefs: [join(home, 'sys', 'prefs')] },
  bin: (x) => (x === e && existsSync(bin) ? bin : null),
  fetch: net === 'real' ? undefined : async (u) => { asked.push(String(u)); const v = net[u]; if (v == null) throw new TypeError('fetch failed'); return new Response(typeof v === 'string' ? v : JSON.stringify(v)) }, ...more,
})
