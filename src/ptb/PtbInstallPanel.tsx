import { useEffect, useState } from 'react'
import PtbMark from './PtbMark'
import { POOL_META, PTB_KINDS } from './types'
import type { PtbInstallStatus } from './types'

/** Payload of the `ptb-install-progress` Tauri event. */
export type PtbProgress = {
  stage: string
  current: number
  total: number
}

type Props = {
  mode: 'append' | 'replace'
  fullCoverage: boolean
  game: PtbInstallStatus | null
  gameError: string
  checking: boolean
  busy: boolean
  installing: boolean
  /** Latest backend progress event, or null until one arrives. */
  progress?: PtbProgress | null
  issueCount: number
  installReady: boolean
  onChooseGame: () => void
  onInstall: () => void
  onRestore: () => void
  onPlay: () => void
}

/**
 * Timed approximation used until the backend sends its first progress event,
 * or when running outside Tauri where no events arrive.
 */
const INSTALL_STAGES = [
  'Generating voice lines…',
  'Backing up pool files…',
  'Writing prompts…',
] as const

const STAGE_SECONDS = 3

/** Stages without a meaningful count keep the sliding indeterminate bar. */
const INDETERMINATE_STAGES = new Set(['load-voice', 'finalize'])

function progressLabel({ stage, current, total }: PtbProgress): string {
  const count = total > 1 ? ` (${Math.min(current, total)}/${total})` : ''
  switch (stage) {
    case 'load-voice':
      return 'Loading the voice…'
    case 'synthesize':
      return `Generating voice lines${count}…`
    case 'backup':
      return 'Backing up pool files…'
    case 'artifacts':
      return `Writing prompts${count}…`
    case 'indexes':
      return 'Updating pool indexes…'
    case 'finalize':
      return 'Finishing up…'
    default:
      return 'Installing…'
  }
}

function InstallProgress({ progress }: { progress?: PtbProgress | null }) {
  const [seconds, setSeconds] = useState(0)

  useEffect(() => {
    const timer = window.setInterval(() => setSeconds((value) => value + 1), 1000)
    return () => window.clearInterval(timer)
  }, [])

  if (progress) {
    const label = progressLabel(progress)
    const determinate =
      !INDETERMINATE_STAGES.has(progress.stage) && progress.total > 0
    const current = Math.min(progress.current, progress.total)
    const percent = determinate ? Math.round((current / progress.total) * 100) : 0
    return (
      <div className="ptb-progress" aria-busy="true">
        <div className="ptb-progress-head">
          <span className="ptb-progress-label">{label}</span>
          <span className="ptb-progress-step">{seconds}s</span>
        </div>
        <div
          className="ptb-progress-track"
          role="progressbar"
          aria-label={label}
          aria-valuemin={determinate ? 0 : undefined}
          aria-valuemax={determinate ? progress.total : undefined}
          aria-valuenow={determinate ? current : undefined}
        >
          {determinate ? (
            <span
              className="ptb-progress-fill"
              style={{ width: `${percent}%`, animation: 'none' }}
            />
          ) : (
            <span className="ptb-progress-fill" />
          )}
        </div>
        <div className="ptb-progress-note">
          Keep the launcher open while the game files are written.
        </div>
      </div>
    )
  }

  const stage = Math.min(Math.floor(seconds / STAGE_SECONDS), INSTALL_STAGES.length - 1)
  const label = INSTALL_STAGES[stage]
  return (
    <div className="ptb-progress" aria-busy="true">
      <div className="ptb-progress-head">
        <span className="ptb-progress-label">{label}</span>
        <span className="ptb-progress-step">
          {seconds}s · {stage + 1}/{INSTALL_STAGES.length}
        </span>
      </div>
      <div className="ptb-progress-track" role="progressbar" aria-label={label}>
        <span className="ptb-progress-fill" />
      </div>
      <div className="ptb-progress-note">Keep the launcher open while the game files are written.</div>
    </div>
  )
}

