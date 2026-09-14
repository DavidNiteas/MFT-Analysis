import { useEffect, useState } from 'react'
import * as api from '../api.js'
import { humanSize, fmtTime, csvCell } from '../shared.jsx'

// ── 覆盖页：扫描参数 / 新建快照库 / 演化对比 / 时间线分析 ──

const I18N = {
  zh: {
    // 扫描参数
    scanTitle: '新建扫描',
    driveLabel: '盘符: ',
    limitLabel: 'MFT 读取上限（安全上限）: ',
    gb: 'GB',
    confirmScan: '确认扫描',
    cancel: '取消',
    // 新建快照库
    libTitle: '新建快照库（.mfta）',
    pathLabel: '保存位置: ',
    pickBtn: '选择...',
    noteLabel: '备注（可选）',
    confirmCreate: '确认并首次扫描',
    needPath: '请先选择保存位置。',
    creating: '正在创建并首次扫描...',
    // 演化对比
    diffTitle: '演化对比',
    added: '新增',
    deleted: '删除',
    moved: '移动/重命名',
    recreated: '重建（原位新建）',
    resized: '大小变化',
    dirDeltaTitle: '目录占用变化（按 |增量| 排序）',
    colPath: '路径',
    colOld: '旧占用',
    colNew: '新占用',
    colDelta: '增量',
    oldPath: '原路径',
    truncatedWarn: '⚠ 结果条目过多，仅显示前一部分；完整数据请导出 CSV。',
    exportCsv: '导出 CSV',
    csvExported: (p) => `已导出 CSV：${p}`,
    computing: '计算中...',
    diffSummary: (a, b) => `${fmtTime(a)}  →  ${fmtTime(b)}`,
    // 时间线
    timelineTitle: '目录占用时间线',
    dirPathLabel: '目录路径：',
    useCurrent: '用当前选中',
    runTimeline: '绘制',
    timelineOf: (p) => `子树占用 — ${p}`,
    dirGoneNote: '某时点为 0 表示该目录当时不存在（被删除或尚未创建）。',
  },
  en: {
    scanTitle: 'New Scan',
    driveLabel: 'Drive: ',
    limitLabel: 'MFT read limit (safety cap): ',
    gb: 'GB',
    confirmScan: 'Start Scan',
    cancel: 'Cancel',
    libTitle: 'New Snapshot Library (.mfta)',
    pathLabel: 'Save to: ',
    pickBtn: 'Browse...',
    noteLabel: 'Note (optional)',
    confirmCreate: 'Create & First Scan',
    needPath: 'Choose a save location first.',
    creating: 'Creating and scanning for the first time...',
    diffTitle: 'Evolution Diff',
    added: 'Added',
    deleted: 'Deleted',
    moved: 'Moved/Renamed',
    recreated: 'Recreated (rebuilt in place)',
    resized: 'Resized',
    dirDeltaTitle: 'Directory size changes (sorted by |delta|)',
    colPath: 'Path',
    colOld: 'Old Size',
    colNew: 'New Size',
    colDelta: 'Delta',
    oldPath: 'Old Path',
    truncatedWarn: '⚠ Too many entries; only the first part is shown. Export CSV for full data.',
    exportCsv: 'Export CSV',
    csvExported: (p) => `CSV exported: ${p}`,
    computing: 'Computing...',
    diffSummary: (a, b) => `${fmtTime(a)}  →  ${fmtTime(b)}`,
    timelineTitle: 'Directory Size Timeline',
    dirPathLabel: 'Directory path:',
    useCurrent: 'Use selected',
    runTimeline: 'Draw',
    timelineOf: (p) => `Subtree size — ${p}`,
    dirGoneNote: 'A zero point means the directory did not exist at that time.',
  },
}

const MAX_ROWS = 500

function Delta({ v }) {
  const cls = v > 0 ? 'delta-pos' : v < 0 ? 'delta-neg' : 'delta-zero'
  const sign = v > 0 ? '+' : ''
  return <span className={cls}>{sign}{humanSize(Math.abs(v))}</span>
}

