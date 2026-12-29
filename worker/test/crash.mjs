// 올리다가 갑자기 꺼지는 브리지 — cli.test.mjs 와 real.mjs 가 따로 띄운다. node crash.mjs <JSON>
//   {o: createCli 에 줄 것, e, at: 몇 번째 파일 바꾸기 직전에 꺼질지(0 이면 안 꺼진다)} — 끝까지 가면 파일을 바꾼 횟수를 적고 끝난다
import fs from 'node:fs'
import { syncBuiltinESMExports } from 'node:module'
const { o, e, at } = JSON.parse(process.argv[2])
let on = false, n = 0
const hook = (h, k, part) => { const real = h[k]; h[k] = (...a) => { if (on && ++n === at) { part?.(...a); process.kill(process.pid, 'SIGKILL'); for (;;); } return real.apply(h, a) } }
for (const k of ['renameSync', 'symlinkSync', 'unlinkSync', 'mkdirSync', 'rmSync']) hook(fs, k)
hook(fs, 'writeFileSync', (f) => { const d = fs.openSync(f, 'w'); fs.writeSync(d, '{"반쯤'); fs.closeSync(d) }) // 반쯤 쓰다 꺼짐
hook(fs.promises, 'cp', (_, b) => { fs.closeSync(fs.openSync(b, 'w')) }); hook(fs.promises, 'rm')
syncBuiltinESMExports()
const { options } = await import('./rig.mjs'), { createCli } = await import('../cli.mjs')
const c = createCli(options({ ...o, log: o.say ? (s) => console.error('  ' + s) : undefined }))
await c.info(); on = true
await c.upgrade(e); on = false
console.log(`끝 ${n}`)
