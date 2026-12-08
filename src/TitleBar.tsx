import { useEffect, useState } from 'react'
import { isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'

function MinimizeGlyph() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true" focusable="false">
      <path d="M4.5 10.75h7" />
    </svg>
  )
}

function MaximizeGlyph({ restored }: { restored: boolean }) {
  if (restored) {
    return (
      <svg viewBox="0 0 16 16" aria-hidden="true" focusable="false">
        <path d="M6.5 4.5h4a1 1 0 0 1 1 1v4" />
        <rect x="4.5" y="6.5" width="5" height="5" rx="0.9" />
      </svg>
    )
  }
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true" focusable="false">
      <rect x="4.75" y="4.75" width="6.5" height="6.5" rx="1" />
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
  const [maximized, setMaximized] = useState(false)

  useEffect(() => {
    if (!isTauri()) return
    const appWindow = getCurrentWindow()
    let disposed = false
    const syncMaximized = () => {
      void appWindow.isMaximized().then((value) => {
        if (!disposed) setMaximized(value)
      })
    }
    syncMaximized()
    const unlisten = appWindow.onResized(syncMaximized)
    return () => {
      disposed = true
      void unlisten.then((off) => off())
    }
  }, [])

  function minimize() {
    if (isTauri()) void getCurrentWindow().minimize()
  }

  function toggleMaximize() {
    if (isTauri()) void getCurrentWindow().toggleMaximize()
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
          className="titlebar-btn"
          type="button"
          aria-label={maximized ? 'Restore' : 'Maximize'}
          title={maximized ? 'Restore' : 'Maximize'}
          onClick={toggleMaximize}
        >
          <MaximizeGlyph restored={maximized} />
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
