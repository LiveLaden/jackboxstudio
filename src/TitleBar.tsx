import { isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'

function MinimizeGlyph() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true" focusable="false">
      <path d="M4.5 10.75h7" />
    </svg>
  )
}

function CloseGlyph() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true" focusable="false">
      <path d="m4.75 4.75 6.5 6.5m0-6.5-6.5 6.5" />
    </svg>
  )
}

function TitleBar() {
  function minimize() {
    if (isTauri()) void getCurrentWindow().minimize()
  }

  function close() {
    if (isTauri()) void getCurrentWindow().close()
  }

  return (
    <header className="titlebar" data-tauri-drag-region>
      <div className="titlebar-brand" data-tauri-drag-region>
        <span className="titlebar-mark" aria-hidden="true" data-tauri-drag-region>
          <span />
          <span />
          <span />
        </span>
        <div className="titlebar-titles" data-tauri-drag-region>
          <span className="titlebar-title" data-tauri-drag-region>Jackbox Studio</span>
          <span className="titlebar-subtitle" data-tauri-drag-region>Jackbox Mod Workshop</span>
        </div>
      </div>
      <div className="titlebar-drag" data-tauri-drag-region aria-hidden="true" />
      <div className="titlebar-controls">
        <button
          className="titlebar-btn"
          type="button"
          aria-label="Minimize"
          title="Minimize"
          onClick={minimize}
        >
          <MinimizeGlyph />
        </button>
        <button
          className="titlebar-btn titlebar-close"
          type="button"
          aria-label="Close"
          title="Close"
          onClick={close}
        >
          <CloseGlyph />
        </button>
      </div>
    </header>
  )
}

export default TitleBar
