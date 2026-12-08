import type { ReactNode } from 'react'
import type { RecentPack } from './recentPacks'

export type InstallMode = 'replace' | 'append'

type GameActionCardProps = {
  /** Small line above the game name, e.g. the party pack. */
  kicker: string
  gameName: string
  /** Game mark shown in the header tile. */
  mark: ReactNode
  badge: { label: string; on: boolean }
  /** The current draft's package ID, matched against recent entries to show the selection. */
  packId: string
  busy: boolean
  onLoadPack: () => void
  onDefaultPack: () => void
  /** Saved/loaded packs for this game, newest first. Empty hides the picker. */
  recentPacks: RecentPack[]
  /** Loads a recent pack from the path it was remembered at. */
  onLoadRecentPack: (path: string) => void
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
 * install mode and a single play button. Install, restore and progress stay on
 * the question pack pages.
 */
export default function GameActionCard({
  kicker,
  gameName,
  mark,
  badge,
  packId,
  busy,
  onLoadPack,
  onDefaultPack,
  recentPacks,
  onLoadRecentPack,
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
  // A path-less entry is the restored or default draft; only keep it while it
  // is the current selection, so it never becomes a dead card.
  const visibleRecents = recentPacks.filter(
    (entry) => entry.path.length > 0 || entry.packId === packId,
  )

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

      <div className="action-setup">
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

          {visibleRecents.length > 0 && (
            <div className="pack-cards" aria-label="Packs">
              {visibleRecents.map((entry) => {
                const selected = entry.packId === packId
                return (
                  <button
                    key={entry.packId || entry.path}
                    type="button"
                    aria-pressed={selected}
                    className={`pack-card${selected ? ' is-selected' : ''}`}
                    title={entry.path || undefined}
                    disabled={busy}
                    onClick={() => {
                      if (!selected && entry.path) onLoadRecentPack(entry.path)
                    }}
                  >
                    <span className="pack-card-copy">
                      <span className="pack-card-name">
                        {entry.name.trim() || 'Untitled pack'}
                      </span>
                      {typeof entry.count === 'number' && (
                        <span className="pack-card-count">
                          {entry.count} {entry.count === 1 ? 'prompt' : 'prompts'}
                        </span>
                      )}
                    </span>
                    {selected && (
                      <span className="pack-card-check" aria-hidden="true">✓</span>
                    )}
                  </button>
                )
              })}
            </div>
          )}

          {onChooseGame && (
            <button className="text-button action-choose-game" onClick={onChooseGame} disabled={busy}>
              Choose game folder
            </button>
          )}
        </div>

        <div className="action-mode">
          <div className="action-mode-head">
            <span className="path-label">INSTALL MODE</span>
          </div>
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
          <div className="action-mode-hint">{modeHint}</div>
        </div>
      </div>

      {mods && (
        <div className="action-mods">
          <div className="action-mods-label path-label">MODS</div>
          {mods}
        </div>
      )}

      <div className="action-play-row">
        <button className="button button-primary action-play" onClick={onPlay} disabled={busy}>
          <span className="button-glyph">▶</span> {playLabel}
        </button>
      </div>
    </section>
  )
}
