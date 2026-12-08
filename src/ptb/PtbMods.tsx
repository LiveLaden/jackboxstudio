import { useEffect, useState } from 'react'
import { invoke, isTauri } from '@tauri-apps/api/core'
import type { PtbInstallStatus } from './types'
import './ptb.css'

/** Player counts the Push the Button timer supports, matching the backend. */
const PLAYER_COUNTS = [4, 5, 6, 7, 8, 9, 10] as const
const MIN_MINUTES = 1
const MAX_MINUTES = 60

type TimerMap = Record<string, number>

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

/** One draft row per supported player count; missing game values stay empty. */
function draftFrom(timer: TimerMap): Record<string, string> {
  const draft: Record<string, string> = {}
  for (const players of PLAYER_COUNTS) {
    const value = timer[String(players)]
    draft[String(players)] = value === undefined ? '' : String(value)
  }
  return draft
}

function timerIssue(players: number, raw: string): string | null {
  if (!raw.trim()) return null
  const value = Number(raw)
  if (!Number.isInteger(value)) return `${players} players needs whole minutes.`
  if (value < MIN_MINUTES || value > MAX_MINUTES) {
    return `${players} players must be ${MIN_MINUTES}–${MAX_MINUTES} minutes.`
  }
  return null
}

/**
 * Quick, reversible game tweaks: skip the pack intro, change the Push the
 * Button round timer, and switch TMP2's extended timers. Every write is backed
 * up by the launcher; this page only drives the mods commands.
 */
