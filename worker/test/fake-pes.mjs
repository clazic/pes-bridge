// 시험용 가짜 PES 서버(127.0.0.1) — 브리지가 부르는 길만: /mcp/me · /mcp/computer · /mcp/live(웹소켓) · /mcp/models · /mcp/beat · /mcp(도구)
import { createServer } from 'node:http'
import { createHash } from 'node:crypto'

/** opts.work(): pending_work 의 답 · opts.tools: {이름: {description, inputSchema, run(args)}} */
export async function fakePes(opts = {}) {
  const s = { models: [], beats: [], calls: [], socks: new Set() }
  const srv = createServer(async (req, res) => {
    let raw = ''; for await (const d of req) raw += d
    const b = (() => { try { return JSON.parse(raw) } catch { return null } })()
    const json = (v, st = 200) => { res.writeHead(st, { 'content-type': 'application/json' }); res.end(JSON.stringify(v)) }
    const p = new URL(req.url, 'http://x').pathname
    if (p === '/mcp/me') return json({ id: 1, email: 'test@example.com', engine: opts.engine ?? 'claude-code' })
    if (p === '/mcp/computer') return json({ allowed: true, machine: 'm' })
    if (p === '/mcp/models') { s.models.push(b); return json({ ok: true }) }
    if (p === '/mcp/beat') { s.beats.push(b); return json({ ok: true }) }
    if (p !== '/mcp') return json({ error: 'not found' }, 404)
    if (req.method !== 'POST') { res.writeHead(405); return res.end() }
    if (b?.id == null) { res.writeHead(202); return res.end() }
    const ok = (result) => json({ jsonrpc: '2.0', id: b.id, result })
    if (b.method === 'initialize') return ok({ protocolVersion: b.params?.protocolVersion ?? '2025-06-18', capabilities: { tools: {} }, serverInfo: { name: 'pes', version: '1' } })
    const tools = { pending_work: { description: '할 일 목록', inputSchema: { type: 'object', properties: {} }, run: () => opts.work?.() ?? {} }, ...opts.tools }
    if (b.method === 'tools/list') return ok({ tools: Object.entries(tools).map(([name, t]) => ({ name, description: t.description, inputSchema: t.inputSchema })) })
    if (b.method === 'tools/call') {
      const { name, arguments: a } = b.params
      s.calls.push({ name, args: a, agent: req.headers['user-agent'] })
      const out = tools[name] ? tools[name].run(a ?? {}) : { error: '없는 도구' }
      return ok({ content: [{ type: 'text', text: JSON.stringify(out) }], structuredContent: out })
    }
    return json({ jsonrpc: '2.0', id: b.id, error: { code: -32601, message: 'no' } })
  })
  srv.on('upgrade', (req, sock) => {
    const k = createHash('sha1').update(req.headers['sec-websocket-key'] + '258EAFA5-E914-47DA-95CA-C5AB0DC85B11').digest('base64')
    sock.write(`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${k}\r\n\r\n`)
    s.socks.add(sock); sock.on('close', () => s.socks.delete(sock)); sock.on('error', () => {})
  })
  await new Promise((r) => srv.listen(0, '127.0.0.1', r))
  s.base = `http://127.0.0.1:${srv.address().port}`
  /** 브리지에 알림을 보낸다 */
  s.notify = (stage) => { const t = Buffer.from(JSON.stringify({ kind: 'work', stage })); for (const k of s.socks) k.write(Buffer.concat([Buffer.from([0x81, t.length]), t])) }
  s.close = () => { for (const k of s.socks) k.destroy(); srv.closeAllConnections?.(); srv.close() }
  return s
}
