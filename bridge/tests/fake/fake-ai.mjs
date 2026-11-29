#!/usr/bin/env node
// 가짜 AI CLI(시험용) — Claude Code · Codex · OpenCode 의 인자 · 출력 꼴을 흉내 낸다. 모델은 부르지 않는다.
// FAKE_ENGINE: claude-code · codex · opencode, FAKE_AI_OLD=1 이면 옛 판인 척, FAKE_AI_LOG: 받은 인자 · 결과를 적을 파일, FAKE_PAGE_URL: 열 원문 주소
import { readFileSync, appendFileSync } from 'node:fs'
const argv = process.argv.slice(2)
const env = process.env
const engine = env.FAKE_ENGINE || 'claude-code'
const old = env.FAKE_AI_OLD === '1'
const note = (o) => { if (env.FAKE_AI_LOG) appendFileSync(env.FAKE_AI_LOG, JSON.stringify(o) + '\n') }

if (argv[0] === '--version') {
  const v = { 'claude-code': old ? '2.1.200 (Claude Code)' : '2.1.332 (Claude Code)', codex: old ? 'codex-cli 0.150.0' : 'codex-cli 0.172.0', opencode: old ? '1.9.0' : '2.4.2' }[engine]
  console.log(v); process.exit(0)
}
if (argv.includes('--help')) {
  const h = { 'claude-code': '--restricted --tools --settings --strict-mcp-config --permission-prompts --mcp-config', codex: '--ignore-user-config --json --permission-profile', opencode: '--standalone --format' }[engine]
  console.log(h); process.exit(0)
}

// 모델 목록 읽기(브리지 models.rs) — FAKE_ENGINE 과 상관없이 인자 꼴로 안다. 모델은 부르지 않는다. FAKE_AI_LOG 에는 적지 않는다(라운드 시험의 run 수를 흐리지 않게)
//   Claude Code: -p --setting-sources '' --input-format stream-json … 에 control_request(initialize) → control_response 의 models · account
//   Codex: debug models(JSON) · login status, OpenCode: models(한 줄에 하나) · auth list
const has = (a) => argv.includes(a)
if (argv[0] === 'debug' && argv[1] === 'models') {
  console.log(JSON.stringify({ models: [
    { slug: 'gpt-b', display_name: 'B', description: 'b 모델', visibility: 'list', priority: 2, supported_reasoning_levels: [{ effort: 'low' }, 'high', 'BAD!'], default_reasoning_level: 'high' },
    { slug: 'gpt-a', display_name: 'A', description: 'a 모델', visibility: 'list', priority: 1 },
    { slug: 'hidden-one', display_name: 'H', visibility: 'hide', priority: 0 },
  ] }))
  process.exit(0)
}
if (argv[0] === 'login' && argv[1] === 'status') { console.error(env.FAKE_CODEX_LOGIN || 'Logged in using ChatGPT'); process.exit(0) }
if (argv[0] === 'models' && argv.length === 1) { console.log('opencode/kimi-k3\n  anthropic/opus  \nbad line!\n'); process.exit(0) }
if (argv[0] === 'auth' && argv[1] === 'list') { console.log('1 credentials\n  anthropic oauth'); process.exit(0) }
if (has('-p') && has('--setting-sources') && has('--input-format')) {
  let buf = ''
  process.stdin.setEncoding('utf8')
  process.stdin.on('data', (d) => {
    buf += d
    for (let i; (i = buf.indexOf('\n')) >= 0;) {
      const l = buf.slice(0, i); buf = buf.slice(i + 1)
      let m; try { m = JSON.parse(l) } catch { continue }
      if (m?.type !== 'control_request' || m?.request?.subtype !== 'initialize') continue
      process.stdout.write(JSON.stringify({ type: 'system', subtype: 'init' }) + '\n')
      process.stdout.write(JSON.stringify({ type: 'control_response', response: { subtype: 'success', request_id: m.request_id, response: {
        models: [
          { value: 'default', displayName: 'Default', description: '추천' },
          { value: 'opus', displayName: 'Opus', description: '가장 깊게', supportedEffortLevels: ['low', 'high', 'BAD!'] },
          { value: 'bad id!', displayName: '나쁜 이름' },
        ],
        ...(env.FAKE_CLAUDE_NO_ACCOUNT === '1' ? {} : { account: { email: 'me@example.com' } }),
      } } }) + '\n')
    }
  })
  // 브리지가 표준 입력을 닫거나 끝낼 때까지 기다린다(진짜 Claude Code 처럼)
  process.stdin.on('end', () => process.exit(0))
  await new Promise(() => {}) // 아래(라운드 · 채팅)로 가지 않는다 — 표준 입력이 닫히면 위에서 끝난다
}
const prompt = readFileSync(0, 'utf8')
const val = (flag) => { const i = argv.indexOf(flag); return i >= 0 ? argv[i + 1] : undefined }
const cs = argv.flatMap((a, i) => (a === '-c' ? [argv[i + 1]] : []))
const cval = (k) => { const x = cs.find((c) => c.startsWith(k + '=')); return x ? JSON.parse(x.slice(k.length + 1)) : undefined }
let pes, token, local, ltoken, ocfg = null
const envsub = (s) => String(s ?? '').replace(/\{env:([A-Z_]+)\}/g, (_, k) => env[k] ?? '')
if (engine === 'claude-code') {
  const cfg = JSON.parse(readFileSync(val('--mcp-config'), 'utf8')).mcpServers
  pes = cfg.pes.url; token = cfg.pes.headers.Authorization.replace(/^Bearer /, ''); local = cfg.pes_local?.url; ltoken = cfg.pes_local?.headers.Authorization.replace(/^Bearer /, '')
} else if (engine === 'codex') {
  pes = cval('mcp_servers.pes.url'); token = env.PES_MCP_TOKEN; local = cval('mcp_servers.pes_local.url'); ltoken = env[cval('mcp_servers.pes_local.bearer_token_env_var')]
} else {
  ocfg = JSON.parse(readFileSync(env.OPENCODE_CONFIG, 'utf8'))
  pes = ocfg.mcp.pes.url; token = env.PES_MCP_TOKEN; local = ocfg.mcp.pes_local?.url; ltoken = local ? envsub(ocfg.mcp.pes_local.headers.Authorization).replace(/^Bearer /, '') : undefined
}
// 일 갈래 — 프롬프트로 안다(채팅 답 · 다듬기 · 라운드)
const kind = prompt.includes('지금은 채팅 답') ? 'chat' : prompt.includes('다듬기만 한다') ? 'polish' : 'round'
note({ step: 'run', kind, engine, argv, cwd: process.cwd(), prompt_has_pes_local: prompt.includes('pes_local'), opencode_config: ocfg,
  local_url: local, local_token_on_cmdline: argv.some((a) => ltoken && a.includes(ltoken)),
  env: { OPENCODE_DISABLE_PROJECT_CONFIG: env.OPENCODE_DISABLE_PROJECT_CONFIG ?? null, OPENCODE_DISABLE_CLAUDE_CODE: env.OPENCODE_DISABLE_CLAUDE_CODE ?? null, LAW_OC: env.LAW_OC ?? null, KOSIS_API_KEY: env.KOSIS_API_KEY ?? null, PES_RELAY_URL: env.PES_RELAY_URL ?? null, PES_RELAY_TOKEN: env.PES_RELAY_TOKEN ?? null, PES_MCP_TOKEN: !!env.PES_MCP_TOKEN } })

