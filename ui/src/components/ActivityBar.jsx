// 左侧工具栏（Activity Bar）：工作区切换按钮 + 底部主题/语言切换。
// 工作区目前两个：MFT 扫描、快照库分析。

const I18N = {
  zh: {
    scanWs: 'MFT 扫描',
    libWs: '快照库分析',
    themeTitle: '切换白天 / 黑夜模式',
    themeBtn: (theme) => (theme === 'dark' ? '☀' : '🌙'),
    langTitle: '切换语言 / Switch language',
    langBtn: (lang) => (lang === 'zh' ? 'EN' : '中'),
  },
  en: {
    scanWs: 'MFT Scan',
    libWs: 'Snapshot Library',
    themeTitle: 'Toggle light / dark mode',
    themeBtn: (theme) => (theme === 'dark' ? '☀' : '🌙'),
    langTitle: '切换语言 / Switch language',
    langBtn: (lang) => (lang === 'zh' ? 'EN' : '中'),
  },
}

// 工作区按钮图标（16x16 线性风格，随 currentColor）
const ScanIcon = () => (
  <svg width="20" height="20" viewBox="0 0 20 20" aria-hidden="true">
    <circle cx="8.5" cy="8.5" r="5.5" fill="none" stroke="currentColor" strokeWidth="1.6" />
    <line x1="13" y1="13" x2="18" y2="18" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
  </svg>
)

const LibIcon = () => (
  <svg width="20" height="20" viewBox="0 0 20 20" aria-hidden="true">
    <rect x="3" y="3" width="14" height="3" rx="1" fill="currentColor" />
    <rect x="3" y="8.5" width="14" height="3" rx="1" fill="currentColor" opacity="0.75" />
    <rect x="3" y="14" width="14" height="3" rx="1" fill="currentColor" opacity="0.5" />
  </svg>
)

export default function ActivityBar({ lang, theme, active, onWorkspace, onToggleTheme, onToggleLang }) {
  const t = I18N[lang] || I18N.zh
  const items = [
    { id: 'scan', icon: <ScanIcon />, label: t.scanWs },
    { id: 'lib', icon: <LibIcon />, label: t.libWs },
    { id: 'mcp', icon: <span aria-hidden="true">⚙</span>, label: 'MCP' },
  ]
  return (
    <div className="activitybar">
      <div className="ab-top">
        {items.map((it) => (
          <button
            key={it.id}
            className={active === it.id ? 'ab-btn on' : 'ab-btn'}
            onClick={() => onWorkspace(it.id)}
            title={it.label}
          >
            {it.icon}
            <span className="ab-label">{it.label}</span>
          </button>
        ))}
      </div>
      <div className="ab-bottom">
        <button className="ab-btn" onClick={onToggleTheme} title={t.themeTitle}>
          <span className="ab-emoji">{t.themeBtn(theme)}</span>
        </button>
        <button className="ab-btn" onClick={onToggleLang} title={t.langTitle}>
          <span className="ab-label">{t.langBtn(lang)}</span>
        </button>
      </div>
    </div>
  )
}
