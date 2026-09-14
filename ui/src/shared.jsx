import { useEffect, useState } from 'react'
import * as api from './api.js'

// ── 通用工具（各组件共用）──

export function humanSize(size) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  if (!size) return '0 B'
  const exp = Math.min(Math.floor(Math.log(size) / Math.log(1024)), units.length - 1)
  return `${(size / 1024 ** exp).toFixed(2)} ${units[exp]}`
}

export function chainToPath(chain) {
  if (!chain.length) return ''
  const first = chain[0].name.replace(/\\+$/, '')
  return first + '\\' + chain.slice(1).map((c) => c.name).join('\\')
}

export function timestamp() {
  const d = new Date()
  const p = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`
}

export function csvCell(v) {
  const s = String(v)
  return /[",\r\n]/.test(s) ? '"' + s.replace(/"/g, '""') + '"' : s
}

export function splitPath(p) {
  const idx = p.lastIndexOf('\\')
  if (idx <= 2) return { dir: p.slice(0, 3), name: p.slice(idx + 1) }
  return { dir: p.slice(0, idx), name: p.slice(idx + 1) }
}

export function fmtTime(ms) {
  if (!ms) return '-'
  const d = new Date(ms)
  const p = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`
}

export function copyToClipboard(text) {
  if (navigator.clipboard?.writeText) {
    return navigator.clipboard.writeText(text)
  }
  return new Promise((resolve, reject) => {
    const ta = document.createElement('textarea')
    ta.value = text
    ta.style.position = 'fixed'
    ta.style.opacity = '0'
    document.body.appendChild(ta)
    ta.select()
    try {
      document.execCommand('copy') ? resolve() : reject(new Error('复制失败'))
    } catch (e) {
      reject(e)
    } finally {
      document.body.removeChild(ta)
    }
  })
}

// ── 图标 ──

export const FolderIcon = () => (
  <svg className="icon" width="13" height="13" viewBox="0 0 16 16" aria-hidden="true">
    <path
      fill="#e8b93e"
      d="M1 3.5A1.5 1.5 0 0 1 2.5 2h3.6a1.5 1.5 0 0 1 1.1.5l1.2 1.4a1.5 1.5 0 0 0 1.1.5h3.9A1.5 1.5 0 0 1 16 6v6a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 0 12V4.5z"
    />
  </svg>
)

export const FileIcon = () => (
  <svg className="icon" width="12" height="13" viewBox="0 0 16 16" aria-hidden="true">
    <path
      fill="#9aa0aa"
      d="M3.5 0h6L14 4.5V14a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 14V1.5A1.5 1.5 0 0 1 3.5 0zM9 1v4h4"
    />
  </svg>
)

// ── 饼图 ──

export const PIE_PALETTE = [
  '#4e7ec2', '#e8b93e', '#5cb87a', '#d16969', '#9a6fd1', '#4ec2b8',
  '#d18a4e', '#7a9e43', '#c25c9e', '#6f8bd1', '#b8b04e', '#8a8f98',
]

function PieSvg({ items, total }) {
  const r = 80
  const c = 100
  if (!total) return null
  let angle = -Math.PI / 2
  const paths = items.map((it, i) => {
    const frac = it.size / total
    if (frac <= 0) return null
    const color = PIE_PALETTE[i % PIE_PALETTE.length]
    if (frac >= 0.99999) {
      return <circle key={i} cx={c} cy={c} r={r} fill={color} />
    }
    const a0 = angle
    const a1 = angle + frac * Math.PI * 2
    angle = a1
    const large = frac > 0.5 ? 1 : 0
    const x0 = c + r * Math.cos(a0)
    const y0 = c + r * Math.sin(a0)
    const x1 = c + r * Math.cos(a1)
    const y1 = c + r * Math.sin(a1)
    return (
      <path
        key={i}
        d={`M ${c} ${c} L ${x0} ${y0} A ${r} ${r} 0 ${large} 1 ${x1} ${y1} Z`}
        fill={color}
        stroke="var(--bg)"
        strokeWidth="1"
      />
    )
  })
  return (
    <svg width="200" height="200" viewBox="0 0 200 200" className="pie-svg">
      {paths}
    </svg>
  )
}

