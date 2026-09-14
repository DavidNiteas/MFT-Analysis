import { useEffect, useState } from 'react'
import * as api from './api.js'

function humanSize(size) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  if (!size) return '0 B'
  const exp = Math.min(Math.floor(Math.log(size) / Math.log(1024)), units.length - 1)
  return `${(size / 1024 ** exp).toFixed(2)} ${units[exp]}`
}

function fmtTime(ms) {
  if (!ms) return '-'
  const d = new Date(ms)
  const p = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`
}

function fmtTimeShort(ms) {
  const d = new Date(ms)
  const p = (n) => String(n).padStart(2, '0')
  return `${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`
}

function csvCell(v) {
  const s = String(v)
  return /[",\r\n]/.test(s) ? '"' + s.replace(/"/g, '""') + '"' : s
}

const I18N = {
  zh: {
    title: '快照库（.mfta）',
    libPath: '快照文件：',
    refresh: '刷新',
    saveCurrent: '把当前扫描保存为快照',
    saveNote: '备注（可选）',
    saveBtn: '保存快照',
    needScan: '先完成一次扫描才能保存快照',
    colIndex: '#',
    colTime: '快照时间',
    colDrive: '卷',
    colRecords: '记录数',
    colNote: '备注',
    colOps: '操作',
    load: '加载',
    loadTitle: '加载此快照到主界面（替换当前数据）',
    diffBtn: '演化对比',
    timelineBtn: '时间线',
    back: '← 返回列表',
    noSnapshots: '该文件中还没有快照。先在主界面完成扫描，再点「保存快照」。',
    saved: (i) => `已保存为第 ${i + 1} 个快照`,
    loaded: (i) => `已加载第 ${i + 1} 个快照`,
    diffTitle: '演化对比',
    fromA: '基准快照 (A)：',
    toB: '目标快照 (B)：',
    runDiff: '开始对比',
    diffSummary: (a, b) => `${fmtTime(a)}  →  ${fmtTime(b)}`,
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
    timelineTitle: '目录占用时间线',
    dirPathLabel: '目录路径：',
    useCurrent: '用当前选中',
    runTimeline: '绘制',
    timelineOf: (p) => `子树占用 — ${p}`,
    dirGoneNote: '某时点为 0 表示该目录当时不存在（被删除或尚未创建）。',
    computing: '计算中...',
    timelineSvgTitle: (s) => humanSize(s),
    close: '关闭',
    confirmOverwrite: '文件已存在，新快照将追加到该文件末尾。继续？',
  },
  en: {
    title: 'Snapshot Library (.mfta)',
    libPath: 'Snapshot file:',
    refresh: 'Refresh',
    saveCurrent: 'Save current scan as a snapshot',
    saveNote: 'Note (optional)',
    saveBtn: 'Save Snapshot',
    needScan: 'Complete a scan first to save a snapshot',
    colIndex: '#',
    colTime: 'Captured At',
    colDrive: 'Volume',
    colRecords: 'Records',
    colNote: 'Note',
    colOps: 'Actions',
    load: 'Load',
    loadTitle: 'Load this snapshot into the main view (replaces current data)',
    diffBtn: 'Evolution Diff',
    timelineBtn: 'Timeline',
    back: '← Back to list',
    noSnapshots: 'No snapshots in this file yet. Scan first, then click "Save Snapshot".',
    saved: (i) => `Saved as snapshot #${i + 1}`,
    loaded: (i) => `Snapshot #${i + 1} loaded`,
    diffTitle: 'Evolution Diff',
    fromA: 'Base snapshot (A):',
    toB: 'Target snapshot (B):',
    runDiff: 'Run Diff',
    diffSummary: (a, b) => `${fmtTime(a)}  →  ${fmtTime(b)}`,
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
    timelineTitle: 'Directory Size Timeline',
    dirPathLabel: 'Directory path:',
    useCurrent: 'Use selected',
    runTimeline: 'Draw',
    timelineOf: (p) => `Subtree size — ${p}`,
    dirGoneNote: 'A zero point means the directory did not exist at that time.',
    computing: 'Computing...',
    timelineSvgTitle: (s) => humanSize(s),
    close: 'Close',
    confirmOverwrite: 'File exists; the new snapshot will be appended. Continue?',
  },
}

