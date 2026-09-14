import { useEffect, useState } from 'react'
import * as api from '../api.js'
import TreeFilesPane from './TreeFilesPane.jsx'
import { ScanConfigOverlay } from './overlays.jsx'

const I18N = {
  zh: {
    newScan: '+ 新建扫描',
    emptyTitle: 'MFT 扫描',
    emptyDesc: '还没有任何扫描结果。点击下方按钮新建一个扫描。',
    emptyBtn: '新建扫描',
    scanningTab: (d) => `${d}: ⏳`,
    scanningHint: (d) => `正在扫描 ${d}: 盘 MFT ...（进度见底部状态栏）`,
  },
  en: {
    newScan: '+ New Scan',
    emptyTitle: 'MFT Scan',
    emptyDesc: 'No scan results yet. Click the button below to start one.',
    emptyBtn: 'New Scan',
    scanningTab: (d) => `${d}: ⏳`,
    scanningHint: (d) => `Scanning MFT of ${d}: ... (see progress in the status bar)`,
  },
}

/// MFT 扫描工作区：多标签页（每标签 = 一个盘符扫描结果，可并行），末尾 + 新建扫描。
/// props:
///   onOpStart(datasetId, label)   通知 App 开始了一个耗时操作（状态栏进度）
///   opText(text, isError)         通知 App 写一条状态栏文本
///   setInfoTarget(datasetId)      通知 App 状态栏右侧显示哪个数据集
///   lastScanDone / lastScanError  App 广播的扫描事件（按 dataset_id 匹配）
export default function ScanWorkbench({ lang, onOpStart, opText, setInfoTarget, lastScanDone, lastScanError }) {
  const t = I18N[lang] || I18N.zh
  // tab: { datasetId, drive, ready, error }
  const [tabs, setTabs] = useState([])
  const [activeId, setActiveId] = useState(null)
  const [cfgOpen, setCfgOpen] = useState(false)

  // 扫描完成：激活对应 tab 并标记 ready
  useEffect(() => {
    if (!lastScanDone) return
    const id = lastScanDone.dataset_id
    setTabs((ts) => ts.map((tb) => (tb.datasetId === id ? { ...tb, ready: true, error: null } : tb)))
  }, [lastScanDone])

  useEffect(() => {
    if (!lastScanError) return
    const id = lastScanError.dataset_id
    setTabs((ts) => ts.map((tb) => (tb.datasetId === id ? { ...tb, error: lastScanError.error } : tb)))
  }, [lastScanError])

  const startScan = async (drive, limitGb) => {
    setCfgOpen(false)
    try {
      const r = await api.startScan(drive, limitGb)
      setTabs((ts) => [...ts, { datasetId: r.dataset_id, drive: r.drive, ready: false, error: null }])
      setActiveId(r.dataset_id)
      setInfoTarget(r.dataset_id)
      onOpStart(r.dataset_id, `${drive}:`)
    } catch (e) {
      opText(String(e), true)
    }
  }

  return (
    <div className="workbench">
      {tabs.length > 0 && (
        <div className="wtabbar">
          {tabs.map((tb) => (
            <button
              key={tb.datasetId}
              className={tb.datasetId === activeId ? 'wtab on' : 'wtab'}
              onClick={() => {
                setActiveId(tb.datasetId)
                setInfoTarget(tb.datasetId)
              }}
            >
              {tb.ready ? `${tb.drive}:` : t.scanningTab(tb.drive)}
            </button>
          ))}
          <button className="wtab wtab-plus" onClick={() => setCfgOpen(true)} title={t.newScan}>
            {t.newScan}
          </button>
        </div>
      )}
      {tabs.length === 0 ? (
        <div className="wb-empty">
          <h2>{t.emptyTitle}</h2>
          <p>{t.emptyDesc}</p>
          <button className="act big" onClick={() => setCfgOpen(true)}>
            {t.emptyBtn}
          </button>
        </div>
      ) : (
        <div className="wb-body">
          {tabs.map((tb) => (
            <div
              key={tb.datasetId}
              className="wb-tabcontent"
              style={{ display: tb.datasetId === activeId ? 'flex' : 'none' }}
            >
              {tb.error ? (
                <div className="status error" style={{ padding: 20 }}>
                  {tb.error}
                </div>
              ) : tb.ready ? (
                <TreeFilesPane
                  datasetId={tb.datasetId}
                  lang={lang}
                  onStatus={opText}
                />
              ) : (
                <div className="status" style={{ padding: 20 }}>
                  {t.scanningHint(tb.drive)}
                </div>
              )}
            </div>
          ))}
        </div>
      )}
      {cfgOpen && (
        <ScanConfigOverlay lang={lang} onConfirm={startScan} onClose={() => setCfgOpen(false)} />
      )}
    </div>
  )
}
