import { useCallback, useEffect, useRef, useState } from 'react'
import * as api from './api.js'
import ActivityBar from './components/ActivityBar.jsx'
import McpSettings from './components/McpSettings.jsx'
import StatusBar from './components/StatusBar.jsx'
import ScanWorkbench from './components/ScanWorkbench.jsx'
import LibraryWorkbench from './components/LibraryWorkbench.jsx'
import { humanSize } from './shared.jsx'

// 应用壳：左侧 ActivityBar（工作区切换）+ 中央工作区 + 底部 StatusBar。
// 状态栏左侧显示所有活动操作的进度（轮询 scan_progress），完成后转为状态文本；
// 右侧显示当前装载数据集（infoTarget）的基本信息（盘符/记录数/卷信息）。

const I18N = {
  zh: {
    scanningInfo: '扫描中...',
    records: (n) => `有效记录 ${n.toLocaleString()}`,
    cluster: (s) => `簇 ${s}`,
    recSize: (s) => `MFT 记录 ${s}`,
    volSer: (s) => `卷序列号 0x${s.toString(16).toUpperCase()}`,
    scanDone: (d) =>
      `扫描完成：${d.drive} 盘共 ${d.count.toLocaleString()} 条有效记录。` +
      `簇大小 ${humanSize(d.bytes_per_cluster)}，MFT 记录大小 ${humanSize(d.record_size)}，` +
      `MFT 偏移 0x${d.mft_byte_offset.toString(16).toUpperCase()}` +
      (d.cancelled ? '（已取消，结果不完整）' : ''),
    captureDone: (d) =>
      `快照已入库：#${d.entry.index} · ${d.entry.record_count.toLocaleString()} 条记录 · ${fmtShort(d.entry.captured_at_ms)}`,
  },
  en: {
    scanningInfo: 'Scanning...',
    records: (n) => `${n.toLocaleString()} valid records`,
    cluster: (s) => `Cluster ${s}`,
    recSize: (s) => `MFT record ${s}`,
    volSer: (s) => `Volume serial 0x${s.toString(16).toUpperCase()}`,
    scanDone: (d) =>
      `Scan complete: ${d.count.toLocaleString()} valid records on drive ${d.drive}. ` +
      `Cluster ${humanSize(d.bytes_per_cluster)}, MFT record ${humanSize(d.record_size)}, ` +
      `MFT offset 0x${d.mft_byte_offset.toString(16).toUpperCase()}` +
      (d.cancelled ? ' (cancelled, results incomplete)' : ''),
    captureDone: (d) =>
      `Snapshot captured: #${d.entry.index} · ${d.entry.record_count.toLocaleString()} records · ${fmtShort(d.entry.captured_at_ms)}`,
  },
}

