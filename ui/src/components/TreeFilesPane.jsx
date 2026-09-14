import { useCallback, useEffect, useRef, useState } from 'react'
import * as api from '../api.js'
import {
  humanSize,
  chainToPath,
  timestamp,
  csvCell,
  splitPath,
  copyToClipboard,
  FolderIcon,
  FileIcon,
  PieModal,
} from '../shared.jsx'

const I18N = {
  zh: {
    drill: '⤵ 以所选为根',
    showFiles: '显示文件',
    showFilesTitle: '在目录树中同时显示文件',
    exportTree: '导出树',
    exportTreeTitle: '导出当前展开的目录树为文本',
    topFiles: (p) => `Top 文件（${p} 下，按大小排序）`,
    exportCsv: '导出 CSV',
    exportCsvTitle: '把当前列表导出为 CSV（UTF-8）',
    pieAnalyze: '饼图分析',
    pieAnalyzeTitle: '按文件名 / 后缀聚合绘制子树文件占用饼图',
    recon: (used, scanned, diff) =>
      `磁盘已用 ${used} · 已统计 ${scanned} · 差额 ${diff}（NTFS 元数据 / MFT 保留区 / 未归属簇）`,
    truncatedWarn: '⚠ 该目录文件数过多，统计已截断，结果可能不完整。',
    computing: '计算中...',
    noFiles: '该目录下没有文件。',
    menuReveal: '打开所在目录',
    menuOpenDir: '打开此目录',
    menuDirPie: '查看空间饼图',
    menuTimeline: '时间演化分析',
    menuCopyPath: '复制路径',
    copied: (p) => `已复制路径：${p}`,
    copyFailed: (e) => `复制失败: ${e}`,
    csvExported: (p) => `已导出 CSV：${p}`,
    treeExported: (p) => `已导出目录树：${p}`,
    csvHeader: ['排名', '文件名', '所属目录', '路径', '大小(字节)', '大小'],
    dirMark: 'D',
    fileMark: 'F',
  },
  en: {
    drill: '⤵ Set as root',
    showFiles: 'Show files',
    showFilesTitle: 'Also show files in the directory tree',
    exportTree: 'Export Tree',
    exportTreeTitle: 'Export the currently expanded tree as text',
    topFiles: (p) => `Top files under ${p}, by size`,
    exportCsv: 'Export CSV',
    exportCsvTitle: 'Export the current list as CSV (UTF-8)',
    pieAnalyze: 'Pie Analysis',
    pieAnalyzeTitle: 'Pie chart of subtree file usage by file name / extension',
    recon: (used, scanned, diff) =>
      `Disk used ${used} · accounted ${scanned} · gap ${diff} (NTFS metadata / MFT reserved / unattributed clusters)`,
    truncatedWarn: '⚠ Too many files in this directory; statistics were truncated and may be incomplete.',
    computing: 'Computing...',
    noFiles: 'No files under this directory.',
    menuReveal: 'Open containing folder',
    menuOpenDir: 'Open this folder',
    menuDirPie: 'Show space pie chart',
    menuTimeline: 'Timeline analysis',
    menuCopyPath: 'Copy path',
    copied: (p) => `Path copied: ${p}`,
    copyFailed: (e) => `Copy failed: ${e}`,
    csvExported: (p) => `CSV exported: ${p}`,
    treeExported: (p) => `Tree exported: ${p}`,
    csvHeader: ['Rank', 'File Name', 'Folder', 'Path', 'Size (bytes)', 'Size'],
    dirMark: 'D',
    fileMark: 'F',
  },
}

const MFT_ROOT = 5

