import { useEffect, useState } from 'react'
import { invoke, isTauri } from '@tauri-apps/api/core'
import type { PtbInstallStatus } from './types'
import './ptb.css'

/** Player counts the Push the Button timer supports, matching the backend. */
const PLAYER_COUNTS = [4, 5, 6, 7, 8, 9, 10] as const
const MIN_MINUTES = 1
const MAX_MINUTES = 60

/** Gameplay tuning bounds, matching the backend validators. */
const ALIENS_MIN = 1
const ALIENS_MAX = 5
const TRAPS_MIN = 0
const TRAPS_MAX = 10
const TESTERS_MIN = 1
const TESTERS_MAX = 10
const COOLDOWN_MIN = 0
const COOLDOWN_MAX = 60

/** Test pods whose `numTestersPerPlayer` the launcher edits (backend list). */
const TEST_PODS = [
  { id: 'Writing', label: 'Writing' },
  { id: 'Drawing', label: 'Drawing' },
  { id: 'Rating', label: 'Rating' },
  { id: 'Morality', label: 'Morality' },
  { id: 'CodeWord', label: 'Bioscanner' },
] as const

type TimerMap = Record<string, number>
type TesterMap = Record<string, TimerMap>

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

/** A testers draft keeps every pod, each with one row per player count. */
function testersDraftFrom(testers: TesterMap): Record<string, Record<string, string>> {
  const draft: Record<string, Record<string, string>> = {}
  for (const pod of TEST_PODS) draft[pod.id] = draftFrom(testers[pod.id] ?? {})
  return draft
}

function rangeIssue(
  players: number,
  raw: string,
  min: number,
  max: number,
  unit: string,
): string | null {
  if (!raw.trim()) return null
  const value = Number(raw)
  if (!Number.isInteger(value)) return `${players} players needs whole ${unit}.`
  if (value < min || value > max) {
    return `${players} players must be ${min}–${max} ${unit}.`
  }
  return null
}

/** Only rows that parse and differ from the loaded file are written. */
function playerChanges(
  draft: Record<string, string>,
  loaded: TimerMap | null,
  min: number,
  max: number,
) {
  return PLAYER_COUNTS.flatMap((players) => {
    const key = String(players)
    const raw = draft[key]?.trim() ?? ''
    if (!raw) return []
    const value = Number(raw)
    if (!Number.isInteger(value) || value < min || value > max) return []
    const from = loaded?.[key]
    return value === from ? [] : [{ players, from, to: value }]
  })
}

function playerIssues(draft: Record<string, string>, min: number, max: number, unit: string) {
  return PLAYER_COUNTS.flatMap((players) => {
    const issue = rangeIssue(players, draft[String(players)] ?? '', min, max, unit)
    return issue ? [issue] : []
  })
}

function mapFromChanges(changes: { players: number; to: number }[]): TimerMap {
  const values: TimerMap = {}
  for (const change of changes) values[String(change.players)] = change.to
  return values
}

/** Visual + save state shared by every stepper cell. */
function cellState(raw: string, loaded: number | undefined, min: number, max: number) {
  const value = Number(raw)
  const invalid =
    raw.trim() !== '' && (!Number.isInteger(value) || value < min || value > max)
  return { invalid, changed: raw.trim() !== '' && !invalid && value !== loaded }
}

/** Steps from the typed value, or from the game value while the row is empty. */
function stepValue(
  raw: string,
  fallback: number | undefined,
  delta: number,
  min: number,
  max: number,
): string {
  const typed = raw.trim() === '' ? Number.NaN : Number(raw)
  const base = Number.isInteger(typed) ? typed : fallback ?? min
  return String(Math.min(max, Math.max(min, base + delta)))
}

type StepperCellProps = {
  id: string
  /** Player count or pod name, shown at the top of the cell. */
  label: string
  /** Tiny muted suffix after the label, such as "p". */
  suffix?: string
  /** Tiny muted unit at the right of the head, such as "MIN". */
  unit?: string
  raw: string
  fallback: number | undefined
  min: number
  max: number
  changed: boolean
  invalid: boolean
  disabled: boolean
  ariaLabel: string
  onChange: (raw: string) => void
}