const out = (o) => process.stdout.write(JSON.stringify(o) + '\n')
const toolEvent = (name, command) => {
  if (engine === 'claude-code') out({ type: 'assistant', message: { content: [{ type: 'tool_use', name, input: command ? { command } : {} }] } })
  else if (engine === 'codex') out(command ? { type: 'item.started', item: { type: 'command_execution', command: `/bin/zsh -lc '${command}'` } } : { type: 'item.started', item: { type: 'mcp_tool_call', server: name.split('__')[1], tool: name.split('__')[2] } })
  else out({ type: 'tool_use', part: { tool: command ? 'bash' : name.replace(/^mcp__/, '').replace('__', '_'), state: { status: 'completed', input: command ? { command } : {} } } })
}
let id = 1
async function rpc(url, method, params, auth) {
  const r = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json', accept: 'application/json, text/event-stream', ...(auth ? { authorization: `Bearer ${auth}` } : {}) }, body: JSON.stringify({ jsonrpc: '2.0', id: id++, method, params }) })
  const j = await r.json()
  if (j.error) throw new Error(j.error.message)
  return j.result
}
const call = async (url, name, args, auth) => {
  toolEvent(`mcp__${url === local ? 'pes_local' : 'pes'}__${name}`)
  const r = await rpc(url, 'tools/call', { name, arguments: args }, auth ?? (url === local ? ltoken : undefined))
  const text = r.content?.[0]?.text ?? ''
  return { isError: !!r.isError, text, data: r.structuredContent ?? (() => { try { return JSON.parse(text) } catch { return null } })() }
}