const PIE_I18N = {
  zh: {
    dirPieTitle: '空间占用饼图 — ',
    filesPieTitle: '文件饼图分析 — ',
    viewLabel: '视角: ',
    byFile: '按文件（Top-K）',
    byExt: '按后缀聚合',
    kLabel: 'K: ',
    otherNote: '超出 Top-K 的项合并为「其他」',
    noData: '没有可绘制的数据。',
    noItems: '该范围没有占用空间的项目。',
    computing: '计算中...',
  },
  en: {
    dirPieTitle: 'Space Usage Pie — ',
    filesPieTitle: 'File Pie Analysis — ',
    viewLabel: 'View: ',
    byFile: 'By file (Top-K)',
    byExt: 'By extension',
    kLabel: 'K: ',
    otherNote: 'Items beyond Top-K are merged into "Other"',
    noData: 'Nothing to draw.',
    noItems: 'No space-consuming items in this scope.',
    computing: 'Computing...',
  },
}

export function PieModal({ pie, datasetId, lang, onClose }) {
  const t = PIE_I18N[lang] || PIE_I18N.zh
  const [data, setData] = useState(null)
  const [byExt, setByExt] = useState(false)
  const [k, setK] = useState(10)
  const [err, setErr] = useState('')

  useEffect(() => {
    let dead = false
    setData(null)
    setErr('')
    const req =
      pie.kind === 'dir'
        ? api.getDirPie(datasetId, pie.record)
        : api.getFilesPie(datasetId, pie.record, byExt, k)
    req.then((d) => !dead && setData(d)).catch((e) => !dead && setErr(String(e)))
    return () => {
      dead = true
    }
  }, [pie, byExt, k, datasetId])

  useEffect(() => {
    const onKey = (e) => {
      if (e.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  const total = data?.total || 0
  return (
    <div className="pie-overlay" onClick={onClose}>
      <div className="pie-modal" onClick={(e) => e.stopPropagation()}>
        <div className="pie-head">
          <span>
            {pie.kind === 'dir' ? t.dirPieTitle : t.filesPieTitle}
            {data ? data.title : '...'}
          </span>
          <button className="mini" onClick={onClose}>
            ✕
          </button>
        </div>
        {pie.kind === 'files' && (
          <div className="pie-controls">
            <label>
              {t.viewLabel}{' '}
              <select value={byExt ? 'ext' : 'file'} onChange={(e) => setByExt(e.target.value === 'ext')}>
                <option value="file">{t.byFile}</option>
                <option value="ext">{t.byExt}</option>
              </select>
            </label>
            <label>
              {t.kLabel}{' '}
              <input
                type="number"
                min={3}
                max={100}
                value={k}
                style={{ width: 56 }}
                onChange={(e) => setK(Math.max(3, Math.min(100, Number(e.target.value) || 10)))}
              />
            </label>
            <span className="status">{t.otherNote}</span>
          </div>
        )}
        {err && <div className="status error">{err}</div>}
        {!data && !err && <div className="status">{t.computing}</div>}
        {data && (
          <div className="pie-body">
            {total ? <PieSvg items={data.items} total={total} /> : <div className="status">{t.noData}</div>}
            <div className="pie-legend">
              {data.items.map((it, i) => (
                <div className="legend-row" key={i} title={it.name}>
                  <span className="swatch" style={{ background: PIE_PALETTE[i % PIE_PALETTE.length] }} />
                  <span className="legend-name">{it.name}</span>
                  <span className="legend-size">{humanSize(it.size)}</span>
                  <span className="legend-pct">{total ? ((it.size / total) * 100).toFixed(1) : 0}%</span>
                </div>
              ))}
              {data.items.length === 0 && <div className="status">{t.noItems}</div>}
            </div>
          </div>
        )}
      </div>
    </div>
  )
}
