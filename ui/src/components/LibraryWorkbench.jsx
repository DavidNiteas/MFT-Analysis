import { useEffect, useState } from 'react'
import * as api from '../api.js'
import TreeFilesPane from './TreeFilesPane.jsx'
import { NewLibraryOverlay, ScanConfigOverlay, DiffOverlay, TimelineOverlay } from './overlays.jsx'
import { fmtTime, humanSize } from '../shared.jsx'

// 快照库分析工作区：顶部标签页（每标签 = 一个 .mfta 库）+ 三栏布局。
//   左栏   库内快照列表（时间线顺序）+ 上方保存/另存为 + 下方扫描当前/比对分析/时间线分析
//   中右栏 缩小版 MFT 扫描两栏（TreeFilesPane），展示选中快照的数据集
// 勾选规则：最多同时勾选 2 个条目（比对分析用），勾满后再点其他条目先取消已有勾选。

const I18N = {
  zh: {
    newLib: '+ 新建',
    openLib: '+ 打开',
    emptyTitle: '快照库分析',
    emptyDesc: '打开一个 .mfta 快照库，或新建一个（选定磁盘并完成首次扫描）。',
    newLibBtn: '新建库',
    openLibBtn: '打开库',
    save: '保存',
    saveAs: '另存为',
    capture: '扫描当前',
    diff: '比对分析',
    timeline: '时间线分析',
    libEmpty: '该库还没有快照。',
    loadHint: '加载快照...',
    firstScanHint: (d) => `正在首次扫描 ${d}: 盘...（进度见底部状态栏）`,
    saved: (p) => `已保存：${p}`,
    savedAs: (p) => `已另存为：${p}`,
    checkMax: '最多勾选 2 个条目，请先取消已有勾选。',
    needTwo: '比对分析需要恰好勾选 2 个条目。',
    capturing: (d) => `正在扫描 ${d}: 盘并入库...（进度见底部状态栏）`,
    volumeOf: (s) => `卷序列号 0x${s.toString(16).toUpperCase()}`,
    boundDrive: (d) => `绑定磁盘 ${d}:`,
    dirty: '（未保存）',
    autoSaveFirst: '存在未保存快照，已先保存到原路径再执行分析。',
    openFailed: '打开失败',
    scanningEntry: '扫描中',
    diffRunning: '正在比对分析，请稍候...',
    timelineRunning: '正在时间线分析，请稍候...',
  },
  en: {
    newLib: '+ New',
    openLib: '+ Open',
    emptyTitle: 'Snapshot Library',
    emptyDesc: 'Open a .mfta snapshot library, or create one (pick a drive and run the first scan).',
    newLibBtn: 'New Library',
    openLibBtn: 'Open Library',
    save: 'Save',
    saveAs: 'Save As',
    capture: 'Scan Now',
    diff: 'Diff',
    timeline: 'Timeline',
    libEmpty: 'No snapshots in this library yet.',
    loadHint: 'Loading snapshot...',
    firstScanHint: (d) => `Running first scan of ${d}: ... (see progress in the status bar)`,
    saved: (p) => `Saved: ${p}`,
    savedAs: (p) => `Saved as: ${p}`,
    checkMax: 'At most 2 entries can be checked; uncheck existing ones first.',
    needTwo: 'Diff requires exactly 2 checked entries.',
    capturing: (d) => `Scanning ${d}: and capturing... (see progress in the status bar)`,
    volumeOf: (s) => `Volume serial 0x${s.toString(16).toUpperCase()}`,
    boundDrive: (d) => `Bound drive ${d}:`,
    dirty: ' (unsaved)',
    autoSaveFirst: 'Unsaved snapshots existed; saved to the original path before analysis.',
    openFailed: 'Open failed',
    scanningEntry: 'Scanning',
    diffRunning: 'Running diff analysis...',
    timelineRunning: 'Running timeline analysis...',
  },
}

const DEFAULT_LIMIT_GB = 8

function fileName(p) {
  const i = Math.max(p.lastIndexOf('\\'), p.lastIndexOf('/'))
  return i >= 0 ? p.slice(i + 1) : p
}

