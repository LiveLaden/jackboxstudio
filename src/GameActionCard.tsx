import type { ReactNode } from 'react'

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
  packDetail: string
  busy: boolean
  onLoadPack: () => void
  onDefaultPack: () => void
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
 * The shared game action card used by both games: game header, quick pack
 * strip, condensed status, install mode and a single play button. Install,
 * restore and progress stay on the question pack pages.
 */
export default function GameActionCard({
  kicker,
  gameName,
  mark,
  badge,
  packName,
  packDetail,
  busy,
  onLoadPack,
  onDefaultPack,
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

      <div className="install-quick action-quick">
        <span className="install-quick-label">QUICK</span>
        <span className="install-quick-pack">
          <strong>{packName.trim() || 'Untitled question pack'}</strong>
          <small>{packDetail}</small>
        </span>
        <div className="action-quick-actions">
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
