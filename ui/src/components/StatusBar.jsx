// 底部状态栏：左侧 = 活动操作的进度条 + 最近一条操作状态文本；右侧 = 当前装载 MFT 的基本信息。
// props:
//   ops    [{ id, label, progress: { bytes_scanned, total_bytes, records, valid } }]
//   status { text, isError }  最近完成/出错的操作文本
//   info   string             右侧信息（盘符/记录数/卷信息），空串则显示占位提示

const I18N = {
  zh: {
    progress: (mb, rec, valid) => `已读 ${mb} MB · 记录 ${rec} · 有效 ${valid}`,
    noInfo: '未装载数据集',
  },
  en: {
    progress: (mb, rec, valid) => `Read ${mb} MB · records ${rec} · valid ${valid}`,
    noInfo: 'No dataset loaded',
  },
}

export default function StatusBar({ lang, ops, status, info }) {
  const t = I18N[lang] || I18N.zh
  return (
    <div className="statusbar">
      <div className="sb-left">
        {ops.map((op) => {
          const p = op.progress
          return (
            <span key={op.id} className="sb-op" title={op.label}>
              <progress value={p?.bytes_scanned || 0} max={p?.total_bytes || 1} />
              <span className="sb-op-label">{op.label}</span>
              {p && (
                <span className="sb-op-text">
                  {t.progress(
                    (p.bytes_scanned / 1048576).toFixed(0),
                    Number(p.records || 0).toLocaleString(),
                    Number(p.valid || 0).toLocaleString()
                  )}
                </span>
              )}
            </span>
          )
        })}
        {status?.text && (
          <span className={status.isError ? 'sb-text error' : 'sb-text'} title={status.text}>
            {status.text}
          </span>
        )}
      </div>
      <div className="sb-right" title={info || t.noInfo}>
        {info || t.noInfo}
      </div>
    </div>
  )
}