// 覆盖页骨架：遮罩 + 模态框 + 标题行
function OverlayShell({ title, wide, children, onClose }) {
  useEffect(() => {
    const onKey = (e) => {
      if (e.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])
  return (
    <div className="pie-overlay" onClick={onClose}>
      <div
        className={wide ? 'pie-modal snap-modal overlay-wide' : 'pie-modal snap-modal'}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="pie-head">
          <span>{title}</span>
          <button className="mini" onClick={onClose}>
            ✕
          </button>
        </div>
        {children}
      </div>
    </div>
  )
}

/// 扫描参数覆盖页：盘符 + 读取上限
export function ScanConfigOverlay({ lang, onConfirm, onClose }) {
  const t = I18N[lang] || I18N.zh
  const [drives, setDrives] = useState([])
  const [drive, setDrive] = useState('C')
  const [limitGb, setLimitGb] = useState(8)

  useEffect(() => {
    api
      .listDrives()
      .then((list) => {
        setDrives(list)
        setDrive((d) => (list.includes(d) ? d : list[0] || 'C'))
      })
      .catch(() => {})
  }, [])

  return (
    <OverlayShell title={t.scanTitle} onClose={onClose}>
      <div className="overlay-body">
        <div className="snap-librow">
          <label>
            {t.driveLabel}{' '}
            <select value={drive} onChange={(e) => setDrive(e.target.value)} style={{ width: 64 }}>
              {drives.map((d) => (
                <option key={d} value={d}>
                  {d}:
                </option>
              ))}
            </select>
          </label>
          <label>
            {t.limitLabel}{' '}
            <input
              type="number"
              min={0.5}
              max={64}
              step={0.5}
              value={limitGb}
              style={{ width: 72 }}
              onChange={(e) => setLimitGb(Number(e.target.value) || 2)}
            />{' '}
            {t.gb}
          </label>
        </div>
        <div className="overlay-actions">
          <button className="act" onClick={() => onConfirm(drive, limitGb)}>
            {t.confirmScan}
          </button>
          <button className="mini" onClick={onClose}>
            {t.cancel}
          </button>
        </div>
      </div>
    </OverlayShell>
  )
}

/// 新建快照库覆盖页：盘符 + 上限 + 保存位置 + 备注
export function NewLibraryOverlay({ lang, onConfirm, onClose }) {
  const t = I18N[lang] || I18N.zh
  const [drives, setDrives] = useState([])
  const [drive, setDrive] = useState('C')
  const [limitGb, setLimitGb] = useState(8)
  const [path, setPath] = useState('')
  const [note, setNote] = useState('')

  useEffect(() => {
    api.listDrives().then((list) => {
      setDrives(list)
      setDrive((d) => (list.includes(d) ? d : list[0] || 'C'))
    }).catch(() => {})
    api.snapshotDefaultPath().then((p) => setPath((cur) => cur || p)).catch(() => {})
  }, [])

  const pickPath = async () => {
    const p = await api.pickSavePath('snapshots.mfta')
    if (p) setPath(p)
  }

  return (
    <OverlayShell title={t.libTitle} onClose={onClose}>
      <div className="overlay-body">
        <div className="snap-librow">
          <label>
            {t.driveLabel}{' '}
            <select value={drive} onChange={(e) => setDrive(e.target.value)} style={{ width: 64 }}>
              {drives.map((d) => (
                <option key={d} value={d}>
                  {d}:
                </option>
              ))}
            </select>
          </label>
          <label>
            {t.limitLabel}{' '}
            <input
              type="number"
              min={0.5}
              max={64}
              step={0.5}
              value={limitGb}
              style={{ width: 72 }}
              onChange={(e) => setLimitGb(Number(e.target.value) || 2)}
            />{' '}
            {t.gb}
          </label>
        </div>
        <div className="snap-librow">
          <label>
            {t.pathLabel}{' '}
            <input
              type="text"
              value={path}
              style={{ width: 340 }}
              onChange={(e) => setPath(e.target.value)}
            />
          </label>
          <button className="mini" onClick={pickPath}>
            {t.pickBtn}
          </button>
        </div>
        <div className="snap-librow">
          <input
            type="text"
            placeholder={t.noteLabel}
            value={note}
            style={{ width: 240 }}
            onChange={(e) => setNote(e.target.value)}
          />
        </div>
        <div className="overlay-actions">
          <button className="act" onClick={() => onConfirm(drive, limitGb, path, note)} disabled={!path}>
            {t.confirmCreate}
          </button>
          <button className="mini" onClick={onClose}>
            {t.cancel}
          </button>
        </div>
      </div>
    </OverlayShell>
  )
}

function ChangeTable({ title, changes, t }) {
  if (!changes?.length) return null
  return (
    <div className="snap-section">
      <div className="snap-section-title">
        {title} <span className="snap-count">({changes.length.toLocaleString()})</span>
      </div>
      <table className="snap-table">
        <tbody>
          {changes.slice(0, MAX_ROWS).map((c, i) => (
            <tr key={i}>
              <td className="num">{humanSize(c.old_size)}</td>
              <td className="num">{humanSize(c.new_size)}</td>
              <td className="num"><Delta v={c.delta} /></td>
              <td className="path">
                {c.is_dir ? '[D] ' : '[F] '}
                {c.path}
                {c.old_path && <span className="snap-oldpath">  ← {t.oldPath}: {c.old_path}</span>}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {changes.length > MAX_ROWS && <div className="warn">{t.truncatedWarn}</div>}
    </div>
  )
}

export function TimelineChart({ points, title, t }) {
  const W = 640
  const H = 240
  const padL = 70
  const padR = 20
  const padT = 16
  const padB = 44
  const max = Math.max(...points.map((p) => p.size), 1)
  const n = points.length
  const x = (i) => (n <= 1 ? padL : padL + (i / (n - 1)) * (W - padL - padR))
  const y = (s) => padT + (1 - s / max) * (H - padT - padB)
  const line = points.map((p, i) => `${x(i)},${y(p.size)}`).join(' ')
  const fmtShort = (ms) => {
    const d = new Date(ms)
    const p = (v) => String(v).padStart(2, '0')
    return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`
  }
  return (
    <div>
      <div className="snap-section-title">{title}</div>
      <svg width={W} height={H} className="timeline-svg">
        {[0, 0.25, 0.5, 0.75, 1].map((f, i) => (
          <g key={i}>
            <line x1={padL} x2={W - padR} y1={y(max * f)} y2={y(max * f)} stroke="var(--border)" strokeWidth="1" />
            <text x={padL - 6} y={y(max * f) + 4} textAnchor="end" fontSize="10" fill="var(--muted)">
              {humanSize(max * f)}
            </text>
          </g>
        ))}
        <polyline points={line} fill="none" stroke="#4e7ec2" strokeWidth="2" />
        {points.map((p, i) => (
          <circle key={i} cx={x(i)} cy={y(p.size)} r="3.5" fill={p.exists ? '#4e7ec2' : '#d16969'}>
            <title>{`${fmtTime(p.captured_at_ms)}: ${humanSize(p.size)}`}</title>
          </circle>
        ))}
        {points.map((p, i) => (
          <text
            key={i}
            x={x(i)}
            y={H - padB + 16}
            textAnchor="end"
            fontSize="10"
            fill="var(--muted)"
            transform={`rotate(-32 ${x(i)} ${H - padB + 16})`}
          >
            {fmtShort(p.captured_at_ms)}
          </text>
        ))}
      </svg>
      <div className="status">{t.dirGoneNote}</div>
    </div>
  )
}

/// 演化对比覆盖页：打开即对 indexA → indexB 执行对比
export function DiffOverlay({ lang, path, indexA, indexB, onClose, onStatus }) {
  const t = I18N[lang] || I18N.zh
  const [report, setReport] = useState(null)
  const [deltas, setDeltas] = useState(null)
  const [busy, setBusy] = useState(true)
  const [err, setErr] = useState('')

  useEffect(() => {
    let dead = false
    setBusy(true)
    setErr('')
    Promise.all([
      api.diffSnapshots(path, indexA, indexB),
      api.dirDeltas(path, indexA, indexB).catch(() => null),
    ])
      .then(([rep, dl]) => {
        if (dead) return
        setReport(rep)
        setDeltas(dl)
      })
      .catch((e) => !dead && setErr(String(e)))
      .finally(() => !dead && setBusy(false))
    return () => {
      dead = true
    }
  }, [path, indexA, indexB])

  const exportDiffCsv = async () => {
    if (!report) return
    const rows = [['kind', 'path', 'old_path', 'is_dir', 'old_size_bytes', 'new_size_bytes', 'delta_bytes']]
    const emit = (kind, list) =>
      list.forEach((c) =>
        rows.push([kind, c.path, c.old_path || '', c.is_dir ? 'D' : 'F', c.old_size, c.new_size, c.delta])
      )
    emit('added', report.added)
    emit('deleted', report.deleted)
    emit('moved', report.moved)
    emit('recreated', report.recreated)
    emit('resized', report.resized)
    const csv = rows.map((r) => r.map(csvCell).join(',')).join('\r\n')
    const stamp = fmtTime(report.meta_b.captured_at_ms).replace(/[-: ]/g, '')
    const p = await api.exportText(`mft-diff-${stamp}.csv`, csv)
    onStatus?.(t.csvExported(p), false)
    await api.revealInExplorer(p)
  }

  return (
    <OverlayShell title={t.diffTitle} wide onClose={onClose}>
      <div className="snap-panel-body">
        {busy && <div className="status">{t.computing}</div>}
        {err && <div className="status error">{err}</div>}
        {report && (
          <div className="snap-report">
            <div className="snap-summary">
              {t.diffSummary(report.meta_a.captured_at_ms, report.meta_b.captured_at_ms)}
              {' · '}
              <span className="delta-pos">+{report.added.length.toLocaleString()} {t.added}</span>
              {' / '}
              <span className="delta-neg">-{report.deleted.length.toLocaleString()} {t.deleted}</span>
              {' / '}
              {report.moved.length.toLocaleString()} {t.moved}
              {' / '}
              {report.recreated.length.toLocaleString()} {t.recreated}
              {' / '}
              {report.resized.length.toLocaleString()} {t.resized}
              {' · '}
              <Delta v={report.delta} />
              <button className="mini" style={{ marginLeft: 12 }} onClick={exportDiffCsv}>
                {t.exportCsv}
              </button>
            </div>
            {report.truncated && <div className="warn">{t.truncatedWarn}</div>}
            {deltas && deltas.length > 0 && (
              <div className="snap-section">
                <div className="snap-section-title">{t.dirDeltaTitle}</div>
                <table className="snap-table">
                  <thead>
                    <tr>
                      <th>{t.colPath}</th>
                      <th>{t.colOld}</th>
                      <th>{t.colNew}</th>
                      <th>{t.colDelta}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {deltas.slice(0, MAX_ROWS).map((d, i) => (
                      <tr key={i}>
                        <td className="path">{d.path}</td>
                        <td className="num">{humanSize(d.old_size)}</td>
                        <td className="num">{humanSize(d.new_size)}</td>
                        <td className="num"><Delta v={d.delta} /></td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
            <ChangeTable title={t.added} changes={report.added} t={t} />
            <ChangeTable title={t.deleted} changes={report.deleted} t={t} />
            <ChangeTable title={t.moved} changes={report.moved} t={t} />
            <ChangeTable title={t.recreated} changes={report.recreated} t={t} />
            <ChangeTable title={t.resized} changes={report.resized} t={t} />
          </div>
        )}
      </div>
    </OverlayShell>
  )
}

/// 时间线分析覆盖页：对库中所有（或选中）快照绘制目录占用时间线
export function TimelineOverlay({ lang, path, indices, initialDirPath, onClose }) {
  const t = I18N[lang] || I18N.zh
  const [dirPath, setDirPath] = useState(initialDirPath || '')
  const [series, setSeries] = useState(null)
  const [busy, setBusy] = useState(false)
  const [err, setErr] = useState('')

  const run = async () => {
    setBusy(true)
    setErr('')
    setSeries(null)
    try {
      if (!dirPath) return
      setSeries(await api.dirTimeline(path, dirPath, indices))
    } catch (e) {
      setErr(String(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <OverlayShell title={t.timelineTitle} wide onClose={onClose}>
      <div className="snap-panel-body">
        <div className="snap-librow">
          <label>
            {t.dirPathLabel}{' '}
            <input
              type="text"
              value={dirPath}
              style={{ width: 260 }}
              placeholder="C:\\"
              onChange={(e) => setDirPath(e.target.value)}
              onKeyDown={(e) => e.key === 'Enter' && run()}
            />
          </label>
          <button className="act" onClick={run} disabled={busy || !dirPath}>
            {t.runTimeline}
          </button>
        </div>
        {busy && <div className="status">{t.computing}</div>}
        {err && <div className="status error">{err}</div>}
        {series && <TimelineChart points={series} title={t.timelineOf(dirPath)} t={t} />}
      </div>
    </OverlayShell>
  )
}
