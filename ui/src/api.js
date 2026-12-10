import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

const n = (v) => Number(v)

// ── 数据集与扫描 ──
export const startScan = (drive, limitGb) => invoke('scan_start', { drive, limitGb: n(limitGb) })
export const cancelScan = (datasetId) => invoke('scan_cancel', { datasetId: n(datasetId) })
export const scanProgress = (datasetId) => invoke('scan_progress', { datasetId: n(datasetId) })
export const getDatasetInfo = (datasetId) => invoke('get_dataset_info', { datasetId: n(datasetId) })
export const releaseDataset = (datasetId) => invoke('release_dataset', { datasetId: n(datasetId) })
export const listDrives = () => invoke('list_drives')

// ── 数据集内容查询 ──
export const getRoot = (datasetId) => invoke('get_root', { datasetId: n(datasetId) })
export const getChildren = (datasetId, record, includeFiles) =>
  invoke('get_children', { datasetId: n(datasetId), record: n(record), includeFiles: !!includeFiles })
export const getTopFiles = (datasetId, record) =>
  invoke('get_top_files', { datasetId: n(datasetId), record: n(record) })
export const getChain = (datasetId, record) =>
  invoke('get_chain', { datasetId: n(datasetId), record: n(record) })
export const getVolumeStats = (datasetId) => invoke('get_volume_stats', { datasetId: n(datasetId) })
export const getDirPie = (datasetId, record) =>
  invoke('get_dir_pie', { datasetId: n(datasetId), record: n(record) })
export const getFilesPie = (datasetId, record, byExt, k) =>
  invoke('get_files_pie', { datasetId: n(datasetId), record: n(record), byExt: !!byExt, k: n(k) || 10 })

// ── 通用 ──
export const revealInExplorer = (path) => invoke('reveal_in_explorer', { path })
export const openDir = (path) => invoke('open_dir', { path })
export const exportText = (suggestedName, content) =>
  invoke('export_text', { suggestedName, content })

// ── 事件 ──
export const onScanDone = (cb) => listen('scan-done', (e) => cb(e.payload))
export const onScanError = (cb) => listen('scan-error', (e) => cb(e.payload))
export const onCaptureDone = (cb) => listen('capture-done', (e) => cb(e.payload))
export const onCaptureError = (cb) => listen('capture-error', (e) => cb(e.payload))

// ── .mfta 快照库 ──
export const snapshotDefaultPath = () => invoke('snapshot_default_path')
export const snapshotList = (path) => invoke('snapshot_list', { path })
export const openLibrary = (path) => invoke('open_library', { path })
export const newLibrary = (drive, limitGb, path, note) =>
  invoke('new_library', { drive, limitGb: n(limitGb), path, note })
export const captureToLibrary = (libId, drive, limitGb, note) =>
  invoke('capture_to_library', { libId: n(libId), drive, limitGb: n(limitGb), note })
export const saveLibrary = (libId) => invoke('save_library', { libId: n(libId) })
export const saveLibraryAs = (libId, dstPath) =>
  invoke('save_library_as', { libId: n(libId), dstPath })
export const releaseLibrary = (libId) => invoke('release_library', { libId: n(libId) })
export const deleteLibrarySnapshot = (libId, entry) => invoke('delete_library_snapshot', {
  libId, index: entry.index, capturedAtMs: entry.captured_at_ms,
})
export const libraryEntryDataset = (libId, index) =>
  invoke('library_entry_dataset', { libId: n(libId), index: n(index) })

// ── 演化分析（对库文件路径操作；未保存的会话条目参与前需先保存）──
export const diffSnapshots = (path, indexA, indexB) =>
  invoke('diff_snapshots', { path, indexA: n(indexA), indexB: n(indexB) })
export const dirDeltas = (path, indexA, indexB) =>
  invoke('dir_deltas', { path, indexA: n(indexA), indexB: n(indexB) })
export const dirTimeline = (path, dirPath, indices) =>
  invoke('dir_timeline', { path, dirPath, indices: indices.map(n) })

// ── 文件对话框 ──
export const pickSavePath = (defaultName) => invoke('pick_save_path', { defaultName })
export const pickOpenPath = () => invoke('pick_open_path')