function fmtShort(ms) {
  if (!ms) return '-'
  const d = new Date(ms)
  const p = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`
}

export default function App() {
  const [lang, setLang] = useState(() => localStorage.getItem('mft-lang') || 'zh')
  const [theme, setTheme] = useState(() => localStorage.getItem('mft-theme') || 'dark')
  const [workspace, setWorkspace] = useState('scan') // 'scan' | 'lib'
  const [ops, setOps] = useState([]) // [{ id: 'ds-<datasetId>', label, progress }]
  const [status, setStatus] = useState({ text: '', isError: false })
  const [infoTarget, setInfoTarget] = useState(null) // 状态栏右侧展示的数据集
  const [infoText, setInfoText] = useState('')
  const [lastScanDone, setLastScanDone] = useState(null)
  const [lastScanError, setLastScanError] = useState(null)
  const [lastCaptureDone, setLastCaptureDone] = useState(null)
  const [lastCaptureError, setLastCaptureError] = useState(null)

  const t = I18N[lang] || I18N.zh
  const tRef = useRef(t)
  tRef.current = t
  const opsRef = useRef(ops)
  opsRef.current = ops

  useEffect(() => {
    localStorage.setItem('mft-lang', lang)
  }, [lang])
  useEffect(() => {
    document.documentElement.dataset.theme = theme
    localStorage.setItem('mft-theme', theme)
  }, [theme])

  const opText = useCallback((text, isError = false) => {
    setStatus({ text: String(text), isError: !!isError })
  }, [])

  // 注册一个带进度轮询的操作（按 dataset_id 跟踪）
  const opStart = useCallback((datasetId, label) => {
    const id = `ds-${datasetId}`
    setOps((os) => (os.some((o) => o.id === id) ? os : [...os, { id, label, progress: null }]))
  }, [])

  // 操作结束：移除进度条并落一条状态文本
  const opFinish = useCallback((datasetId, text, isError = false) => {
    const id = `ds-${datasetId}`
    setOps((os) => os.filter((o) => o.id !== id))
    if (text != null) setStatus({ text: String(text), isError })
  }, [])

  // ── 后端事件订阅 ──
  useEffect(() => {
    const un1 = api.onScanDone((d) => {
      setLastScanDone(d)
      opFinish(d.dataset_id, tRef.current.scanDone(d), d.cancelled)
    })
    const un2 = api.onScanError((e) => {
      setLastScanError(e)
      opFinish(e.dataset_id, String(e.error), true)
    })
    const un3 = api.onCaptureDone((d) => {
      setLastCaptureDone(d)
      opFinish(d.dataset_id, tRef.current.captureDone(d), false)
    })
    const un4 = api.onCaptureError((e) => {
      setLastCaptureError(e)
      opFinish(e.dataset_id, String(e.error), true)
    })
    return () => {
      un1.then((f) => f())
      un2.then((f) => f())
      un3.then((f) => f())
      un4.then((f) => f())
    }
  }, [opFinish])

  // ── 进度轮询：对每个活动操作查询 scan_progress ──
  useEffect(() => {
    const iv = setInterval(async () => {
      const cur = opsRef.current
      if (!cur.length) return
      for (const o of cur) {
        const dsId = Number(o.id.slice(3))
        if (!Number.isFinite(dsId)) continue
        try {
          const p = await api.scanProgress(dsId)
          setOps((os) => os.map((x) => (x.id === o.id ? { ...x, progress: p } : x)))
        } catch {
          /* 轮询期间的瞬时错误忽略（数据集可能刚结束） */
        }
      }
    }, 300)
    return () => clearInterval(iv)
  }, [])

  // ── 状态栏右侧：当前装载数据集基本信息（扫描完成事件到达后刷新）──
  useEffect(() => {
    if (infoTarget == null) {
      setInfoText('')
      return
    }
    let dead = false
    api
      .getDatasetInfo(Number(infoTarget))
      .then((d) => {
        if (dead) return
        const tt = tRef.current
        setInfoText(
          d.scanning
            ? `${d.drive}: · ${tt.scanningInfo}`
            : [
                `${d.drive}:`,
                tt.records(d.count),
                tt.cluster(humanSize(d.bytes_per_cluster)),
                tt.recSize(humanSize(d.record_size)),
                tt.volSer(d.volume_serial),
              ].join(' · ')
        )
      })
      .catch(() => {})
    return () => {
      dead = true
    }
  }, [infoTarget, lastScanDone, lastCaptureDone])

  // 空白区域右键：屏蔽 WebView 默认菜单（保留输入框的右键粘贴）
  const blankCtx = (e) => {
    const el = e.target
    if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) return
    e.preventDefault()
  }

  return (
    <div id="root-layout" onContextMenu={blankCtx}>
      <div className="app-body">
        <ActivityBar
          lang={lang}
          theme={theme}
          active={workspace}
          onWorkspace={setWorkspace}
          onToggleTheme={() => setTheme((th) => (th === 'dark' ? 'light' : 'dark'))}
          onToggleLang={() => setLang((l) => (l === 'zh' ? 'en' : 'zh'))}
        />
        <div className="workspace">
          <div className="ws-page" style={{ display: workspace === 'mcp' ? 'flex' : 'none' }}><McpSettings lang={lang} /></div>
          {/* 两个工作区常驻挂载，仅显隐切换：保留各自的标签页与滚动状态 */}
          <div className="ws-page" style={{ display: workspace === 'scan' ? 'flex' : 'none' }}>
            <ScanWorkbench
              lang={lang}
              onOpStart={opStart}
              opText={opText}
              setInfoTarget={setInfoTarget}
              lastScanDone={lastScanDone}
              lastScanError={lastScanError}
            />
          </div>
          <div className="ws-page" style={{ display: workspace === 'lib' ? 'flex' : 'none' }}>
            <LibraryWorkbench
              lang={lang}
              onOpStart={opStart}
              opText={opText}
              setInfoTarget={setInfoTarget}
              lastCaptureDone={lastCaptureDone}
              lastCaptureError={lastCaptureError}
            />
          </div>
        </div>
      </div>
      <StatusBar lang={lang} ops={ops} status={status} info={infoText} />
    </div>
  )
}