/** One compact stepper: quiet − / + buttons around a bare number field. */
function StepperCell({
  id,
  label,
  suffix,
  unit,
  raw,
  fallback,
  min,
  max,
  changed,
  invalid,
  disabled,
  ariaLabel,
  onChange,
}: StepperCellProps) {
  const step = (delta: number) => onChange(stepValue(raw, fallback, delta, min, max))
  return (
    <div className="ptb-step" data-changed={changed} data-invalid={invalid}>
      <div className="ptb-step-head">
        <label className="ptb-step-label" htmlFor={id}>
          {label}
          {suffix ? <span className="ptb-step-suffix">{suffix}</span> : null}
        </label>
        {unit ? <span className="ptb-step-unit">{unit}</span> : null}
      </div>
      <div className="ptb-step-control">
        <button
          type="button"
          className="ptb-step-btn"
          onClick={() => step(-1)}
          disabled={disabled}
          aria-label={`Decrease ${ariaLabel}`}
          tabIndex={-1}
        >
          −
        </button>
        <input
          id={id}
          className="ptb-step-input"
          type="number"
          min={min}
          max={max}
          step={1}
          inputMode="numeric"
          value={raw}
          placeholder={fallback === undefined ? '–' : String(fallback)}
          onChange={(event) => onChange(event.target.value)}
          disabled={disabled}
          aria-label={ariaLabel}
          aria-invalid={invalid}
        />
        <button
          type="button"
          className="ptb-step-btn"
          onClick={() => step(1)}
          disabled={disabled}
          aria-label={`Increase ${ariaLabel}`}
          tabIndex={-1}
        >
          +
        </button>
      </div>
    </div>
  )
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
  // Bumped after a restore so every tuneables group reloads together.
  const [reloadKey, setReloadKey] = useState(0)

  const [aliensLoaded, setAliensLoaded] = useState<TimerMap | null>(null)
  const [aliensDraft, setAliensDraft] = useState<Record<string, string>>({})
  const [aliensError, setAliensError] = useState('')
  const [trapsLoaded, setTrapsLoaded] = useState<TimerMap | null>(null)
  const [trapsDraft, setTrapsDraft] = useState<Record<string, string>>({})
  const [trapsError, setTrapsError] = useState('')
  const [testersLoaded, setTestersLoaded] = useState<TesterMap | null>(null)
  const [testersDraft, setTestersDraft] = useState<Record<string, Record<string, string>>>({})
  const [testersError, setTestersError] = useState('')
  const [testersPlayers, setTestersPlayers] = useState<number>(4)
  const [cooldownLoaded, setCooldownLoaded] = useState<TimerMap | null>(null)
  const [cooldownDraft, setCooldownDraft] = useState<Record<string, string>>({})
  const [cooldownError, setCooldownError] = useState('')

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
    void invoke<TimerMap>('mods_ptb_aliens', { path: gameRoot })
      .then((values) => {
        if (disposed) return
        setAliensLoaded(values)
        setAliensDraft(draftFrom(values))
        setAliensError('')
      })
      .catch((error) => {
        if (disposed) return
        setAliensLoaded(null)
        setAliensError(errorMessage(error))
      })
    void invoke<TimerMap>('mods_ptb_traps', { path: gameRoot })
      .then((values) => {
        if (disposed) return
        setTrapsLoaded(values)
        setTrapsDraft(draftFrom(values))
        setTrapsError('')
      })
      .catch((error) => {
        if (disposed) return
        setTrapsLoaded(null)
        setTrapsError(errorMessage(error))
      })
    void invoke<TesterMap>('mods_ptb_testers', { path: gameRoot })
      .then((values) => {
        if (disposed) return
        setTestersLoaded(values)
        setTestersDraft(testersDraftFrom(values))
        setTestersError('')
      })
      .catch((error) => {
        if (disposed) return
        setTestersLoaded(null)
        setTestersError(errorMessage(error))
      })
    void invoke<TimerMap>('mods_ptb_cooldown', { path: gameRoot })
      .then((values) => {
        if (disposed) return
        setCooldownLoaded(values)
        setCooldownDraft(draftFrom(values))
        setCooldownError('')
      })
      .catch((error) => {
        if (disposed) return
        setCooldownLoaded(null)
        setCooldownError(errorMessage(error))
      })
    return () => {
      disposed = true
    }
  }, [gameRoot, reloadKey])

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

  const timerIssues = playerIssues(timerDraft, MIN_MINUTES, MAX_MINUTES, 'minutes')

  /** Only rows that parse and differ from the loaded file are written. */
  const timerChanges = playerChanges(timerDraft, timerLoaded, MIN_MINUTES, MAX_MINUTES)

  const aliensIssues = playerIssues(aliensDraft, ALIENS_MIN, ALIENS_MAX, 'aliens')
  const aliensChanges = playerChanges(aliensDraft, aliensLoaded, ALIENS_MIN, ALIENS_MAX)
  const trapsIssues = playerIssues(trapsDraft, TRAPS_MIN, TRAPS_MAX, 'traps per alien')
  const trapsChanges = playerChanges(trapsDraft, trapsLoaded, TRAPS_MIN, TRAPS_MAX)

  const testersIssues = testersLoaded
    ? TEST_PODS.flatMap((pod) =>
        playerIssues(testersDraft[pod.id] ?? {}, TESTERS_MIN, TESTERS_MAX, 'testers').map(
          (issue) => `${pod.label}: ${issue}`,
        ),
      )
    : []
  const testersChanges = testersLoaded
    ? TEST_PODS.flatMap((pod) =>
        playerChanges(
          testersDraft[pod.id] ?? {},
          testersLoaded[pod.id] ?? {},
          TESTERS_MIN,
          TESTERS_MAX,
        ).map((change) => ({ pod: pod.id, label: pod.label, ...change })),
      )
    : []

  const cooldownIssues = playerIssues(cooldownDraft, COOLDOWN_MIN, COOLDOWN_MAX, 'cooldown')
  const cooldownChanges = playerChanges(
    cooldownDraft,
    cooldownLoaded,
    COOLDOWN_MIN,
    COOLDOWN_MAX,
  )

  const tuningChangeCount =
    aliensChanges.length +
    trapsChanges.length +
    testersChanges.length +
    cooldownChanges.length
  const tuningReady =
    gameReady &&
    aliensLoaded !== null &&
    trapsLoaded !== null &&
    testersLoaded !== null &&
    cooldownLoaded !== null
  const canSaveTuning =
    tuningReady &&
    !busy &&
    aliensIssues.length === 0 &&
    trapsIssues.length === 0 &&
    testersIssues.length === 0 &&
    cooldownIssues.length === 0 &&
    tuningChangeCount > 0

  const canSaveTimer =
    gameReady &&
    !busy &&
    timerLoaded !== null &&
    timerIssues.length === 0 &&
    timerChanges.length > 0
  const activeTweaks = (introSkip === true ? 1 : 0) + (timerBackup ? 1 : 0)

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
      'Restore the original Push the Button tuneables file?\n\nThis brings back every game value the launcher changed, including the round timer. The launcher checks its backup before writing it back.',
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
      setReloadKey((key) => key + 1)
      setNotice('Original round timer restored.')
    } catch (error) {
      setNotice(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  /** Writes every changed group in one save; the file gets one backup either way. */
  async function saveTuning() {
    if (!gameRoot || !tuningReady) return
    const firstIssue =
      aliensIssues[0] ?? trapsIssues[0] ?? testersIssues[0] ?? cooldownIssues[0]
    if (firstIssue) {
      setNotice(firstIssue)
      return
    }
    if (!tuningChangeCount) return
    const lines = [
      ...aliensChanges.map(({ players, from, to }) => `Aliens, ${players} players: ${from ?? 'unset'} → ${to}`),
      ...trapsChanges.map(({ players, from, to }) => `Traps per alien, ${players} players: ${from ?? 'unset'} → ${to}`),
      ...testersChanges.map(
        ({ label, players, from, to }) =>
          `Testers, ${label} ${players} players: ${from ?? 'unset'} → ${to}`,
      ),
      ...cooldownChanges.map(
        ({ players, from, to }) =>
          `Scanner cooldown, ${players} players: ${from ?? 'unset'} → ${to}`,
      ),
    ]
    const confirmed = window.confirm(
      `Save the Push the Button gameplay values?\n\n${lines.join('\n')}\n\nThe original file is backed up first. Close Push the Button before continuing.`,
    )
    if (!confirmed) return
    setBusy(true)
    try {
      if (aliensChanges.length) {
        await invoke('mods_set_ptb_aliens', { path: gameRoot, aliens: mapFromChanges(aliensChanges) })
      }
      if (trapsChanges.length) {
        await invoke('mods_set_ptb_traps', { path: gameRoot, traps: mapFromChanges(trapsChanges) })
      }
      if (testersChanges.length) {
        const testers: TesterMap = {}
        for (const change of testersChanges) {
          testers[change.pod] = {
            ...(testers[change.pod] ?? {}),
            [String(change.players)]: change.to,
          }
        }
        await invoke('mods_set_ptb_testers', { path: gameRoot, testers })
      }
      if (cooldownChanges.length) {
        await invoke('mods_set_ptb_cooldown', {
          path: gameRoot,
          cooldown: mapFromChanges(cooldownChanges),
        })
      }
      const [aliens, traps, testers, cooldown, backup] = await Promise.all([
        invoke<TimerMap>('mods_ptb_aliens', { path: gameRoot }),
        invoke<TimerMap>('mods_ptb_traps', { path: gameRoot }),
        invoke<TesterMap>('mods_ptb_testers', { path: gameRoot }),
        invoke<TimerMap>('mods_ptb_cooldown', { path: gameRoot }),
        invoke<boolean>('mods_ptb_timer_backup_available', { path: gameRoot }),
      ])
      setAliensLoaded(aliens)
      setAliensDraft(draftFrom(aliens))
      setTrapsLoaded(traps)
      setTrapsDraft(draftFrom(traps))
      setTestersLoaded(testers)
      setTestersDraft(testersDraftFrom(testers))
      setCooldownLoaded(cooldown)
      setCooldownDraft(draftFrom(cooldown))
      setTimerBackup(backup)
      setAliensError('')
      setTrapsError('')
      setTestersError('')
      setCooldownError('')
      setNotice('Gameplay values saved. Restore original brings the game values back.')
    } catch (error) {
      setNotice(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  async function restoreTuneables() {
    if (!gameRoot) return
    const confirmed = window.confirm(
      'Restore the original Push the Button tuneables file?\n\nThis brings back every game value this page changed, including the round timer. The launcher checks its backup before writing it back.',
    )
    if (!confirmed) return
    setBusy(true)
    try {
      await invoke('mods_restore_ptb_timer', { path: gameRoot })
      setReloadKey((key) => key + 1)
      setNotice('Original Push the Button file restored.')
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
                Quick settings for Push the Button. Every change is backed up and reversible.
              </p>
            </div>
            <div className="pack-stat">
              <span className="stat-number">
                {String(activeTweaks).padStart(2, '0')}
              </span>
              <span className="stat-label">ACTIVE TWEAKS</span>
            </div>
          </div>

          <div className="ptb-mod-strip">
            <div className="ptb-mod-strip-cell">
              <span className="ptb-mod-strip-kicker">GAME FOLDER</span>
              <span className="ptb-mod-strip-value">
                <span
                  className="ptb-mod-strip-dot"
                  data-state={gameRoot ? 'on' : checking ? 'wait' : 'off'}
                  aria-hidden="true"
                />
                {gameRoot ? 'Connected' : checking ? 'Looking…' : gameError ? 'Unavailable' : 'Not connected'}
              </span>
              <span className="ptb-mod-strip-path" title={gameRoot ?? undefined}>
                {gameRoot ?? 'Party Pack 6 not detected'}
              </span>
            </div>
            <div className="ptb-mod-strip-cell">
              <span className="ptb-mod-strip-kicker">TUNEABLES BACKUP</span>
              <span className="ptb-mod-strip-value" data-tone={timerBackup ? 'on' : undefined}>
                {timerBackup ? 'Original kept' : 'None yet'}
              </span>
              <span className="ptb-mod-strip-path">
                {timerBackup ? 'Restore brings vanilla back' : 'Made on the first save'}
              </span>
            </div>
            <div className="ptb-mod-strip-cell">
              <span className="ptb-mod-strip-kicker">UNSAVED</span>
              <span
                className="ptb-mod-strip-value"
                data-tone={timerChanges.length + tuningChangeCount ? 'changed' : undefined}
              >
                {String(timerChanges.length + tuningChangeCount).padStart(2, '0')}
              </span>
              <span className="ptb-mod-strip-path">
                {timerChanges.length + tuningChangeCount
                  ? 'Changes waiting on Save'
                  : 'Everything matches the file'}
              </span>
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
              <div
                className="ptb-step-grid"
                role="group"
                aria-label="Round timer by player count"
              >
                {PLAYER_COUNTS.map((players) => {
                  const key = String(players)
                  const raw = timerDraft[key] ?? ''
                  const { invalid, changed } = cellState(
                    raw,
                    timerLoaded?.[key],
                    MIN_MINUTES,
                    MAX_MINUTES,
                  )
                  return (
                    <StepperCell
                      key={key}
                      id={`ptb-timer-${key}`}
                      label={String(players)}
                      suffix="p"
                      unit="min"
                      raw={raw}
                      fallback={timerLoaded?.[key]}
                      min={MIN_MINUTES}
                      max={MAX_MINUTES}
                      changed={changed}
                      invalid={invalid}
                      disabled={busy || timerLoaded === null}
                      ariaLabel={`Round timer for ${players} players, in minutes`}
                      onChange={(next) =>
                        setTimerDraft((current) => ({ ...current, [key]: next }))
                      }
                    />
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

            <section className="ptb-mods-panel" aria-labelledby="ptb-mod-tuning-title">
              <div className="ptb-mods-head">
                <div>
                  <span className="ptb-mods-kicker">PUSH THE BUTTON</span>
                  <h2 className="ptb-mod-card-title" id="ptb-mod-tuning-title">
                    Gameplay tuning
                  </h2>
                </div>
                <span
                  className="ptb-mods-note"
                  data-on={tuningChangeCount === 0 && timerBackup}
                  data-tone={tuningChangeCount ? 'changed' : undefined}
                >
                  {!gameReady
                    ? checking
                      ? 'Checking…'
                      : 'No game'
                    : !tuningReady
                      ? aliensError || trapsError || testersError || cooldownError
                        ? 'Unavailable'
                        : 'Reading…'
                      : tuningChangeCount
                        ? `${tuningChangeCount} unsaved`
                        : timerBackup
                          ? 'Modified'
                          : 'Game values'}
                </span>
              </div>

              <div className="ptb-tuning-block" role="group" aria-label="Aliens by player count">
                <span className="ptb-tuning-title">Aliens</span>
                <div className="ptb-step-grid">
                  {PLAYER_COUNTS.map((players) => {
                    const key = String(players)
                    const raw = aliensDraft[key] ?? ''
                    const { invalid, changed } = cellState(
                      raw,
                      aliensLoaded?.[key],
                      ALIENS_MIN,
                      ALIENS_MAX,
                    )
                    return (
                      <StepperCell
                        key={key}
                        id={`ptb-aliens-${key}`}
                        label={String(players)}
                        suffix="p"
                        raw={raw}
                        fallback={aliensLoaded?.[key]}
                        min={ALIENS_MIN}
                        max={ALIENS_MAX}
                        changed={changed}
                        invalid={invalid}
                        disabled={busy || aliensLoaded === null}
                        ariaLabel={`Aliens for ${players} players`}
                        onChange={(next) =>
                          setAliensDraft((current) => ({ ...current, [key]: next }))
                        }
                      />
                    )
                  })}
                </div>
              </div>

              <div
                className="ptb-tuning-block"
                role="group"
                aria-label="Traps per alien by player count"
              >
                <span className="ptb-tuning-title">Traps per alien</span>
                <div className="ptb-step-grid">
                  {PLAYER_COUNTS.map((players) => {
                    const key = String(players)
                    const raw = trapsDraft[key] ?? ''
                    const { invalid, changed } = cellState(
                      raw,
                      trapsLoaded?.[key],
                      TRAPS_MIN,
                      TRAPS_MAX,
                    )
                    return (
                      <StepperCell
                        key={key}
                        id={`ptb-traps-${key}`}
                        label={String(players)}
                        suffix="p"
                        raw={raw}
                        fallback={trapsLoaded?.[key]}
                        min={TRAPS_MIN}
                        max={TRAPS_MAX}
                        changed={changed}
                        invalid={invalid}
                        disabled={busy || trapsLoaded === null}
                        ariaLabel={`Traps per alien for ${players} players`}
                        onChange={(next) =>
                          setTrapsDraft((current) => ({ ...current, [key]: next }))
                        }
                      />
                    )
                  })}
                </div>
              </div>

              <div className="ptb-tuning-block" role="group" aria-label="Testers per pod">
                <span className="ptb-tuning-title">Testers per pod</span>
                <div className="ptb-segmented" role="group" aria-label="Player count">
                  {PLAYER_COUNTS.map((count) => (
                    <button
                      key={count}
                      type="button"
                      className="ptb-segment"
                      aria-pressed={testersPlayers === count}
                      onClick={() => setTestersPlayers(count)}
                    >
                      {count}
                    </button>
                  ))}
                </div>
                <div className="ptb-step-grid" data-cols="5">
                  {TEST_PODS.map((pod) => {
                    const key = String(testersPlayers)
                    const raw = testersDraft[pod.id]?.[key] ?? ''
                    const { invalid, changed } = cellState(
                      raw,
                      testersLoaded?.[pod.id]?.[key],
                      TESTERS_MIN,
                      TESTERS_MAX,
                    )
                    return (
                      <StepperCell
                        key={pod.id}
                        id={`ptb-testers-${pod.id}-${key}`}
                        label={pod.label}
                        raw={raw}
                        fallback={testersLoaded?.[pod.id]?.[key]}
                        min={TESTERS_MIN}
                        max={TESTERS_MAX}
                        changed={changed}
                        invalid={invalid}
                        disabled={busy || testersLoaded === null}
                        ariaLabel={`Testers in ${pod.label} for ${testersPlayers} players`}
                        onChange={(next) =>
                          setTestersDraft((current) => ({
                            ...current,
                            [pod.id]: { ...(current[pod.id] ?? {}), [key]: next },
                          }))
                        }
                      />
                    )
                  })}
                </div>
              </div>

              <div
                className="ptb-tuning-block"
                role="group"
                aria-label="Scanner cooldown by player count"
              >
                <span className="ptb-tuning-title">Scanner cooldown</span>
                <div className="ptb-step-grid">
                  {PLAYER_COUNTS.map((players) => {
                    const key = String(players)
                    const raw = cooldownDraft[key] ?? ''
                    const { invalid, changed } = cellState(
                      raw,
                      cooldownLoaded?.[key],
                      COOLDOWN_MIN,
                      COOLDOWN_MAX,
                    )
                    return (
                      <StepperCell
                        key={key}
                        id={`ptb-cooldown-${key}`}
                        label={String(players)}
                        suffix="p"
                        raw={raw}
                        fallback={cooldownLoaded?.[key]}
                        min={COOLDOWN_MIN}
                        max={COOLDOWN_MAX}
                        changed={changed}
                        invalid={invalid}
                        disabled={busy || cooldownLoaded === null}
                        ariaLabel={`Scanner cooldown for ${players} players`}
                        onChange={(next) =>
                          setCooldownDraft((current) => ({ ...current, [key]: next }))
                        }
                      />
                    )
                  })}
                </div>
              </div>

              {(aliensIssues.length > 0 ||
                trapsIssues.length > 0 ||
                testersIssues.length > 0 ||
                cooldownIssues.length > 0 ||
                aliensError ||
                trapsError ||
                testersError ||
                cooldownError) && (
                <div className="ptb-mod-error">
                  {aliensIssues[0] ??
                    trapsIssues[0] ??
                    testersIssues[0] ??
                    cooldownIssues[0] ??
                    aliensError ??
                    trapsError ??
                    testersError ??
                    cooldownError}
                </div>
              )}
              <div className="ptb-mod-actions">
                <span
                  className="ptb-mod-status"
                  data-tone={tuningChangeCount ? 'changed' : undefined}
                >
                  {!gameReady
                    ? 'Connect the game to edit gameplay values'
                    : !tuningReady
                      ? 'Reading the game file…'
                      : tuningChangeCount
                        ? `${tuningChangeCount} change${tuningChangeCount === 1 ? '' : 's'} ready to save`
                        : timerBackup
                          ? 'Launcher values active'
                          : 'Matches the game file'}
                </span>
                <span className="ptb-mod-spacer" />
                <button
                  className="text-button"
                  onClick={() => void restoreTuneables()}
                  disabled={!timerBackup || busy}
                >
                  Restore original
                </button>
                <button
                  className="button button-primary ptb-mod-save"
                  onClick={() => void saveTuning()}
                  disabled={!canSaveTuning}
                >
                  Save values
                </button>
              </div>
            </section>
          </div>
        </section>

        <aside className="right-rail">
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
              Timer files are read while the game is closed. If Steam Cloud overwrites a file
              later, restore puts the launcher's backup back.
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

type SelectedSetting = {
  id: string
  label: string
  unit?: string
  loaded: TimerMap | null
  raw: string
  min: number
  max: number
  onChange: (next: string) => void
}

/**
 * The mods block inside the Push the Button action card: the intro switch,
 * then every gameplay value for one chosen player count. Restore controls
 * stay on Mods.
 */
export function PtbActionMods({ gameRoot, checking, onNotice }: PtbActionModsProps) {
  const [busy, setBusy] = useState(false)
  const [players, setPlayers] = useState<number>(4)

  const [introSkip, setIntroSkip] = useState<boolean | null>(null)
  const [introError, setIntroError] = useState('')

  const [timerLoaded, setTimerLoaded] = useState<TimerMap | null>(null)
  const [timerDraft, setTimerDraft] = useState<Record<string, string>>({})
  const [timerError, setTimerError] = useState('')

  const [aliensLoaded, setAliensLoaded] = useState<TimerMap | null>(null)
  const [aliensDraft, setAliensDraft] = useState<Record<string, string>>({})
  const [aliensError, setAliensError] = useState('')

  const [trapsLoaded, setTrapsLoaded] = useState<TimerMap | null>(null)
  const [trapsDraft, setTrapsDraft] = useState<Record<string, string>>({})
  const [trapsError, setTrapsError] = useState('')

  const [testersLoaded, setTestersLoaded] = useState<TesterMap | null>(null)
  const [testersDraft, setTestersDraft] = useState<Record<string, Record<string, string>>>({})
  const [testersError, setTestersError] = useState('')

  const [cooldownLoaded, setCooldownLoaded] = useState<TimerMap | null>(null)
  const [cooldownDraft, setCooldownDraft] = useState<Record<string, string>>({})
  const [cooldownError, setCooldownError] = useState('')

  // Intro, timer and the tuning values all belong to the detected install.
  useEffect(() => {
    if (!gameRoot) return
    let disposed = false
    void invoke<boolean>('mods_intro_skip_active', { path: gameRoot })
      .then((active) => {
        if (!disposed) setIntroSkip(active)
      })
      .catch((error) => {
        if (!disposed) setIntroError(errorMessage(error))
      })
    void invoke<TimerMap>('mods_ptb_timer', { path: gameRoot })
      .then((values) => {
        if (disposed) return
        setTimerLoaded(values)
        setTimerDraft(draftFrom(values))
      })
      .catch((error) => {
        if (!disposed) setTimerError(errorMessage(error))
      })
    void invoke<TimerMap>('mods_ptb_aliens', { path: gameRoot })
      .then((values) => {
        if (disposed) return
        setAliensLoaded(values)
        setAliensDraft(draftFrom(values))
      })
      .catch((error) => {
        if (!disposed) setAliensError(errorMessage(error))
      })
    void invoke<TimerMap>('mods_ptb_traps', { path: gameRoot })
      .then((values) => {
        if (disposed) return
        setTrapsLoaded(values)
        setTrapsDraft(draftFrom(values))
      })
      .catch((error) => {
        if (!disposed) setTrapsError(errorMessage(error))
      })
    void invoke<TesterMap>('mods_ptb_testers', { path: gameRoot })
      .then((values) => {
        if (disposed) return
        setTestersLoaded(values)
        setTestersDraft(testersDraftFrom(values))
      })
      .catch((error) => {
        if (!disposed) setTestersError(errorMessage(error))
      })
    void invoke<TimerMap>('mods_ptb_cooldown', { path: gameRoot })
      .then((values) => {
        if (disposed) return
        setCooldownLoaded(values)
        setCooldownDraft(draftFrom(values))
      })
      .catch((error) => {
        if (!disposed) setCooldownError(errorMessage(error))
      })
    return () => {
      disposed = true
    }
  }, [gameRoot])

  const gameReady = !!gameRoot
  const introActive = gameReady ? introSkip : null
  const key = String(players)

  const timerIssues = playerIssues(timerDraft, MIN_MINUTES, MAX_MINUTES, 'minutes')
  const timerChanges = playerChanges(timerDraft, timerLoaded, MIN_MINUTES, MAX_MINUTES)
  const aliensIssues = playerIssues(aliensDraft, ALIENS_MIN, ALIENS_MAX, 'aliens')
  const aliensChanges = playerChanges(aliensDraft, aliensLoaded, ALIENS_MIN, ALIENS_MAX)
  const trapsIssues = playerIssues(trapsDraft, TRAPS_MIN, TRAPS_MAX, 'traps per alien')
  const trapsChanges = playerChanges(trapsDraft, trapsLoaded, TRAPS_MIN, TRAPS_MAX)
  const testersIssues = testersLoaded
    ? TEST_PODS.flatMap((pod) =>
        playerIssues(testersDraft[pod.id] ?? {}, TESTERS_MIN, TESTERS_MAX, 'testers').map(
          (issue) => `${pod.label}: ${issue}`,
        ),
      )
    : []
  const testersChanges = testersLoaded
    ? TEST_PODS.flatMap((pod) =>
        playerChanges(
          testersDraft[pod.id] ?? {},
          testersLoaded[pod.id] ?? {},
          TESTERS_MIN,
          TESTERS_MAX,
        ).map((change) => ({ pod: pod.id, label: pod.label, ...change })),
      )
    : []
  const cooldownIssues = playerIssues(cooldownDraft, COOLDOWN_MIN, COOLDOWN_MAX, 'cooldown')
  const cooldownChanges = playerChanges(
    cooldownDraft,
    cooldownLoaded,
    COOLDOWN_MIN,
    COOLDOWN_MAX,
  )

  const tuningIssues = [
    ...timerIssues,
    ...aliensIssues,
    ...trapsIssues,
    ...testersIssues,
    ...cooldownIssues,
  ]
  const tuningChangeCount =
    timerChanges.length +
    aliensChanges.length +
    trapsChanges.length +
    testersChanges.length +
    cooldownChanges.length
  const tuningReady =
    gameReady &&
    timerLoaded !== null &&
    aliensLoaded !== null &&
    trapsLoaded !== null &&
    testersLoaded !== null &&
    cooldownLoaded !== null
  const canSaveTuning = tuningReady && !busy && tuningIssues.length === 0 && tuningChangeCount > 0

  const tuningState = !gameReady
    ? checking
      ? 'Checking…'
      : 'No game'
    : !tuningReady
      ? timerError || aliensError || trapsError || testersError || cooldownError
        ? 'Unavailable'
        : 'Reading…'
      : tuningChangeCount
        ? `${tuningChangeCount} unsaved`
        : 'Saved'

  const settings: SelectedSetting[] = [
    {
      id: 'ptb-action-timer',
      label: 'Round timer',
      unit: 'min',
      loaded: timerLoaded,
      raw: timerDraft[key] ?? '',
      min: MIN_MINUTES,
      max: MAX_MINUTES,
      onChange: (next) => setTimerDraft((current) => ({ ...current, [key]: next })),
    },
    {
      id: 'ptb-action-aliens',
      label: 'Aliens',
      loaded: aliensLoaded,
      raw: aliensDraft[key] ?? '',
      min: ALIENS_MIN,
      max: ALIENS_MAX,
      onChange: (next) => setAliensDraft((current) => ({ ...current, [key]: next })),
    },
    {
      id: 'ptb-action-traps',
      label: 'Traps per alien',
      loaded: trapsLoaded,
      raw: trapsDraft[key] ?? '',
      min: TRAPS_MIN,
      max: TRAPS_MAX,
      onChange: (next) => setTrapsDraft((current) => ({ ...current, [key]: next })),
    },
    {
      id: 'ptb-action-cooldown',
      label: 'Scanner cooldown',
      loaded: cooldownLoaded,
      raw: cooldownDraft[key] ?? '',
      min: COOLDOWN_MIN,
      max: COOLDOWN_MAX,
      onChange: (next) => setCooldownDraft((current) => ({ ...current, [key]: next })),
    },
  ]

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

  /** Writes every changed group in one save; the file gets one backup either way. */
  async function saveTuning() {
    if (!gameRoot || !tuningReady) return
    const firstIssue = tuningIssues[0]
    if (firstIssue) {
      onNotice(firstIssue)
      return
    }
    if (!tuningChangeCount) return
    const lines = [
      ...timerChanges.map(
        ({ players, from, to }) => `Round timer, ${players} players: ${from ?? 'unset'} → ${to} min`,
      ),
      ...aliensChanges.map(
        ({ players, from, to }) => `Aliens, ${players} players: ${from ?? 'unset'} → ${to}`,
      ),
      ...trapsChanges.map(
        ({ players, from, to }) =>
          `Traps per alien, ${players} players: ${from ?? 'unset'} → ${to}`,
      ),
      ...testersChanges.map(
        ({ label, players, from, to }) =>
          `Testers, ${label} ${players} players: ${from ?? 'unset'} → ${to}`,
      ),
      ...cooldownChanges.map(
        ({ players, from, to }) =>
          `Scanner cooldown, ${players} players: ${from ?? 'unset'} → ${to}`,
      ),
    ]
    const confirmed = window.confirm(
      `Save the Push the Button gameplay values?\n\n${lines.join('\n')}\n\nThe original file is backed up first. Close Push the Button before continuing.`,
    )
    if (!confirmed) return
    setBusy(true)
    try {
      if (timerChanges.length) {
        await invoke('mods_set_ptb_timer', { path: gameRoot, timer: mapFromChanges(timerChanges) })
      }
      if (aliensChanges.length) {
        await invoke('mods_set_ptb_aliens', {
          path: gameRoot,
          aliens: mapFromChanges(aliensChanges),
        })
      }
      if (trapsChanges.length) {
        await invoke('mods_set_ptb_traps', { path: gameRoot, traps: mapFromChanges(trapsChanges) })
      }
      if (testersChanges.length) {
        const testers: TesterMap = {}
        for (const change of testersChanges) {
          testers[change.pod] = {
            ...(testers[change.pod] ?? {}),
            [String(change.players)]: change.to,
          }
        }
        await invoke('mods_set_ptb_testers', { path: gameRoot, testers })
      }
      if (cooldownChanges.length) {
        await invoke('mods_set_ptb_cooldown', {
          path: gameRoot,
          cooldown: mapFromChanges(cooldownChanges),
        })
      }
      const [timer, aliens, traps, testers, cooldown] = await Promise.all([
        invoke<TimerMap>('mods_ptb_timer', { path: gameRoot }),
        invoke<TimerMap>('mods_ptb_aliens', { path: gameRoot }),
        invoke<TimerMap>('mods_ptb_traps', { path: gameRoot }),
        invoke<TesterMap>('mods_ptb_testers', { path: gameRoot }),
        invoke<TimerMap>('mods_ptb_cooldown', { path: gameRoot }),
      ])
      setTimerLoaded(timer)
      setTimerDraft(draftFrom(timer))
      setAliensLoaded(aliens)
      setAliensDraft(draftFrom(aliens))
      setTrapsLoaded(traps)
      setTrapsDraft(draftFrom(traps))
      setTestersLoaded(testers)
      setTestersDraft(testersDraftFrom(testers))
      setCooldownLoaded(cooldown)
      setCooldownDraft(draftFrom(cooldown))
      setTimerError('')
      setAliensError('')
      setTrapsError('')
      setTestersError('')
      setCooldownError('')
      onNotice('Gameplay values saved.')
    } catch (error) {
      onNotice(errorMessage(error))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="ptb-action-mods">
      <div className="ptb-action-toggles">
        <button
          type="button"
          role="switch"
          className="ptb-switch"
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

      <div className="ptb-tuning">
        <div className="ptb-tuning-head">
          <span className="ptb-tuning-title">Gameplay</span>
          <label className="ptb-players-pick">
            <span className="ptb-players-pick-label">Players</span>
            <select
              className="ptb-players-select"
              value={players}
              onChange={(event) => setPlayers(Number(event.target.value))}
              disabled={busy}
            >
              {PLAYER_COUNTS.map((count) => (
                <option key={count} value={count}>
                  {count} players
                </option>
              ))}
            </select>
          </label>
          <span className="ptb-tuning-status" data-tone={tuningChangeCount ? 'changed' : undefined}>
            {tuningState}
          </span>
          {tuningChangeCount > 0 && (
            <button
              type="button"
              className="button ptb-action-mod-save"
              onClick={() => void saveTuning()}
              disabled={!canSaveTuning}
            >
              Save
            </button>
          )}
        </div>

        <div className="ptb-step-grid" data-cols="4">
          {settings.map((setting) => {
            const { invalid, changed } = cellState(
              setting.raw,
              setting.loaded?.[key],
              setting.min,
              setting.max,
            )
            return (
              <StepperCell
                key={setting.id}
                id={setting.id}
                label={setting.label}
                unit={setting.unit}
                raw={setting.raw}
                fallback={setting.loaded?.[key]}
                min={setting.min}
                max={setting.max}
                changed={changed}
                invalid={invalid}
                disabled={busy || setting.loaded === null}
                ariaLabel={`${setting.label} for ${players} players`}
                onChange={setting.onChange}
              />
            )
          })}
        </div>

        <span className="ptb-tuning-title">Testers</span>
        <div className="ptb-step-grid" data-cols="5">
          {TEST_PODS.map((pod) => {
            const raw = testersDraft[pod.id]?.[key] ?? ''
            const { invalid, changed } = cellState(
              raw,
              testersLoaded?.[pod.id]?.[key],
              TESTERS_MIN,
              TESTERS_MAX,
            )
            return (
              <StepperCell
                key={pod.id}
                id={`ptb-action-testers-${pod.id}-${key}`}
                label={pod.label}
                raw={raw}
                fallback={testersLoaded?.[pod.id]?.[key]}
                min={TESTERS_MIN}
                max={TESTERS_MAX}
                changed={changed}
                invalid={invalid}
                disabled={busy || testersLoaded === null}
                ariaLabel={`Testers in ${pod.label} for ${players} players`}
                onChange={(next) =>
                  setTestersDraft((current) => ({
                    ...current,
                    [pod.id]: { ...(current[pod.id] ?? {}), [key]: next },
                  }))
                }
              />
            )
          })}
        </div>
      </div>

      {(tuningIssues.length > 0 ||
        timerError ||
        aliensError ||
        trapsError ||
        testersError ||
        cooldownError ||
        introError) && (
        <div className="ptb-mod-error">
          {tuningIssues[0] ||
            timerError ||
            aliensError ||
            trapsError ||
            testersError ||
            cooldownError ||
            introError}
        </div>
      )}
    </div>
  )
}