export default function PtbInstallPanel({
  mode,
  fullCoverage,
  game,
  gameError,
  checking,
  busy,
  installing,
  progress,
  issueCount,
  installReady,
  onChooseGame,
  onInstall,
  onRestore,
  onPlay,
}: Props) {
  const totalInGame = game
    ? PTB_KINDS.reduce((total, kind) => total + game.perTypeCounts[kind], 0)
    : 0
  const canRestore = !!game && (game.installed || game.needsAttention || game.backupAvailable)
  const statusTitle = checking
    ? 'Checking for the game…'
    : !game
      ? 'Game folder not selected'
      : game.needsAttention
        ? 'Needs attention'
        : game.installed
          ? `${game.packName ?? 'Custom pack'} applied`
          : 'Game found'

  return (
    <div className="rail-section install-panel ptb-install-panel">
      <div className="rail-kicker">READY TO PLAY?</div>
      <h3>Install into your game</h3>
      <p>
        {mode === 'replace'
          ? 'Recommended. Your prompts replace the covered pools; vanilla prompts return when you Restore.'
          : 'Your prompts are added to the built-in pools and the vanilla prompts stay.'}
      </p>

      <div className="install-detection">
        <span className="detection-icon ptb-detection-icon">
          <PtbMark />
        </span>
        <span>
          <strong>{statusTitle}</strong>
          <small>
            {game
              ? `${totalInGame.toLocaleString()} prompts in the game · ${game.customCount} custom`
              : gameError || 'Choose The Jackbox Party Pack 6 folder'}
          </small>
        </span>
        {game && <span className="detection-check">✓</span>}
      </div>

      {game && (
        <>
          <div className="ptb-pool-counts" aria-label="Prompts in the game by pool">
            {PTB_KINDS.map((kind) => (
              <div className="ptb-pool-count" key={kind}>
                <span className="ptb-pool-count-label">
                  <span className="ptb-pool-dot" data-kind={kind} aria-hidden="true" />
                  {POOL_META[kind].label}
                </span>
                <strong>{game.perTypeCounts[kind].toLocaleString()}</strong>
              </div>
            ))}
            <div className="ptb-pool-count custom">
              <span className="ptb-pool-count-label">Custom</span>
              <strong>{game.customCount.toLocaleString()}</strong>
            </div>
          </div>
          <div className="ptb-game-path" title={game.gameRoot}>
            {game.gameRoot}
          </div>
        </>
      )}

      {game?.needsAttention && (
        <div className="install-lock-note">
          {game.warnings[0] ??
            'This install needs attention. Review the backup before changing game files.'}
        </div>
      )}
      {game && !game.needsAttention && game.warnings.length > 0 && (
        <div className="ptb-warning">{game.warnings[0]}</div>
      )}
      {issueCount > 0 && (
        <div className="ptb-issue-note">
          {issueCount} issue{issueCount === 1 ? '' : 's'} to fix before install
        </div>
      )}

      <button
        className="button button-install"
        disabled={!installReady || !game || game.needsAttention || issueCount > 0 || busy}
        onClick={onInstall}
      >
        {busy ? 'Working…' : game?.installed ? 'Re-apply prompts' : 'Install prompts'} <span>→</span>
      </button>
      {installing && <InstallProgress progress={progress} />}
      {!installReady && (
        <div className="install-lock-note">
          Install is locked while the Push the Button prompt pipeline is verified in-game.
        </div>
      )}

      <button className="button button-quiet ptb-play" onClick={onPlay} disabled={busy}>
        <span className="button-glyph">▶</span> Play Push the Button
      </button>

      {canRestore && (
        <button className="text-button rail-link" onClick={onRestore} disabled={busy}>
          Restore original files
        </button>
      )}
      <button className="text-button rail-link" onClick={onChooseGame} disabled={busy}>
        {game ? 'Change game folder' : 'Choose game folder'}
      </button>

      <div className="ptb-caveats" aria-label="How install works">
        {mode === 'replace' ? (
          <div className="ptb-caveat">
            <strong>Replace pool.</strong> Recommended. Your prompts become the covered pools;
            the vanilla prompts return when you Restore.
          </div>
        ) : (
          <div className="ptb-caveat">
            <strong>Append.</strong> Your prompts join the built-in pools; the vanilla prompts
            stay.
          </div>
        )}
        <div className="ptb-caveat">
          <strong>Backed up.</strong> The four pool index files are copied before anything changes.
        </div>
        {mode === 'replace' && fullCoverage ? (
          <div className="ptb-caveat">
            <strong>No mixing.</strong> Covered pools now use only your prompts.
          </div>
        ) : (
          <div className="ptb-caveat">
            <strong>No guarantees.</strong> Your prompts may not appear in every game — the game
            picks from all unseen prompts.
          </div>
        )}
      </div>
    </div>
  )
}
