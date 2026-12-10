import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'

export default function McpSettings({ lang }) {
  const zh = lang === 'zh'
  const [port, setPort] = useState('8765')
  const [connection, setConnection] = useState(null)
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState('')
  useEffect(() => {
    invoke('mcp_status').then(setConnection).catch(e => setMessage(String(e)))
  }, [])
  async function toggle() {
    setBusy(true)
    setMessage('')
    try {
      if (connection) {
        await invoke('mcp_stop')
        setConnection(null)
      } else {
        setConnection(await invoke('mcp_start', { port: Number(port) }))
      }
    } catch (e) { setMessage(String(e)) } finally { setBusy(false) }
  }
  const valid = /^\d+$/.test(port) && Number(port) <= 65535 && Number(port) > 0
  return <section className="mcp-settings">
    <h2>{zh ? 'MCP 服务' : 'MCP server'}</h2>
    <p>{zh ? '持有令牌的本机 agent 可在每次查询时指定盘符或 .mfta 路径。实时扫描 NTFS 卷需要以管理员身份启动 Studio。' : 'Local agents with the token can select a drive or .mfta file for each query. Run Studio as administrator to scan a live NTFS volume.'}</p>
    <fieldset disabled={busy || !!connection}>
      <label>{zh ? '本机端口' : 'Local port'} <input type="number" min="1" max="65535" value={port} onChange={e => setPort(e.target.value)} /></label>
    </fieldset>
    <button className="act" onClick={toggle} disabled={busy || (!connection && !valid)}>{connection ? (zh ? '停止服务' : 'Stop server') : (zh ? '启动服务' : 'Start server')}</button>
    {connection && <><p>{zh ? '在 agent 中添加 Streamable HTTP 类型的 MCP 服务，填写以下地址和 Bearer 令牌。' : 'Add a Streamable HTTP MCP server in your agent using this URL and bearer token.'}</p>
      <label>URL <input readOnly value={connection.url} onFocus={e => e.target.select()} /></label>
      <label>Bearer token <input readOnly type="password" value={connection.token} onFocus={e => e.target.select()} /></label>
      <button className="mini" onClick={async () => { try { await navigator.clipboard.writeText(connection.token); setMessage(zh ? '令牌已复制' : 'Token copied') } catch (e) { setMessage(String(e)) } }}>{zh ? '复制令牌' : 'Copy token'}</button>
    </>}
    <p role="status">{message}</p>
  </section>
}