export default function PtbMods() {
  const desktop = isTauri()
  const [notice, setNotice] = useState('')
  const [busy, setBusy] = useState(false)

  const [checking, setChecking] = useState(desktop)
  const [gameRoot, setGameRoot] = useState<string | null>(null)
  const [gameError, setGameError] = useState('')

  const [introSkip, setIntroSkip] = useState<boolean | null>(null)
  const [introError, setIntroError] = useState('')

  const [timerLoaded, setTimerLoaded] = useState<TimerMap | null>(null)
  const [timerDraft, setTimerDraft] = useState<Record<string, string>>({})
  const [timerBackup, setTimerBackup] = useState(false)
  const [timerError, setTimerError] = useState('')

  const [tmp2Extended, setTmp2Extended] = useState<boolean | null>(null)
  const [tmp2Backup, setTmp2Backup] = useState(false)
  const [tmp2Error, setTmp2Error] = useState('')

  useEffect(() => {
    if (!notice) return
    const timer = window.setTimeout(() => setNotice(''), 4000)
    return () => window.clearTimeout(timer)
  }, [notice])

  // Find the PTB install once; the mods commands need its game root.
  useEffect(() => {
    if (!desktop) return
    let disposed = false
    void invoke<PtbInstallStatus | null>('detect_ptb_install')
      .then((status) => {
        if (disposed) return
        setGameRoot(status?.gameRoot ?? null)
        setGameError('')
      })
      .catch((error) => {
        if (disposed) return
        setGameRoot(null)
        setGameError(errorMessage(error))
      })
      .finally(() => {
        if (!disposed) setChecking(false)
      })
    return () => {
      disposed = true
    }
  }, [desktop])

  // Intro and timer state belong to the detected install.
  useEffect(() => {
    if (!gameRoot) return
    let disposed = false
    void invoke<boolean>('mods_intro_skip_active', { path: gameRoot })
      .then((active) => {
        if (!disposed) setIntroSkip(active)
      })
      .catch((error) => {
        if (disposed) return
        setIntroError(errorMessage(error))
      })
    void invoke<TimerMap>('mods_ptb_timer', { path: gameRoot })
      .then((timer) => {
        if (disposed) return
        setTimerLoaded(timer)
        setTimerDraft(draftFrom(timer))
      })
      .catch((error) => {
        if (disposed) return
        setTimerLoaded(null)
        setTimerError(errorMessage(error))
      })
    void invoke<boolean>('mods_ptb_timer_backup_available', { path: gameRoot })
      .then((available) => {
        if (!disposed) setTimerBackup(available)
      })
      .catch(() => {
        if (!disposed) setTimerBackup(false)
      })
    return () => {
      disposed = true
    }
  }, [gameRoot])

  // TMP2 reads its save data through the backend, which resolves the prefix itself.
  useEffect(() => {
    if (!desktop) return
    let disposed = false
    void invoke<boolean>('mods_tmp2_extended_timers')
      .then((enabled) => {
        if (disposed) return
        setTmp2Extended(enabled)
        setTmp2Error('')
      })
      .catch((error) => {
        if (!disposed) setTmp2Error(errorMessage(error))
      })
    void invoke<boolean>('mods_tmp2_timer_backup_available')
      .then((available) => {
        if (!disposed) setTmp2Backup(available)
      })
      .catch(() => {
        if (!disposed) setTmp2Backup(false)
      })
    return () => {
      disposed = true
    }
  }, [desktop])

  const gameReady = !!gameRoot
  const introState = !gameReady
    ? checking
      ? 'Checking…'
      : 'No game'
    : introError
      ? 'Unavailable'
      : introSkip === null
        ? 'Reading…'
        : introSkip
          ? 'Skipped'
          : 'Plays'
  const tmp2State = !desktop
    ? 'Desktop only'
    : tmp2Extended === null
      ? tmp2Error
        ? 'Unavailable'
        : 'Reading…'
      : tmp2Extended
        ? 'On'
        : 'Off'

  const timerIssues = PLAYER_COUNTS.flatMap((players) => {
    const issue = timerIssue(players, timerDraft[String(players)] ?? '')
    return issue ? [issue] : []
  })

  /** Only rows that parse and differ from the loaded file are written. */
  const timerChanges = PLAYER_COUNTS.flatMap((players) => {
    const key = String(players)
    const raw = timerDraft[key]?.trim() ?? ''
    if (!raw) return []
    const value = Number(raw)
    if (!Number.isInteger(value) || value < MIN_MINUTES || value > MAX_MINUTES) return []
    const from = timerLoaded?.[key]
    return value === from ? [] : [{ players, from, to: value }]
  })

  const canSaveTimer =
    gameReady &&
    !busy &&
    timerLoaded !== null &&
    timerIssues.length === 0 &&
    timerChanges.length > 0
  const activeTweaks =
    (introSkip === true ? 1 : 0) + (timerBackup ? 1 : 0) + (tmp2Extended === true ? 1 : 0)

  async function toggleIntro() {
    if (!gameRoot || introSkip === null) return
    const next = !introSkip
    const confirmed = window.confirm(
      next
        ? 'Skip the pack intro video?\n\nThis renames videos/developerintro.usm so the game skips it. The file is not deleted; turn this off to bring it back.'
        : 'Play the pack intro again?\n\nThis renames the intro video back to videos/developerintro.usm.',
    )
    if (!confirmed) return
    setBusy(true)
    try {
      await invoke('mods_set_intro_skip', { path: gameRoot, skipped: next })
      const active = await invoke<boolean>('mods_intro_skip_active', { path: gameRoot })
      setIntroSkip(active)
      setIntroError('')
      setNotice(active ? 'Intro video skipped.' : 'Intro video restored.')
    } catch (error) {
      setNotice(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  async function saveTimer() {
    if (!gameRoot || !timerLoaded) return
    if (timerIssues.length) {
      setNotice(timerIssues[0])
      return
    }
    if (!timerChanges.length) return
    const summary = timerChanges
      .map(({ players, from, to }) => `${players} players: ${from ?? 'unset'} → ${to} min`)
      .join('\n')
    const confirmed = window.confirm(
      `Save the Push the Button round timer?\n\n${summary}\n\nThe original file is backed up first. Close Push the Button before continuing.`,
    )
    if (!confirmed) return
    const timer: TimerMap = {}
    for (const change of timerChanges) timer[String(change.players)] = change.to
    setBusy(true)
    try {
      await invoke('mods_set_ptb_timer', { path: gameRoot, timer })
      const [loaded, backup] = await Promise.all([
        invoke<TimerMap>('mods_ptb_timer', { path: gameRoot }),
        invoke<boolean>('mods_ptb_timer_backup_available', { path: gameRoot }),
      ])
      setTimerLoaded(loaded)
      setTimerDraft(draftFrom(loaded))
      setTimerBackup(backup)
      setTimerError('')
      setNotice('Round timer saved. Restore original brings the game values back.')
    } catch (error) {
      setNotice(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  async function restoreTimer() {
    if (!gameRoot) return
    const confirmed = window.confirm(
      'Restore the original Push the Button round timer?\n\nThe launcher checks its backup before writing it back.',
    )
    if (!confirmed) return
    setBusy(true)
    try {
      await invoke('mods_restore_ptb_timer', { path: gameRoot })
      const [loaded, backup] = await Promise.all([
        invoke<TimerMap>('mods_ptb_timer', { path: gameRoot }),
        invoke<boolean>('mods_ptb_timer_backup_available', { path: gameRoot }),
      ])
      setTimerLoaded(loaded)
      setTimerDraft(draftFrom(loaded))
      setTimerBackup(backup)
      setTimerError('')
      setNotice('Original round timer restored.')
    } catch (error) {
      setNotice(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  async function toggleTmp2() {
    if (tmp2Extended === null) return
    const next = !tmp2Extended
    setBusy(true)
    try {
      await invoke('mods_set_tmp2_extended_timers', { enabled: next })
      const [enabled, backup] = await Promise.all([
        invoke<boolean>('mods_tmp2_extended_timers'),
        invoke<boolean>('mods_tmp2_timer_backup_available'),
      ])
      setTmp2Extended(enabled)
      setTmp2Backup(backup)
      setTmp2Error('')
      setNotice(
        enabled
          ? 'Extended timers on. The game uses its longer values.'
          : 'Extended timers off. The game uses its normal values.',
      )
    } catch (error) {
      setNotice(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  async function restoreTmp2() {
    const confirmed = window.confirm(
      'Restore the original TMP2 save file?\n\nThe launcher checks its backup before writing it back.',
    )
    if (!confirmed) return
    setBusy(true)
    try {
      await invoke('mods_restore_tmp2_extended_timers')
      const [enabled, backup] = await Promise.all([
        invoke<boolean>('mods_tmp2_extended_timers'),
        invoke<boolean>('mods_tmp2_timer_backup_available'),
      ])
      setTmp2Extended(enabled)
      setTmp2Backup(backup)
      setTmp2Error('')
      setNotice('Original TMP2 save data restored.')
    } catch (error) {
      setNotice(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  async function playGame() {
    setBusy(true)
    try {
      await invoke('launch_ptb')
      setNotice('Opening Push the Button…')
    } catch (error) {
      setNotice(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      <header className="topbar">
        <div className="breadcrumbs">
          <span>PUSH THE BUTTON</span>
          <span className="crumb-slash">/</span>
          <strong>MODS</strong>
        </div>
        <div className="topbar-actions">
          <button
            className="button button-primary"
            onClick={() => void playGame()}
            disabled={busy || !desktop}
            title={desktop ? 'Launch Push the Button' : 'Available in the desktop launcher'}
          >
            <span className="button-glyph">▶</span>
            Play Push the Button
          </button>
        </div>
      </header>

      <div className="workspace ptb-workspace">
        <section className="content-column">
          <div className="page-heading">
            <div>
              <div className="eyebrow">
                <span className="eyebrow-line" /> QUICK SWITCHES
              </div>
              <h1>
                Mods.
                <br />
                <em>Small dials, big night.</em>
              </h1>
              <p className="page-description">
                Quick settings for Push the Button and Trivia Murder Party 2. Every change is
                backed up and reversible.
              </p>
            </div>
            <div className="pack-stat">
              <span className="stat-number">
                {String(activeTweaks).padStart(2, '0')}
              </span>
              <span className="stat-label">ACTIVE TWEAKS</span>
            </div>
          </div>

          <div className="ptb-mods-stack">
            <section className="ptb-mods-panel" aria-labelledby="ptb-mod-intro-title">
              <div className="ptb-mods-head">
                <div>
                  <span className="ptb-mods-kicker">PACK STARTUP</span>
                  <h2 className="ptb-mod-card-title" id="ptb-mod-intro-title">
                    Startup intro
                  </h2>
                </div>
                <span className="ptb-mods-note" data-on={introSkip === true}>
                  {introState}
                </span>
              </div>
              <p className="ptb-mod-card-copy">
                Skip the pack intro video. The launcher renames the intro file instead of
                deleting it, so turning this off brings it back.
              </p>
              <div className="ptb-mod-control">
                <button
                  type="button"
                  role="switch"
                  className="ptb-switch"
                  aria-checked={introSkip === true}
                  onClick={() => void toggleIntro()}
                  disabled={!gameReady || introSkip === null || busy}
                >
                  <span className="ptb-switch-track" aria-hidden="true">
                    <span className="ptb-switch-thumb" />
                  </span>
                  <span className="ptb-switch-copy">
                    <span className="ptb-switch-label">Skip the pack intro video</span>
                    <span className="ptb-switch-detail">
                      Reversible: the intro file is renamed, never deleted
                    </span>
                  </span>
                  <span className="ptb-switch-state">
                    {introSkip === null ? '–' : introSkip ? 'ON' : 'OFF'}
                  </span>
                </button>
              </div>
              {!gameReady && (
                <div className="ptb-mod-hint">
                  {checking
                    ? 'Looking for the game install…'
                    : desktop
                      ? 'Connect the game install first'
                      : 'Available in the desktop launcher'}
                </div>
              )}
              {introError && <div className="ptb-mod-error">{introError}</div>}
            </section>

            <section className="ptb-mods-panel" aria-labelledby="ptb-mod-timer-title">
              <div className="ptb-mods-head">
                <div>
                  <span className="ptb-mods-kicker">PUSH THE BUTTON</span>
                  <h2 className="ptb-mod-card-title" id="ptb-mod-timer-title">
                    Round timer
                  </h2>
                </div>
                <span
                  className="ptb-mods-note"
                  data-on={timerChanges.length === 0 && timerBackup}
                  data-tone={timerChanges.length ? 'changed' : undefined}
                >
                  {!gameReady
                    ? checking
                      ? 'Checking…'
                      : 'No game'
                    : timerLoaded === null
                      ? timerError
                        ? 'Unavailable'
                        : 'Reading…'
                      : timerChanges.length
                        ? `${timerChanges.length} unsaved`
                        : timerBackup
                          ? 'Modified'
                          : 'Game values'}
                </span>
              </div>
              <p className="ptb-mod-card-copy">
                Minutes per round by player count. The game's own values are backed up before
                the first save.
              </p>
              <div className="ptb-timer-grid" role="group" aria-label="Round timer by player count">
                {PLAYER_COUNTS.map((players) => {
                  const key = String(players)
                  const raw = timerDraft[key] ?? ''
                  const value = Number(raw)
                  const invalid =
                    raw.trim() !== '' &&
                    (!Number.isInteger(value) || value < MIN_MINUTES || value > MAX_MINUTES)
                  const changed =
                    raw.trim() !== '' && !invalid && value !== timerLoaded?.[key]
                  return (
                    <label
                      className="ptb-timer-row"
                      data-changed={changed}
                      data-invalid={invalid}
                      key={key}
                    >
                      <span className="ptb-timer-players">
                        <strong>{players}</strong> players
                      </span>
                      <input
                        className="ptb-timer-input"
                        type="number"
                        min={MIN_MINUTES}
                        max={MAX_MINUTES}
                        step={1}
                        inputMode="numeric"
                        value={raw}
                        placeholder={
                          timerLoaded?.[key] === undefined ? '–' : String(timerLoaded[key])
                        }
                        onChange={(event) =>
                          setTimerDraft((current) => ({
                            ...current,
                            [key]: event.target.value,
                          }))
                        }
                        disabled={busy || timerLoaded === null}
                        aria-label={`Round timer for ${players} players, in minutes`}
                        aria-invalid={invalid}
                      />
                      <span className="ptb-timer-unit">min</span>
                    </label>
                  )
                })}
              </div>
              {(timerIssues.length > 0 || timerError) && (
                <div className="ptb-mod-error">{timerIssues[0] ?? timerError}</div>
              )}
              {timerLoaded !== null && timerIssues.length === 0 && (
                <div className="ptb-mod-hint">
                  Leave a row empty to keep the game's current value.
                </div>
              )}
              <div className="ptb-mod-actions">
                <span
                  className="ptb-mod-status"
                  data-tone={timerChanges.length ? 'changed' : undefined}
                >
                  {!gameReady
                    ? 'Connect the game to edit the timer'
                    : timerLoaded === null
                      ? 'Reading the game file…'
                      : timerChanges.length
                        ? `${timerChanges.length} change${timerChanges.length === 1 ? '' : 's'} ready to save`
                        : timerBackup
                          ? 'Launcher values active'
                          : 'Matches the game file'}
                </span>
                <span className="ptb-mod-spacer" />
                <button
                  className="text-button"
                  onClick={() => void restoreTimer()}
                  disabled={!timerBackup || busy}
                >
                  Restore original
                </button>
                <button
                  className="button button-primary ptb-mod-save"
                  onClick={() => void saveTimer()}
                  disabled={!canSaveTimer}
                >
                  Save timer
                </button>
              </div>
            </section>

            <section className="ptb-mods-panel" aria-labelledby="ptb-mod-tmp2-title">
              <div className="ptb-mods-head">
                <div>
                  <span className="ptb-mods-kicker">TRIVIA MURDER PARTY 2</span>
                  <h2 className="ptb-mod-card-title" id="ptb-mod-tmp2-title">
                    Extended timers
                  </h2>
                </div>
                <span className="ptb-mods-note" data-on={tmp2Extended === true}>
                  {tmp2State}
                </span>
              </div>
              <p className="ptb-mod-card-copy">
                Use the game's predefined longer timer values. This changes one of the game's
                own settings, not your question pack.
              </p>
              <div className="ptb-mod-control">
                <button
                  type="button"
                  role="switch"
                  className="ptb-switch"
                  aria-checked={tmp2Extended === true}
                  onClick={() => void toggleTmp2()}
                  disabled={!desktop || tmp2Extended === null || busy}
                >
                  <span className="ptb-switch-track" aria-hidden="true">
                    <span className="ptb-switch-thumb" />
                  </span>
                  <span className="ptb-switch-copy">
                    <span className="ptb-switch-label">Use the game's extended timers</span>
                    <span className="ptb-switch-detail">
                      Predefined longer values for every round
                    </span>
                  </span>
                  <span className="ptb-switch-state">
                    {tmp2Extended === null ? '–' : tmp2Extended ? 'ON' : 'OFF'}
                  </span>
                </button>
              </div>
              <div className="ptb-warning">
                Change while the game is closed. Steam Cloud may overwrite local changes.
              </div>
              {tmp2Error && <div className="ptb-mod-error">{tmp2Error}</div>}
              <div className="ptb-mod-actions">
                <span className="ptb-mod-status">
                  Save data is backed up before the first change
                </span>
                <span className="ptb-mod-spacer" />
                <button
                  className="text-button"
                  onClick={() => void restoreTmp2()}
                  disabled={!tmp2Backup || busy}
                >
                  Restore original
                </button>
              </div>
            </section>
          </div>
        </section>

        <aside className="right-rail">
          <div className="rail-section">
            <div className="rail-kicker">GAME FOLDER</div>
            <h3>
              {gameRoot ? 'Connected' : checking ? 'Looking for the game…' : 'Not connected'}
            </h3>
            {gameRoot ? (
              <div className="ptb-game-path" title={gameRoot}>
                {gameRoot}
              </div>
            ) : (
              <p>
                {checking
                  ? 'Looking for The Jackbox Party Pack 6…'
                  : gameError ||
                    'Connect the game from the Question pack install panel to change the intro or timer.'}
              </p>
            )}
          </div>
          <div className="rail-divider" />
          <div className="rail-section">
            <div className="rail-kicker">SAFE BY DEFAULT</div>
            <h3>Every change is reversible</h3>
            <p>
              The launcher backs up the original file before the first write. Restore puts the
              game's own values back.
            </p>
          </div>
          <div className="rail-divider" />
          <div className="rail-section">
            <div className="rail-kicker">BEFORE YOU SWITCH</div>
            <h3>Close the game first</h3>
            <p>
              Timer files are read while the game is closed. For TMP2, Steam Cloud can overwrite
              local save changes, so let the game sync afterwards.
            </p>
          </div>
          <div className="rail-note">
            <span className="note-icon">i</span>
            <p>
              Prompt packs and installs stay under Question pack. This page only changes quick
              game settings.
            </p>
          </div>
        </aside>
      </div>

      {notice && (
        <div className="toast" role="status">
          {notice}
        </div>
      )}
    </>
  )
}

type PtbActionModsProps = {
  /** Game root of the detected Push the Button install, or null. */
  gameRoot: string | null
  /** True while the install is still being detected. */
  checking: boolean
  /** Reports write failures and confirmations through the app's notice area. */
  onNotice: (message: string) => void
}

/**
 * The mods block inside the Push the Button action card: skip intro, extended
 * timers and the round timer as bare rows. Restore controls stay on Mods.
 */
export function PtbActionMods({ gameRoot, checking, onNotice }: PtbActionModsProps) {
  const desktop = isTauri()
  const [busy, setBusy] = useState(false)
  const [introSkip, setIntroSkip] = useState<boolean | null>(null)
  const [introError, setIntroError] = useState('')
  const [timerLoaded, setTimerLoaded] = useState<TimerMap | null>(null)
  const [timerDraft, setTimerDraft] = useState<Record<string, string>>({})
  const [timerError, setTimerError] = useState('')
  const [tmp2Extended, setTmp2Extended] = useState<boolean | null>(null)

  // Intro and timer state belong to the detected install.
  useEffect(() => {
    if (!gameRoot) return
    let disposed = false
    void invoke<boolean>('mods_intro_skip_active', { path: gameRoot })
      .then((active) => {
        if (!disposed) {
          setIntroSkip(active)
          setIntroError('')
        }
      })
      .catch((error) => {
        if (!disposed) setIntroError(errorMessage(error))
      })
    void invoke<TimerMap>('mods_ptb_timer', { path: gameRoot })
      .then((timer) => {
        if (disposed) return
        setTimerLoaded(timer)
        setTimerDraft(draftFrom(timer))
        setTimerError('')
      })
      .catch((error) => {
        if (disposed) return
        setTimerLoaded(null)
        setTimerError(errorMessage(error))
      })
    return () => {
      disposed = true
    }
  }, [gameRoot])

  // TMP2 resolves its own save location in the backend.
  useEffect(() => {
    if (!desktop) return
    let disposed = false
    void invoke<boolean>('mods_tmp2_extended_timers')
      .then((enabled) => {
        if (!disposed) setTmp2Extended(enabled)
      })
      .catch(() => {
        if (!disposed) setTmp2Extended(null)
      })
    return () => {
      disposed = true
    }
  }, [desktop])

  const gameReady = !!gameRoot
  const introActive = gameReady ? introSkip : null
  const timerAvailable = gameReady && timerLoaded !== null

  const timerIssues = PLAYER_COUNTS.flatMap((players) => {
    const issue = timerIssue(players, timerDraft[String(players)] ?? '')
    return issue ? [issue] : []
  })

  /** Only rows that parse and differ from the loaded file are written. */
  const timerChanges = PLAYER_COUNTS.flatMap((players) => {
    const key = String(players)
    const raw = timerDraft[key]?.trim() ?? ''
    if (!raw) return []
    const value = Number(raw)
    if (!Number.isInteger(value) || value < MIN_MINUTES || value > MAX_MINUTES) return []
    const from = timerLoaded?.[key]
    return value === from ? [] : [{ players, from, to: value }]
  })

  const canSaveTimer =
    gameReady &&
    !busy &&
    timerLoaded !== null &&
    timerIssues.length === 0 &&
    timerChanges.length > 0

  const timeState = !gameReady
    ? checking
      ? 'Checking…'
      : 'No game'
    : timerLoaded === null
      ? timerError
        ? 'Unavailable'
        : 'Reading…'
      : timerChanges.length
        ? `${timerChanges.length} unsaved`
        : 'Saved'

  async function toggleIntro() {
    if (!gameRoot || introSkip === null) return
    const next = !introSkip
    const confirmed = window.confirm(
      next
        ? 'Skip the pack intro video?\n\nThis renames videos/developerintro.usm so the game skips it. The file is not deleted; turn this off to bring it back.'
        : 'Play the pack intro again?\n\nThis renames the intro video back to videos/developerintro.usm.',
    )
    if (!confirmed) return
    setBusy(true)
    try {
      await invoke('mods_set_intro_skip', { path: gameRoot, skipped: next })
      const active = await invoke<boolean>('mods_intro_skip_active', { path: gameRoot })
      setIntroSkip(active)
      setIntroError('')
      onNotice(active ? 'Intro video skipped.' : 'Intro video restored.')
    } catch (error) {
      onNotice(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  async function saveTimer() {
    if (!gameRoot || !timerLoaded) return
    if (timerIssues.length) {
      onNotice(timerIssues[0])
      return
    }
    if (!timerChanges.length) return
    const summary = timerChanges
      .map(({ players, from, to }) => `${players} players: ${from ?? 'unset'} → ${to} min`)
      .join('\n')
    const confirmed = window.confirm(
      `Save the Push the Button round timer?\n\n${summary}\n\nThe original file is backed up first. Close Push the Button before continuing.`,
    )
    if (!confirmed) return
    const timer: TimerMap = {}
    for (const change of timerChanges) timer[String(change.players)] = change.to
    setBusy(true)
    try {
      await invoke('mods_set_ptb_timer', { path: gameRoot, timer })
      const loaded = await invoke<TimerMap>('mods_ptb_timer', { path: gameRoot })
      setTimerLoaded(loaded)
      setTimerDraft(draftFrom(loaded))
      setTimerError('')
      onNotice('Round timer saved.')
    } catch (error) {
      onNotice(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  async function toggleTmp2() {
    if (tmp2Extended === null) return
    const next = !tmp2Extended
    setBusy(true)
    try {
      await invoke('mods_set_tmp2_extended_timers', { enabled: next })
      const enabled = await invoke<boolean>('mods_tmp2_extended_timers')
      setTmp2Extended(enabled)
      onNotice(enabled ? 'Extended timers on.' : 'Extended timers off.')
    } catch (error) {
      onNotice(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="ptb-action-mods">
      <div className="ptb-action-mod-row">
        <button
          type="button"
          role="switch"
          className="ptb-switch ptb-action-switch"
          aria-checked={introActive === true}
          onClick={() => void toggleIntro()}
          disabled={!gameReady || introActive === null || busy}
        >
          <span className="ptb-switch-track" aria-hidden="true">
            <span className="ptb-switch-thumb" />
          </span>
          <span className="ptb-switch-copy">
            <span className="ptb-switch-label">Skip intro</span>
          </span>
          <span className="ptb-switch-state">
            {introActive === null ? '–' : introActive ? 'ON' : 'OFF'}
          </span>
        </button>
      </div>

      <div className="ptb-action-mod-row">
        <button
          type="button"
          role="switch"
          className="ptb-switch ptb-action-switch"
          aria-checked={tmp2Extended === true}
          onClick={() => void toggleTmp2()}
          disabled={!desktop || tmp2Extended === null || busy}
        >
          <span className="ptb-switch-track" aria-hidden="true">
            <span className="ptb-switch-thumb" />
          </span>
          <span className="ptb-switch-copy">
            <span className="ptb-switch-label">Extended timers</span>
          </span>
          <span className="ptb-switch-state">
            {tmp2Extended === null ? '–' : tmp2Extended ? 'ON' : 'OFF'}
          </span>
        </button>
      </div>

      <div className="ptb-action-mod-row ptb-action-mod-time">
        <div className="ptb-action-mod-time-head">
          <span className="ptb-action-mod-label">Game time</span>
          <span
            className="ptb-action-mod-status"
            data-tone={timerChanges.length ? 'changed' : undefined}
          >
            {timeState}
          </span>
          {timerChanges.length > 0 && (
            <button
              type="button"
              className="button ptb-action-mod-save"
              onClick={() => void saveTimer()}
              disabled={!canSaveTimer}
            >
              Save
            </button>
          )}
        </div>
        <div className="ptb-action-time" role="group" aria-label="Round timer by player count">
          {PLAYER_COUNTS.map((players) => {
            const key = String(players)
            const raw = timerDraft[key] ?? ''
            const value = Number(raw)
            const invalid =
              raw.trim() !== '' &&
              (!Number.isInteger(value) || value < MIN_MINUTES || value > MAX_MINUTES)
            const changed = raw.trim() !== '' && !invalid && value !== timerLoaded?.[key]
            return (
              <label
                className="ptb-action-time-chip"
                data-changed={changed}
                data-invalid={invalid}
                key={key}
              >
                <span className="ptb-action-time-players">{players}</span>
                <input
                  className="ptb-action-time-input"
                  type="number"
                  min={MIN_MINUTES}
                  max={MAX_MINUTES}
                  step={1}
                  inputMode="numeric"
                  value={raw}
                  placeholder={
                    timerLoaded?.[key] === undefined ? '–' : String(timerLoaded[key])
                  }
                  onChange={(event) =>
                    setTimerDraft((current) => ({
                      ...current,
                      [key]: event.target.value,
                    }))
                  }
                  disabled={busy || !timerAvailable}
                  aria-label={`Round timer for ${players} players, in minutes`}
                  aria-invalid={invalid}
                />
                <span className="ptb-action-time-unit">m</span>
              </label>
            )
          })}
        </div>
        {(timerIssues.length > 0 || timerError) && (
          <div className="ptb-mod-error">{timerIssues[0] ?? timerError}</div>
        )}
      </div>

      {introError && <div className="ptb-mod-error">{introError}</div>}
    </div>
  )
}