/// 两栏内容面板（目录树 + Top 文件）：数据全部来自 datasetId 对应的数据集。
/// 挂载即加载根视图；datasetId 变化时整体重挂载（父组件用 key 控制）。
/// onTimeline(path)：可选；提供时右键菜单出现「时间演化分析」（快照库工作区使用）。
export default function TreeFilesPane({ datasetId, lang, onSelPath, onStatus, onTimeline }) {
  const t = I18N[lang] || I18N.zh
  const [root, setRoot] = useState(null)
  const [volStats, setVolStats] = useState(null)
  const [viewRoot, setViewRoot] = useState(MFT_ROOT)
  const [selected, setSelected] = useState(null)
  const [expanded, setExpanded] = useState(new Set())
  const [childrenCache, setChildrenCache] = useState({})
  const [crumbs, setCrumbs] = useState([])
  const [selPath, setSelPath] = useState('')
  const [topFiles, setTopFiles] = useState(null)
  const [topRec, setTopRec] = useState(null)
  const [filesLoading, setFilesLoading] = useState(false)
  const [ctxMenu, setCtxMenu] = useState(null) // { x, y, path, isDir, record }
  const [pie, setPie] = useState(null) // { kind: 'dir' | 'files', record }
  const [showFiles, setShowFiles] = useState(false)
  const showFilesRef = useRef(false)
  showFilesRef.current = showFiles
  const selectedIsDirRef = useRef(true)

  const report = useCallback(
    (e, isError = true) => onStatus?.(String(e), isError),
    [onStatus]
  )

  const loadChildren = useCallback(
    async (record) => {
      const dirs = await api.getChildren(datasetId, record, showFilesRef.current)
      setChildrenCache((c) => ({ ...c, [record]: dirs }))
      return dirs
    },
    [datasetId]
  )

  const loadTopFiles = useCallback(
    async (record) => {
      setFilesLoading(true)
      try {
        setTopRec(record)
        setTopFiles(await api.getTopFiles(datasetId, record))
      } catch (e) {
        report(e)
      } finally {
        setFilesLoading(false)
      }
    },
    [datasetId, report]
  )

  const loadTree = useCallback(
    async (rec) => {
      setViewRoot(rec)
      setSelected(null)
      setSelPath('')
      setExpanded(new Set([rec]))
      setChildrenCache({})
      const [chain, rootDto, stats] = await Promise.all([
        api.getChain(datasetId, rec),
        api.getRoot(datasetId),
        api.getVolumeStats(datasetId),
      ])
      setCrumbs(chain)
      setRoot(rootDto)
      setVolStats(stats)
      await Promise.all([loadChildren(rec), loadTopFiles(rec)])
    },
    [datasetId, loadChildren, loadTopFiles]
  )

  // 挂载即加载根视图
  useEffect(() => {
    loadTree(MFT_ROOT).catch((e) => report(e))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [datasetId])

  // 选中路径上抛（时间线「用当前选中」等场景使用）
  useEffect(() => {
    onSelPath?.(selected != null ? selPath : chainToPath(crumbs))
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selPath, crumbs])

  const toggle = async (record) => {
    const next = new Set(expanded)
    if (next.has(record)) {
      next.delete(record)
    } else {
      next.add(record)
      if (!childrenCache[record]) await loadChildren(record).catch(() => {})
    }
    setExpanded(next)
  }

  const select = async (record, isDir = true) => {
    setSelected(record)
    selectedIsDirRef.current = isDir
    try {
      const chain = await api.getChain(datasetId, record)
      setSelPath(chainToPath(chain))
    } catch {
      setSelPath('')
    }
    if (isDir) await loadTopFiles(record)
  }

  // 切换树中是否显示文件：清空子项缓存并按新开关重载当前视图
  const toggleShowFiles = () => {
    const next = !showFiles
    setShowFiles(next)
    showFilesRef.current = next
    setChildrenCache({})
    loadChildren(viewRoot).catch(() => {})
  }

  // 导出右侧当前 Top 文件列表为 CSV
  const exportCsv = async () => {
    if (!topFiles?.files?.length) return
    try {
      const rows = [t.csvHeader]
      topFiles.files.forEach(([p, s], i) => {
        const { dir, name } = splitPath(p)
        rows.push([i + 1, name, dir, p, s, humanSize(s)])
      })
      const csv = rows.map((r) => r.map(csvCell).join(',')).join('\r\n')
      const path = await api.exportText(`mft-top-files-${timestamp()}.csv`, csv)
      onStatus?.(t.csvExported(path), false)
      await api.revealInExplorer(path)
    } catch (e) {
      report(e)
    }
  }

  // 导出左侧当前树（仅已展开的层级；显示文件开关生效）为文本
  const exportTree = async () => {
    if (!root) return
    try {
      const lines = [`${root.name}  ${humanSize(root.subtree_size)}`]
      const walk = (record, depth) => {
        if (!expanded.has(record)) return
        const kids = childrenCache[record]
        if (!kids) return
        for (const k of kids) {
          const mark = k.is_dir ? t.dirMark : t.fileMark
          lines.push(`${'  '.repeat(depth + 1)}[${mark}] ${k.name}  ${humanSize(k.subtree_size)}`)
          if (k.is_dir && expanded.has(k.record)) walk(k.record, depth + 1)
        }
      }
      walk(viewRoot, 0)
      const path = await api.exportText(`mft-tree-${timestamp()}.txt`, lines.join('\r\n'))
      onStatus?.(t.treeExported(path), false)
      await api.revealInExplorer(path)
    } catch (e) {
      report(e)
    }
  }

  const drill = () => {
    if (selected != null && selectedIsDirRef.current) loadTree(selected).catch(() => {})
  }

  // ── 右键菜单 ──
  useEffect(() => {
    if (!ctxMenu) return
    const close = () => setCtxMenu(null)
    const onKey = (e) => {
      if (e.key === 'Escape') close()
    }
    window.addEventListener('click', close)
    window.addEventListener('contextmenu', close)
    window.addEventListener('blur', close)
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('click', close)
      window.removeEventListener('contextmenu', close)
      window.removeEventListener('blur', close)
      window.removeEventListener('keydown', onKey)
    }
  }, [ctxMenu])

  const showMenuAt = (x, y, path, isDir, record = 0) =>
    setCtxMenu({ x, y, path, isDir, record })

  const showMenu = (e, path, isDir, record = 0) => {
    e.preventDefault()
    e.stopPropagation()
    showMenuAt(e.clientX, e.clientY, path, isDir, record)
  }

  const menuReveal = () => {
    const p = ctxMenu.path
    setCtxMenu(null)
    api.revealInExplorer(p).catch((err) => report(err))
  }

  const menuOpenDir = () => {
    const p = ctxMenu.path
    setCtxMenu(null)
    api.openDir(p).catch((err) => report(err))
  }

  const menuCopyPath = () => {
    const p = ctxMenu.path
    setCtxMenu(null)
    copyToClipboard(p).then(
      () => onStatus?.(t.copied(p), false),
      (err) => onStatus?.(t.copyFailed(String(err)), true)
    )
  }

  // 目录树行：先同步拦住事件（防止 await 期间冒泡到 window 把新菜单关掉），
  // 再异步回溯完整路径弹出菜单
  const treeCtx = (e, record) => {
    e.preventDefault()
    e.stopPropagation()
    const { clientX, clientY } = e
    api
      .getChain(datasetId, record)
      .then((chain) => showMenuAt(clientX, clientY, chainToPath(chain), true, record))
      .catch(() => {})
  }

  const menuDirPie = () => {
    const r = ctxMenu.record
    setCtxMenu(null)
    setPie({ kind: 'dir', record: r })
  }

  // 时间演化分析（仅快照库工作区注入 onTimeline 时显示）：对右键路径做占用时间线
  const menuTimeline = () => {
    const p = ctxMenu.path
    setCtxMenu(null)
    onTimeline?.(p)
  }

  // 空白区域右键：屏蔽 WebView 默认菜单（保留输入框的右键粘贴）
  const blankCtx = (e) => {
    const el = e.target
    if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) return
    e.preventDefault()
  }

  const renderNode = (dir, depth) => {
    if (depth > 48) return null
    const isOpen = expanded.has(dir.record)
    const kids = childrenCache[dir.record]
    const base = root?.subtree_size || 0
    const frac = base > 0 ? dir.subtree_size / base : 0
    return (
      <div key={dir.record}>
        <div className="tree-row" onContextMenu={(e) => treeCtx(e, dir.record)}>
          <span className="indent" style={{ width: depth * 14 }} />
          {dir.is_dir ? (
            <button className="arrow" onClick={() => toggle(dir.record)}>
              {isOpen ? '▼' : '▶'}
            </button>
          ) : (
            <span className="arrow placeholder" />
          )}
          <span className="type-icon">{dir.is_dir ? <FolderIcon /> : <FileIcon />}</span>
          <span className="bar" style={{ width: Math.max(2, frac * 140) }} />
          <span
            className={selected === dir.record ? 'name sel' : 'name'}
            onClick={() => select(dir.record, dir.is_dir)}
          >
            {dir.name}
            <span className="size">{humanSize(dir.subtree_size)}</span>
          </span>
        </div>
        {isOpen && kids && kids.map((k) => renderNode(k, depth + 1))}
      </div>
    )
  }

  const focusPath = selected != null ? selPath : chainToPath(crumbs)
  const kids = childrenCache[viewRoot]

  return (
    <div className="main pane-dataset" onContextMenu={blankCtx}>
      <div className="tree">
        <div className="crumbs">
          {crumbs.map((c, i) => (
            <span key={c.record}>
              {i > 0 && <span className="sep">\</span>}
              <button onClick={() => loadTree(c.record).catch(() => {})}>{c.name}</button>
            </span>
          ))}
          {selected != null && <button onClick={drill}>{t.drill}</button>}
          <span className="spacer" />
          <button
            className={showFiles ? 'mini on' : 'mini'}
            onClick={toggleShowFiles}
            title={t.showFilesTitle}
          >
            {showFiles ? `☑ ${t.showFiles}` : `☐ ${t.showFiles}`}
          </button>
          <button className="mini" onClick={exportTree} title={t.exportTreeTitle}>
            {t.exportTree}
          </button>
        </div>
        <div className="tree-body">
          {root && (
            <div
              className="tree-row head"
              onContextMenu={(e) => showMenu(e, root.name, true, MFT_ROOT)}
            >
              <span className="name">
                {root.name}
                <span className="size">{humanSize(root.subtree_size)}</span>
              </span>
            </div>
          )}
          {kids && kids.map((k) => renderNode(k, 0))}
        </div>
      </div>
      <div className="files">
        <div className="files-head">
          {t.topFiles(focusPath || '...')}
          <button
            className="mini"
            onClick={exportCsv}
            disabled={!topFiles?.files?.length}
            title={t.exportCsvTitle}
          >
            {t.exportCsv}
          </button>
          <button
            className="mini"
            onClick={() => setPie({ kind: 'files', record: topRec ?? viewRoot })}
            disabled={topRec == null}
            title={t.pieAnalyzeTitle}
          >
            {t.pieAnalyze}
          </button>
        </div>
        {volStats && root && (
          <div className="recon">
            {t.recon(
              humanSize(volStats.used),
              humanSize(root.total_scanned),
              humanSize(Math.max(0, volStats.used - root.total_scanned))
            )}
          </div>
        )}
        {topFiles?.truncated && <div className="warn">{t.truncatedWarn}</div>}
        {filesLoading ? (
          <div className="status">{t.computing}</div>
        ) : (
          <table>
            <tbody>
              {topFiles?.files.map(([p, s], i) => (
                <tr key={i} onContextMenu={(e) => showMenu(e, p, false)}>
                  <td className="rank">{i + 1}.</td>
                  <td className="num">{humanSize(s)}</td>
                  <td className="path">{p}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        {!filesLoading && topFiles && topFiles.files.length === 0 && (
          <div className="status">{t.noFiles}</div>
        )}
      </div>
      {ctxMenu && (
        <div className="ctxmenu" style={{ left: ctxMenu.x, top: ctxMenu.y }}>
          <button onClick={menuReveal}>{t.menuReveal}</button>
          {ctxMenu.isDir && <button onClick={menuOpenDir}>{t.menuOpenDir}</button>}
          {ctxMenu.isDir && <button onClick={menuDirPie}>{t.menuDirPie}</button>}
          {onTimeline && <button onClick={menuTimeline}>{t.menuTimeline}</button>}
          <button onClick={menuCopyPath}>{t.menuCopyPath}</button>
        </div>
      )}
      {pie && <PieModal pie={pie} datasetId={datasetId} lang={lang} onClose={() => setPie(null)} />}
    </div>
  )
}