/// tab: { libId, path, title, drive, volume_serial, entries: [SnapshotEntryDto],
///        loading (首扫进行中), datasetId (首扫数据集，loading 期间预填),
///        dirty (有未落盘的会话条目) }
export default function LibraryWorkbench({ lang, onOpStart, opText, setInfoTarget, lastCaptureDone, lastCaptureError }) {
  const t = I18N[lang] || I18N.zh
  const [tabs, setTabs] = useState([])
  const [activeId, setActiveId] = useState(null) // libId
  const [sel, setSel] = useState(null) // { libId, index, datasetId }
  const [checked, setChecked] = useState({}) // libId -> [index,...]
  const [overlay, setOverlay] = useState(null) // {kind:'new'} | {kind:'diff',...} | {kind:'timeline',...}

  const patchTab = (libId, patch) =>
    setTabs((ts) => ts.map((tb) => (tb.libId === libId ? { ...tb, ...patch } : tb)))

  const active = tabs.find((tb) => tb.libId === activeId)
  const activeChecked = checked[activeId] || []
  const [deleting, setDeleting] = useState(false)
  async function deleteEntry() {
    const { tab, entry } = overlay
    setDeleting(true)
    try {
      const dto = await api.deleteLibrarySnapshot(tab.libId, entry)
      patchTab(tab.libId, { entries: dto.entries, dirty: dto.dirty })
      setChecked(c => ({ ...c, [tab.libId]: [] }))
      setSel(cur => cur?.libId === tab.libId ? null : cur)
      setInfoTarget(null)
      setOverlay(null)
      opText(lang === 'zh' ? '已删除快照' : 'Snapshot deleted', false)
    } catch (e) { setOverlay(null); opText(String(e), true) }
    finally { setDeleting(false) }
  }

  // capture-done：首扫或「扫描当前」完成 → 更新条目并装载新数据集
  useEffect(() => {
    if (!lastCaptureDone) return
    const { lib_id, dataset_id, entry } = lastCaptureDone
    setTabs((ts) =>
      ts.map((tb) =>
        tb.libId === lib_id
          ? {
              ...tb,
              drive: entry.drive,
              volume_serial: entry.volume_serial,
              loading: false,
              entries: tb.entries.some((e) => e.index === entry.index)
                ? tb.entries
                : [...tb.entries, entry],
              datasetId: tb.loading ? dataset_id : tb.datasetId,
            }
          : tb
      )
    )
    setSel((cur) => (cur && cur.libId === lib_id ? cur : { libId: lib_id, index: entry.index, datasetId: dataset_id }))
    setInfoTarget(dataset_id)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lastCaptureDone])

  useEffect(() => {
    if (!lastCaptureError) return
    const { lib_id, error } = lastCaptureError
    patchTab(lib_id, { loading: false })
    opText(error, true)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [lastCaptureError])

  // ── 新建 / 打开 ──
  const openTabFromDto = (dto) => {
    const tab = {
      libId: dto.lib_id,
      path: dto.path,
      title: fileName(dto.path),
      drive: dto.drive,
      volume_serial: dto.volume_serial,
      entries: dto.entries,
      loading: false,
      datasetId: null,
      dirty: false,
    }
    setTabs((ts) => [...ts, tab])
    setActiveId(dto.lib_id)
    return tab
  }

  const openLibrary = async () => {
    try {
      const p = await api.pickOpenPath()
      if (!p) return
      const dto = await api.openLibrary(p)
      openTabFromDto(dto)
    } catch (e) {
      opText(`${t.openFailed}: ${e}`, true)
    }
  }

  const createLibrary = async (drive, limitGb, path, note) => {
    setOverlay(null)
    try {
      const r = await api.newLibrary(drive, limitGb, path, note)
      const tab = openTabFromDto({
        lib_id: r.lib_id,
        path,
        drive: r.drive,
        volume_serial: 0,
        entries: [],
      })
      patchTab(tab.libId, { loading: true, datasetId: r.dataset_id })
      onOpStart(r.dataset_id, `${drive}: → ${fileName(path)}`)
      opText(t.firstScanHint(r.drive), false)
    } catch (e) {
      opText(String(e), true)
    }
  }

  // ── 条目选择 / 勾选 ──
  // 点击条目：把该快照装载为一个数据集再展示；首扫条目复用已有 datasetId 免重复加载
  const selectEntry = async (tab, entry) => {
    try {
      let datasetId
      if (tab.loading && tab.datasetId != null && entry.index === 0) {
        datasetId = tab.datasetId
      } else {
        const r = await api.libraryEntryDataset(tab.libId, entry.index)
        datasetId = r.dataset_id
      }
      setSel({ libId: tab.libId, index: entry.index, datasetId })
      setInfoTarget(datasetId)
    } catch (e) {
      opText(String(e), true)
    }
  }

  const toggleCheck = (libId, index) => {
    setChecked((c) => {
      const cur = c[libId] || []
      if (cur.includes(index)) return { ...c, [libId]: cur.filter((i) => i !== index) }
      if (cur.length >= 2) {
        opText(t.checkMax, true)
        return c
      }
      return { ...c, [libId]: [...cur, index] }
    })
  }

  // ── 保存 / 另存为 ──
  const save = async () => {
    if (!active) return
    try {
      const dto = await api.saveLibrary(active.libId)
      patchTab(active.libId, { entries: dto.entries, path: dto.path, dirty: false })
      opText(t.saved(dto.path), false)
    } catch (e) {
      opText(String(e), true)
    }
  }

  const saveAs = async () => {
    if (!active) return
    try {
      const dst = await api.pickSavePath(active.title || 'snapshots.mfta')
      if (!dst) return
      const dto = await api.saveLibraryAs(active.libId, dst)
      patchTab(active.libId, { entries: dto.entries, path: dto.path, title: fileName(dto.path), dirty: false })
      opText(t.savedAs(dto.path), false)
    } catch (e) {
      opText(String(e), true)
    }
  }

  // 分析命令基于磁盘文件路径：先保存一次（无未落盘条目时为幂等空操作）
  const ensureSaved = async (tab) => {
    const dto = await api.saveLibrary(tab.libId)
    patchTab(tab.libId, { entries: dto.entries, dirty: false })
    return dto.path
  }

  // ── 扫描当前 ──
  const captureCurrent = async (selectedDrive = active?.drive, limitGb = DEFAULT_LIMIT_GB) => {
    if (!active || active.loading) return
    if (!selectedDrive) { setOverlay({ kind: 'pick-drive' }); return }
    setOverlay(null)
    try {
      const drive = selectedDrive.replace(/:$/, '')[0]
      const r = await api.captureToLibrary(active.libId, drive, limitGb, '')
      patchTab(active.libId, { loading: true, dirty: true })
      onOpStart(r.dataset_id, `${drive}: → ${active.title}`)
      opText(t.capturing(drive), false)
      setInfoTarget(r.dataset_id)
    } catch (e) {
      opText(String(e), true)
    }
  }

  // ── 比对分析（勾选 2 个条目触发）──
  const runDiff = async () => {
    if (!active) return
    if (activeChecked.length !== 2) {
      opText(t.needTwo, true)
      return
    }
    try {
      const path = await ensureSaved(active)
      opText(t.diffRunning, false)
      const [a, b] = [...activeChecked].sort((x, y) => x - y)
      setOverlay({ kind: 'diff', path, indexA: a, indexB: b })
    } catch (e) {
      opText(String(e), true)
    }
  }

  // ── 时间线分析：条目右键菜单「时间演化分析」触发，分析该路径的占用演化 ──
  const runTimelineAt = async (dirPath) => {
    if (!active || active.entries.length === 0) return
    try {
      const path = await ensureSaved(active)
      opText(t.timelineRunning, false)
      const indices = active.entries.map((e) => e.index)
      setOverlay({ kind: 'timeline', path, indices, initialDirPath: dirPath })
    } catch (e) {
      opText(String(e), true)
    }
  }

  // ── 渲染 ──
  const selTab = sel ? tabs.find((tb) => tb.libId === sel.libId) : null

  return (
    <div className="workbench">
      <div className="wtabbar">
        {tabs.map((tb) => (
          <button
            key={tb.libId}
            className={tb.libId === activeId ? 'wtab on' : 'wtab'}
            onClick={() => setActiveId(tb.libId)}
          >
            {tb.title}
            {tb.loading ? ' ⏳' : ''}
          </button>
        ))}
        <button className="wtab wtab-plus" onClick={() => setOverlay({ kind: 'new' })} title={t.newLibBtn}>
          {t.newLib}
        </button>
        <button className="wtab wtab-plus" onClick={openLibrary} title={t.openLibBtn}>
          {t.openLib}
        </button>
      </div>

      {tabs.length === 0 ? (
        <div className="wb-empty">
          <h2>{t.emptyTitle}</h2>
          <p>{t.emptyDesc}</p>
          <div className="wb-empty-actions">
            <button className="act big" onClick={() => setOverlay({ kind: 'new' })}>
              {t.newLibBtn}
            </button>
            <button className="act big" onClick={openLibrary}>
              {t.openLibBtn}
            </button>
          </div>
        </div>
      ) : (
        active && (
          <div className="lib-3col">
            <div className="lib-left">
              <div className="lib-left-head">
                <span className="lib-meta" title={`${active.path} · ${t.volumeOf(active.volume_serial)}`}>
                  {t.boundDrive(active.drive)}
                  {active.dirty && t.dirty}
                </span>
                <span className="spacer" />
                <button className="mini" onClick={save} title={active.path}>
                  {t.save}
                </button>
                <button className="mini" onClick={saveAs}>
                  {t.saveAs}
                </button>
              </div>
              <div className="lib-list">
                {active.loading && active.entries.length === 0 && (
                  <div className="status">{t.firstScanHint(active.drive)}</div>
                )}
                {!active.loading && active.entries.length === 0 && (
                  <div className="status">{t.libEmpty}</div>
                )}
                {active.entries.map((e) => {
                  const isSel = sel && sel.libId === active.libId && sel.index === e.index
                  const isChk = activeChecked.includes(e.index)
                  return (
                    <div
                      key={e.index}
                      className={isSel ? 'lib-row sel' : 'lib-row'}
                      onClick={() => selectEntry(active, e)}
                    >
                      <input
                        type="checkbox"
                        checked={isChk}
                        onClick={(ev) => ev.stopPropagation()}
                        onChange={() => toggleCheck(active.libId, e.index)}
                      />
                      <span className="lib-row-main">
                        <span className="lib-row-time">{fmtTime(e.captured_at_ms)}</span>
                        <span className="lib-row-sub">
                          {e.record_count.toLocaleString()} 条 · {e.total_size ? humanSize(e.total_size) : '—'}
                          {e.note ? ` · ${e.note}` : ''}
                        </span>
                      </span>
                      <span className="lib-row-drive">{e.drive}:</span>
                    </div>
                  )
                })}
                {active.loading && active.entries.length > 0 && (
                  <div className="status">{t.scanningEntry}...</div>
                )}
              </div>
              <div className="lib-left-foot">
                <button className="act" disabled={active.loading || activeChecked.length !== 1} onClick={() => setOverlay({ kind: 'delete', tab: active, entry: active.entries.find(e => e.index === activeChecked[0]) })}>
                  {lang === 'zh' ? '删除快照' : 'Delete snapshot'}
                </button>
                <button className="act" onClick={() => captureCurrent()} disabled={active.loading}>
                  {t.capture}
                </button>
                <button className="act" onClick={runDiff} disabled={active.loading}>
                  {t.diff}
                </button>
              </div>
            </div>
            <div className="lib-content">
              {sel && sel.libId === active.libId && sel.datasetId != null ? (
                <TreeFilesPane
                  key={`${sel.libId}-${sel.index}-${sel.datasetId}`}
                  datasetId={sel.datasetId}
                  lang={lang}
                  onStatus={opText}
                  onTimeline={runTimelineAt}
                />
              ) : active.loading ? (
                <div className="wb-empty">{t.firstScanHint(active.drive)}</div>
              ) : (
                <div className="wb-empty">{t.loadHint}</div>
              )}
            </div>
          </div>
        )
      )}

      {overlay?.kind === 'new' && (
        <NewLibraryOverlay lang={lang} onConfirm={createLibrary} onClose={() => setOverlay(null)} />
      )}
      {overlay?.kind === 'pick-drive' && <ScanConfigOverlay lang={lang} onConfirm={captureCurrent} onClose={() => setOverlay(null)} />}
      {overlay?.kind === 'delete' && <div className="pie-overlay"><div className="pie-modal snap-modal" role="dialog" aria-modal="true">
        <h3>{lang === 'zh' ? '永久删除此快照？' : 'Permanently delete this snapshot?'}</h3>
        <p>{overlay.tab.title} · #{overlay.entry.index} · {fmtTime(overlay.entry.captured_at_ms)}</p>
        <button className="mini" disabled={deleting} onClick={() => setOverlay(null)}>{lang === 'zh' ? '取消' : 'Cancel'}</button>
        <button className="act" disabled={deleting} onClick={deleteEntry}>{lang === 'zh' ? '确认删除' : 'Delete'}</button>
      </div></div>}
      {overlay?.kind === 'diff' && (
        <DiffOverlay
          lang={lang}
          path={overlay.path}
          indexA={overlay.indexA}
          indexB={overlay.indexB}
          onClose={() => setOverlay(null)}
          onStatus={opText}
        />
      )}
      {overlay?.kind === 'timeline' && (
        <TimelineOverlay
          lang={lang}
          path={overlay.path}
          indices={overlay.indices}
          onClose={() => setOverlay(null)}
        />
      )}
    </div>
  )
}
