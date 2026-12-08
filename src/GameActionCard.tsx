import { useEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import type { RecentPack } from './recentPacks'

/** One condensed status line inside the action card. */
export type ActionStatus = {
  done: boolean
  title: string
  detail: string
}

export type InstallMode = 'replace' | 'append'

type GameActionCardProps = {
  /** Small line above the game name, e.g. the party pack. */
  kicker: string
  gameName: string
  /** Game mark shown in the header tile. */
  mark: ReactNode
  badge: { label: string; on: boolean }
  packName: string
  /** The current draft's package ID, matched against recent entries to show the selection. */
  packId: string
  packDetail: string
  busy: boolean
  onLoadPack: () => void
  onDefaultPack: () => void
  /** Saved/loaded packs for this game, newest first. Empty hides the picker. */
  recentPacks: RecentPack[]
  /** Loads a recent pack from the path it was remembered at. */
  onLoadRecentPack: (path: string) => void
  status: ActionStatus[]
  /** Shown as a small link when no game folder is connected yet. */
  onChooseGame?: () => void
  mode: InstallMode
  onModeChange: (mode: InstallMode) => void
  replaceLabel: string
  appendLabel: string
  modeHint: string
  /** Optional extra section rendered above the install mode, such as game mods. */
  mods?: ReactNode
  playLabel: string
  onPlay: () => void
}

/**
 * The shared game action card used by both games: game header, a pack picker,
 * condensed status, install mode and a single play button. Install, restore
 * and progress stay on the question pack pages.
 */
export default function GameActionCard({
  kicker,
  gameName,
  mark,
  badge,
  packName,
  packId,
  packDetail,
  busy,
  onLoadPack,
  onDefaultPack,
  recentPacks,
  onLoadRecentPack,
  status,
  onChooseGame,
  mode,
  onModeChange,
  replaceLabel,
  appendLabel,
  modeHint,
  mods,
  playLabel,
  onPlay,
}: GameActionCardProps) {
  const [recentOpen, setRecentOpen] = useState(false)
  const recentRoot = useRef<HTMLDivElement | null>(null)

  // Close the recents popover on an outside click or Escape, like the voice picker.
  useEffect(() => {
    if (!recentOpen) return
    const onPointerDown = (event: PointerEvent) => {
      if (recentRoot.current && !recentRoot.current.contains(event.target as Node)) {
        setRecentOpen(false)
      }
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setRecentOpen(false)
    }
    window.addEventListener('pointerdown', onPointerDown)
    window.addEventListener('keydown', onKeyDown)
    return () => {
      window.removeEventListener('pointerdown', onPointerDown)
      window.removeEventListener('keydown', onKeyDown)
    }
  }, [recentOpen])

  // The picker only exists when there is something to show.
  const hasRecents = recentPacks.length > 0
  // A path-less entry is the restored or default draft; only keep it while it
  // is the current selection, so it never becomes a dead menu row.
  const visibleRecents = recentPacks.filter(
    (entry) => entry.path.length > 0 || entry.packId === packId,
  )

  function chooseRecent(entry: RecentPack) {
    setRecentOpen(false)
    if (entry.packId === packId || !entry.path) return
    onLoadRecentPack(entry.path)
  }

  return (
    <section className="install-card action-card">
      <div className="install-card-header">
        <div className="game-tile">{mark}</div>
        <div className="install-title">
          <div className="install-card-kicker">{kicker}</div>
          <h2>{gameName}</h2>
        </div>
        <span className={badge.on ? 'installed-badge' : 'installed-badge not-installed'}>
          {badge.label}
        </span>
      </div>

      <div className="action-packs">
        <div className="action-packs-head">
          <span className="path-label">PACK</span>
          <div className="action-packs-actions">
            <button
              className="button button-quiet action-quick-button"
              onClick={onLoadPack}
              disabled={busy}
            >
              Load pack
            </button>
            <button
              className="button button-quiet action-quick-button"
              onClick={onDefaultPack}
              disabled={busy}
            >
              Default pack
            </button>
          </div>
        </div>

        {hasRecents ? (
          <div className="pack-picker" ref={recentRoot}>
            <button
              type="button"
              className="pack-picker-trigger"
              onClick={() => setRecentOpen((open) => !open)}
              disabled={busy}
              aria-haspopup="listbox"
              aria-expanded={recentOpen}
              aria-label="Choose a pack"
            >
              <span className="pack-picker-current">
                <strong>{packName.trim() || 'Untitled question pack'}</strong>
                <small>{packDetail}</small>
              </span>
              <span className="pack-picker-caret" aria-hidden="true">▾</span>
            </button>
            {recentOpen && (
              <div className="pack-picker-menu">
                <div className="pack-picker-head">Packs</div>
                <div className="pack-picker-list" role="listbox" aria-label="Packs">
                  {visibleRecents.map((entry) => {
                    const selected = entry.packId === packId
                    return (
                      <button
                        key={entry.packId || entry.path}
                        type="button"
                        role="option"
                        aria-selected={selected}
                        className={`pack-picker-option${selected ? ' is-selected' : ''}`}
                        title={entry.path || undefined}
                        onClick={() => chooseRecent(entry)}
                      >
                        <span className="pack-picker-option-name">
                          {entry.name.trim() || 'Untitled pack'}
                        </span>
                        {selected && (
                          <span className="pack-picker-check" aria-hidden="true">✓</span>
                        )}
                      </button>
                    )
                  })}
                </div>
              </div>
            )}
          </div>
        ) : (
          <div className="pack-picker-static">
            <strong>{packName.trim() || 'Untitled question pack'}</strong>
            <small>{packDetail}</small>
          </div>
        )}
      </div>

      <div className="install-state action-state">
        {status.map((item) => (
          <div className="state-item" key={item.title}>
            <span className={item.done ? 'state-check' : 'state-idle'}>
              {item.done ? '✓' : '—'}
            </span>
            <span>
              <strong>{item.title}</strong>
              <small>{item.detail}</small>
            </span>
          </div>
        ))}
        {onChooseGame && (
          <button className="text-button action-choose-game" onClick={onChooseGame} disabled={busy}>
            Choose game folder
          </button>
        )}
      </div>

      {mods && (
        <div className="action-mods">
          <div className="action-mods-label path-label">MODS</div>
          {mods}
        </div>
      )}

      <div className="action-mode">
        <div className="action-mode-head">
          <span className="path-label">INSTALL MODE</span>
          <div className="install-mode-switch" role="group" aria-label="Install mode">
            <button
              type="button"
              className="install-mode-option"
              aria-pressed={mode === 'replace'}
              onClick={() => onModeChange('replace')}
              disabled={busy}
            >
              {replaceLabel}
            </button>
            <button
              type="button"
              className="install-mode-option"
              aria-pressed={mode === 'append'}
              onClick={() => onModeChange('append')}
              disabled={busy}
            >
              {appendLabel}
            </button>
          </div>
        </div>
        <div className="action-mode-hint">{modeHint}</div>
      </div>

      <div className="action-play-row">
        <button className="button button-primary action-play" onClick={onPlay} disabled={busy}>
          <span className="button-glyph">▶</span> {playLabel}
        </button>
      </div>
    </section>
  )
}