const finish = (text) => {
  if (engine === 'claude-code') out({ type: 'result', subtype: 'success', result: text })
  else if (engine === 'codex') out({ type: 'item.completed', item: { type: 'agent_message', text } })
  else out({ type: 'text', part: { text } })
}
try {
  out(engine === 'claude-code' ? { type: 'system', subtype: 'init' } : engine === 'codex' ? { type: 'turn.started' } : { type: 'step_start' })
  await rpc(pes, 'initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'fake-ai' } }, token)
  if (kind !== 'round') {
    // 채팅 · 다듬기: PES 도구만 — pes_local 이 없어야 한다
    const work = (await call(pes, 'pending_work', {}, token)).data
    const done = []
    if (kind === 'chat') for (const c of work.chats) { await call(pes, 'get_project', { slug: c.slug }, token); await call(pes, 'answer_chat', { slug: c.slug, id: c.id, text: '조사 1라운드를 하고 있어요.' }, token); done.push(c.id) }
    else for (const p of work.polish) { const g = (await call(pes, 'get_polish', { slug: p.slug, max: 6 }, token)).data; for (const x of g.pieces) { await call(pes, 'submit_polish', { slug: p.slug, id: x.id, text: x.text.replace('이다', '입니다') }, token); done.push(x.id) } }
    note({ step: kind, done, has_local: !!local, only: prompt.includes('맡은 프로젝트') })
    finish(kind === 'chat' ? '채팅에 답했어요' : '다듬었어요')
    // process.exit 를 부르지 않고 이벤트 루프가 비어 끝나게 한다 — Windows 의 Node 는 fetch 연결을 닫는 중에
    // process.exit 하면 「Assertion failed: !(handle->flags & UV_HANDLE_CLOSING), src\win\async.c」로 죽는다(win-d-0001 진단)
  } else {
    await round()
  }
} catch (e) {
  note({ step: 'error', error: String(e?.stack ?? e) })
  if (engine === 'claude-code') out({ type: 'result', subtype: 'error', is_error: true, result: String(e) })
  process.exitCode = 1
}

async function round() {
  const work = (await call(pes, 'pending_work', {}, token)).data
  const it = work.new[0]
  const { slug, stage } = it
  await call(pes, 'start_round', { slug, stage }, token)
  const noauth = await fetch(local, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ jsonrpc: '2.0', id: 0, method: 'tools/list' }) }).then((r) => r.status)
  await rpc(local, 'initialize', { protocolVersion: '2025-06-18', capabilities: {} }, ltoken)
  const tools = (await rpc(local, 'tools/list', {}, ltoken)).tools.map((t) => t.name)
  const badcli = await call(local, 'kosis', { slug, stage, args: ['update'] })
  const badflag = await call(local, 'kosis', { slug, stage, args: ['data', '101', 'DT', '-o', '/tmp/x.csv'] })
  const kosis = await call(local, 'kosis', { slug, stage, args: ['data', '--tbl', 'DT_TEST'] })
  let fetched = await call(local, 'fetch_url', { slug, stage, url: env.FAKE_PAGE_URL })
  let pageText = fetched.data?.text ?? '', pages = 1
  while (!fetched.isError && fetched.data?.next_from != null) {
    fetched = await call(local, 'read_more', { evidence_id: fetched.data.evidence_id, from: fetched.data.next_from })
    pageText += fetched.data?.text ?? ''; pages++
  }
  const pdf = await call(local, 'fetch_url', { slug, stage, url: env.FAKE_PAGE_URL.replace('page.html', 'att.pdf') })
  const doc = pdf.isError ? pdf : await call(local, 'kordoc', { slug, stage, file: pdf.data.file })
  const ego = await call(local, 'ego_browser', { slug, stage, url: env.FAKE_PAGE_URL.replace('page.html', 'app') })
  const foreign = await call(local, 'kosis', { slug: 'someone-else', stage, args: ['data'] })
  // 감지 시험: 허용 밖 셸 명령(curl)과 허용한 보조 명령(jq)을 쓴 척한다(실제로 돌리지는 않는다)
  toolEvent('Bash', 'curl -s https://example.com')
  toolEvent('Bash', 'jq . a.json')
  const ids = [kosis, fetched].filter((r) => !r.isError).map((r) => r.data.evidence_id)
  const kid = kosis.isError ? null : kosis.data.evidence_id
  const fid = fetched.isError ? null : fetched.data.evidence_id
  const details = `인구는 51,751,065명이다${kid ? `[^${kid}]` : '[^unverified]'}. 기관 원문을 확인했다${fid ? `[^${fid}]` : '[^unverified]'}.`
  await call(pes, 'merge_items', { slug, stage, items: [{ kind: 'finding', title: '인구 현황', details, sources: [] }] }, token)
  await call(pes, 'submit_round', { slug, stage, summary: '시험 라운드', review: { summary: '끝', questions: [] } }, token)
  note({ step: 'results', tools, kosis, fetch_pages: pages, fetch_chars: pageText.length, fetch_tail: pageText.slice(-200), fetch_error: fetched.isError ? fetched.text : null, foreign, pdf, doc, ego, ids, noauth, badcli, badflag })
  if (engine === 'claude-code') out({ type: 'result', subtype: 'success', result: '시험 라운드를 마쳤어요' })
  else if (engine === 'codex') out({ type: 'item.completed', item: { type: 'agent_message', text: '시험 라운드를 마쳤어요' } })
  else out({ type: 'text', part: { text: '시험 라운드를 마쳤어요' } })
}