const MAX_ROWS = 500

function Delta({ v }) {
  const cls = v > 0 ? 'delta-pos' : v < 0 ? 'delta-neg' : 'delta-zero'
  const sign = v > 0 ? '+' : ''
  return <span className={cls}>{sign}{humanSize(Math.abs(v))}</span>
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

function TimelineChart({ points, title, t }) {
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
            <title>{`${fmtTime(p.captured_at_ms)}: ${t.timelineSvgTitle(p.size)}`}</title>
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
            {fmtTimeShort(p.captured_at_ms)}
          </text>
        ))}
      </svg>
      <div className="status">{t.dirGoneNote}</div>
    </div>
  )
}

export default function SnapshotModal({ lang, canSave, selPath, onLoaded, onClose }) {
  const t = I18N[lang] || I18N.zh
  const [path, setPath] = useState('')
  const [entries, setEntries] = useState(null)
  const [view, setView] = useState('list') // list | diff | timeline
  const [note, setNote] = useState('')
  const [busy, setBusy] = useState(false)
  const [msg, setMsg] = useState('')
  const [err, setErr] = useState('')

  // diff
  const [selA, setSelA] = useState(0)
  const [selB, setSelB] = useState(1)
  const [report, setReport] = useState(null)
  const [deltas, setDeltas] = useState(null)

  // timeline
  const [dirPath, setDirPath] = useState('')
  const [series, setSeries] = useState(null)

  useEffect(() => {
    api.snapshotDefaultPath().then((p) => {
      setPath((cur) => cur || p)
      return p
    }).catch(() => {})
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    const onKey = (e) => {
      if (e.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  const run = async (fn) => {
    setBusy(true)
    setErr('')
    setMsg('')
    try {
      await fn()
    } catch (e) {
      setErr(String(e))
    } finally {
      setBusy(false)
    }
  }

  const refreshList = (p = path) =>
    run(async () => {
      if (!p) return
      const list = await api.snapshotList(p)
      setEntries(list)
      setSelA(0)
      setSelB(list.length > 1 ? 1 : 0)
    })

  const doSave = () =>
    run(async () => {
      const dto = await api.snapshotSave(path, note)
      setNote('')
      setMsg(t.saved(dto.index))
      await refreshList()
    })

  const doLoad = (index) =>
    run(async () => {
      await api.snapshotLoad(path, index)
      setMsg(t.loaded(index))
      onClose()
      onLoaded?.()
    })

  const doDiff = () =>
    run(async () => {
      setReport(null)
      setDeltas(null)
      const [rep, dl] = await Promise.all([
        api.diffSnapshots(path, selA, selB),
        api.dirDeltas(path, selA, selB).catch(() => null),
      ])
      setReport(rep)
      setDeltas(dl)
    })

  const doTimeline = () =>
    run(async () => {
      setSeries(null)
      if (!dirPath) return
      const s = await api.dirTimeline(path, dirPath, entries.map((e) => e.index))
      setSeries(s)
    })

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
    setMsg(t.csvExported(p))
    await api.revealInExplorer(p)
  }

  const option = (e) => (
    <option key={e.index} value={e.index}>
      #{e.index + 1}  {fmtTime(e.captured_at_ms)}  [{e.drive}:]  {e.note}
    </option>
  )

  return (
    <div className="pie-overlay" onClick={onClose}>
      <div className="pie-modal snap-modal" onClick={(e) => e.stopPropagation()}>
        <div className="pie-head">
          <span>{t.title}</span>
          <button className="mini" onClick={onClose}>
            ✕
          </button>
        </div>

        <div className="snap-librow">
          <label>
            {t.libPath}{' '}
            <input
              type="text"
              value={path}
              style={{ width: 380 }}
              onChange={(e) => setPath(e.target.value)}
              onBlur={() => refreshList(path)}
            />
          </label>
          <button className="mini" onClick={() => refreshList(path)}>
            {t.refresh}
          </button>
        </div>

        {view === 'list' && (
          <>
            <div className="snap-librow">
              <span className={canSave ? '' : 'muted'}>
                {canSave ? t.saveCurrent : t.needScan}
              </span>
              {canSave && (
                <>
                  <input
                    type="text"
                    placeholder={t.saveNote}
                    value={note}
                    style={{ width: 220 }}
                    onChange={(e) => setNote(e.target.value)}
                  />
                  <button className="act" onClick={doSave} disabled={busy || !path}>
                    {t.saveBtn}
                  </button>
                </>
              )}
            </div>

            {busy && <div className="status">{t.computing}</div>}
            {err && <div className="status error">{err}</div>}
            {msg && <div className="status">{msg}</div>}

            {entries && entries.length === 0 && <div className="status">{t.noSnapshots}</div>}
            {entries && entries.length > 0 && (
              <div className="snap-listbox">
                <table className="snap-table">
                  <thead>
                    <tr>
                      <th>{t.colIndex}</th>
                      <th>{t.colTime}</th>
                      <th>{t.colDrive}</th>
                      <th>{t.colRecords}</th>
                      <th>{t.colNote}</th>
                      <th>{t.colOps}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {entries.map((e) => (
                      <tr key={e.index}>
                        <td className="num">{e.index + 1}</td>
                        <td>{fmtTime(e.captured_at_ms)}</td>
                        <td>{e.drive}:</td>
                        <td className="num">{e.record_count.toLocaleString()}</td>
                        <td className="path">{e.note}</td>
                        <td>
                          <button className="mini" title={t.loadTitle} onClick={() => doLoad(e.index)}>
                            {t.load}
                          </button>{' '}
                          {entries.length > 1 && (
                            <>
                              <button className="mini" onClick={() => { setView('diff') }}>
                                {t.diffBtn}
                              </button>{' '}
                              <button className="mini" onClick={() => { setDirPath(selPath || ''); setView('timeline') }}>
                                {t.timelineBtn}
                              </button>
                            </>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </>
        )}

        {view === 'diff' && entries && (
          <>
            <div className="snap-librow">
              <button className="mini" onClick={() => { setView('list'); setReport(null) }}>
                {t.back}
              </button>
              <label>
                {t.fromA}{' '}
                <select value={selA} onChange={(e) => setSelA(Number(e.target.value))}>
                  {entries.map(option)}
                </select>
              </label>
              <label>
                {t.toB}{' '}
                <select value={selB} onChange={(e) => setSelB(Number(e.target.value))}>
                  {entries.map(option)}
                </select>
              </label>
              <button className="act" onClick={doDiff} disabled={busy}>
                {t.runDiff}
              </button>
            </div>
            {busy && <div className="status">{t.computing}</div>}
            {err && <div className="status error">{err}</div>}
            {msg && <div className="status">{msg}</div>}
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
          </>
        )}

        {view === 'timeline' && entries && (
          <>
            <div className="snap-librow">
              <button className="mini" onClick={() => { setView('list'); setSeries(null) }}>
                {t.back}
              </button>
              <label>
                {t.dirPathLabel}{' '}
                <input
                  type="text"
                  value={dirPath}
                  style={{ width: 320 }}
                  placeholder="C:\\"
                  onChange={(e) => setDirPath(e.target.value)}
                />
              </label>
              {selPath && (
                <button className="mini" onClick={() => setDirPath(selPath)}>
                  {t.useCurrent}
                </button>
              )}
              <button className="act" onClick={doTimeline} disabled={busy || !dirPath}>
                {t.runTimeline}
              </button>
            </div>
            {busy && <div className="status">{t.computing}</div>}
            {err && <div className="status error">{err}</div>}
            {series && (
              <TimelineChart points={series} title={t.timelineOf(dirPath)} t={t} />
            )}
          </>
        )}
      </div>
    </div>
  )
}
