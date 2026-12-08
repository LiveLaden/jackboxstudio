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

function timerIssue(players: number, raw: string): string | null {
  return rangeIssue(players, raw, MIN_MINUTES, MAX_MINUTES, 'minutes')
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
                <div className="ptb-timer-grid">
                  {PLAYER_COUNTS.map((players) => {
                    const key = String(players)
                    const raw = aliensDraft[key] ?? ''
                    const value = Number(raw)
                    const invalid =
                      raw.trim() !== '' &&
                      (!Number.isInteger(value) || value < ALIENS_MIN || value > ALIENS_MAX)
                    const changed =
                      raw.trim() !== '' && !invalid && value !== aliensLoaded?.[key]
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
                          min={ALIENS_MIN}
                          max={ALIENS_MAX}
                          step={1}
                          inputMode="numeric"
                          value={raw}
                          placeholder={
                            aliensLoaded?.[key] === undefined ? '–' : String(aliensLoaded[key])
                          }
                          onChange={(event) =>
                            setAliensDraft((current) => ({
                              ...current,
                              [key]: event.target.value,
                            }))
                          }
                          disabled={busy || aliensLoaded === null}
                          aria-label={`Aliens for ${players} players`}
                          aria-invalid={invalid}
                        />
                      </label>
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
                <div className="ptb-timer-grid">
                  {PLAYER_COUNTS.map((players) => {
                    const key = String(players)
                    const raw = trapsDraft[key] ?? ''
                    const value = Number(raw)
                    const invalid =
                      raw.trim() !== '' &&
                      (!Number.isInteger(value) || value < TRAPS_MIN || value > TRAPS_MAX)
                    const changed =
                      raw.trim() !== '' && !invalid && value !== trapsLoaded?.[key]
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
                          min={TRAPS_MIN}
                          max={TRAPS_MAX}
                          step={1}
                          inputMode="numeric"
                          value={raw}
                          placeholder={
                            trapsLoaded?.[key] === undefined ? '–' : String(trapsLoaded[key])
                          }
                          onChange={(event) =>
                            setTrapsDraft((current) => ({
                              ...current,
                              [key]: event.target.value,
                            }))
                          }
                          disabled={busy || trapsLoaded === null}
                          aria-label={`Traps per alien for ${players} players`}
                          aria-invalid={invalid}
                        />
                      </label>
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
                <div className="ptb-timer-grid">
                  {TEST_PODS.map((pod) => {
                    const key = String(testersPlayers)
                    const raw = testersDraft[pod.id]?.[key] ?? ''
                    const value = Number(raw)
                    const invalid =
                      raw.trim() !== '' &&
                      (!Number.isInteger(value) || value < TESTERS_MIN || value > TESTERS_MAX)
                    const changed =
                      raw.trim() !== '' && !invalid && value !== testersLoaded?.[pod.id]?.[key]
                    return (
                      <label
                        className="ptb-timer-row"
                        data-changed={changed}
                        data-invalid={invalid}
                        key={pod.id}
                      >
                        <span className="ptb-timer-players">{pod.label}</span>
                        <input
                          className="ptb-timer-input"
                          type="number"
                          min={TESTERS_MIN}
                          max={TESTERS_MAX}
                          step={1}
                          inputMode="numeric"
                          value={raw}
                          placeholder={
                            testersLoaded?.[pod.id]?.[key] === undefined
                              ? '–'
                              : String(testersLoaded[pod.id][key])
                          }
                          onChange={(event) =>
                            setTestersDraft((current) => ({
                              ...current,
                              [pod.id]: { ...(current[pod.id] ?? {}), [key]: event.target.value },
                            }))
                          }
                          disabled={busy || testersLoaded === null}
                          aria-label={`Testers in ${pod.label} for ${testersPlayers} players`}
                          aria-invalid={invalid}
                        />
                      </label>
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
                <div className="ptb-timer-grid">
                  {PLAYER_COUNTS.map((players) => {
                    const key = String(players)
                    const raw = cooldownDraft[key] ?? ''
                    const value = Number(raw)
                    const invalid =
                      raw.trim() !== '' &&
                      (!Number.isInteger(value) ||
                        value < COOLDOWN_MIN ||
                        value > COOLDOWN_MAX)
                    const changed =
                      raw.trim() !== '' && !invalid && value !== cooldownLoaded?.[key]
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
                          min={COOLDOWN_MIN}
                          max={COOLDOWN_MAX}
                          step={1}
                          inputMode="numeric"
                          value={raw}
                          placeholder={
                            cooldownLoaded?.[key] === undefined
                              ? '–'
                              : String(cooldownLoaded[key])
                          }
                          onChange={(event) =>
                            setCooldownDraft((current) => ({
                              ...current,
                              [key]: event.target.value,
                            }))
                          }
                          disabled={busy || cooldownLoaded === null}
                          aria-label={`Scanner cooldown for ${players} players`}
                          aria-invalid={invalid}
                        />
                      </label>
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

type PlayerMapRowProps = {
  gameRoot: string | null
  busy: boolean
  label: string
  getCommand: string
  setCommand: string
  payloadKey: string
  min: number
  max: number
  unit: string
  onNotice: (message: string) => void
}

/** One player-count chip grid on the action card, saved on its own. */
function PlayerMapRow({
  gameRoot,
  busy,
  label,
  getCommand,
  setCommand,
  payloadKey,
  min,
  max,
  unit,
  onNotice,
}: PlayerMapRowProps) {
  const [loaded, setLoaded] = useState<TimerMap | null>(null)
  const [draft, setDraft] = useState<Record<string, string>>({})
  const [error, setError] = useState('')
  const [saving, setSaving] = useState(false)

  useEffect(() => {
    if (!gameRoot) return
    let disposed = false
    void invoke<TimerMap>(getCommand, { path: gameRoot })
      .then((values) => {
        if (disposed) return
        setLoaded(values)
        setDraft(draftFrom(values))
        setError('')
      })
      .catch((caught) => {
        if (disposed) return
        setLoaded(null)
        setError(errorMessage(caught))
      })
    return () => {
      disposed = true
    }
  }, [gameRoot, getCommand])

  const issues = playerIssues(draft, min, max, unit)
  const changes = playerChanges(draft, loaded, min, max)

  async function save() {
    if (!gameRoot || !loaded) return
    if (issues.length) {
      onNotice(issues[0])
      return
    }
    if (!changes.length) return
    setSaving(true)
    try {
      await invoke(setCommand, {
        path: gameRoot,
        [payloadKey]: mapFromChanges(changes),
      })
      const values = await invoke<TimerMap>(getCommand, { path: gameRoot })
      setLoaded(values)
      setDraft(draftFrom(values))
      setError('')
      onNotice(`${label} saved.`)
    } catch (caught) {
      onNotice(errorMessage(caught))
    } finally {
      setSaving(false)
    }
  }

  const status = !gameRoot
    ? 'No game'
    : loaded === null
      ? error
        ? 'Unavailable'
        : 'Reading…'
      : changes.length
        ? `${changes.length} unsaved`
        : 'Saved'

  return (
    <div className="ptb-action-mod-row ptb-action-mod-time">
      <div className="ptb-action-mod-time-head">
        <span className="ptb-action-mod-label">{label}</span>
        <span
          className="ptb-action-mod-status"
          data-tone={changes.length ? 'changed' : undefined}
        >
          {status}
        </span>
        {changes.length > 0 && (
          <button
            type="button"
            className="button ptb-action-mod-save"
            onClick={() => void save()}
            disabled={busy || saving || issues.length > 0}
          >
            Save
          </button>
        )}
      </div>
      <div className="ptb-action-time" role="group" aria-label={`${label} by player count`}>
        {PLAYER_COUNTS.map((players) => {
          const key = String(players)
          const raw = draft[key] ?? ''
          const value = Number(raw)
          const invalid =
            raw.trim() !== '' &&
            (!Number.isInteger(value) || value < min || value > max)
          const changed = raw.trim() !== '' && !invalid && value !== loaded?.[key]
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
                min={min}
                max={max}
                step={1}
                inputMode="numeric"
                value={raw}
                placeholder={loaded?.[key] === undefined ? '–' : String(loaded[key])}
                onChange={(event) =>
                  setDraft((current) => ({ ...current, [key]: event.target.value }))
                }
                disabled={busy || saving || loaded === null}
                aria-label={`${label} for ${players} players`}
                aria-invalid={invalid}
              />
            </label>
          )
        })}
      </div>
      {(issues.length > 0 || error) && (
        <div className="ptb-mod-error">{issues[0] ?? error}</div>
      )}
    </div>
  )
}

type TestersRowProps = {
  gameRoot: string | null
  busy: boolean
  onNotice: (message: string) => void
}

/** Testers for one player count at a time, one chip per test pod. */
function TestersRow({ gameRoot, busy, onNotice }: TestersRowProps) {
  const [loaded, setLoaded] = useState<TesterMap | null>(null)
  const [draft, setDraft] = useState<Record<string, Record<string, string>>>({})
  const [players, setPlayers] = useState<number>(4)
  const [error, setError] = useState('')
  const [saving, setSaving] = useState(false)

  useEffect(() => {
    if (!gameRoot) return
    let disposed = false
    void invoke<TesterMap>('mods_ptb_testers', { path: gameRoot })
      .then((values) => {
        if (disposed) return
        setLoaded(values)
        setDraft(testersDraftFrom(values))
        setError('')
      })
      .catch((caught) => {
        if (disposed) return
        setLoaded(null)
        setError(errorMessage(caught))
      })
    return () => {
      disposed = true
    }
  }, [gameRoot])

  const issues = loaded
    ? TEST_PODS.flatMap((pod) =>
        playerIssues(draft[pod.id] ?? {}, TESTERS_MIN, TESTERS_MAX, 'testers').map(
          (issue) => `${pod.label}: ${issue}`,
        ),
      )
    : []
  const changes = loaded
    ? TEST_PODS.flatMap((pod) =>
        playerChanges(
          draft[pod.id] ?? {},
          loaded[pod.id] ?? {},
          TESTERS_MIN,
          TESTERS_MAX,
        ).map((change) => ({ pod: pod.id, ...change })),
      )
    : []

  async function save() {
    if (!gameRoot || !loaded) return
    if (issues.length) {
      onNotice(issues[0])
      return
    }
    if (!changes.length) return
    const testers: TesterMap = {}
    for (const change of changes) {
      testers[change.pod] = {
        ...(testers[change.pod] ?? {}),
        [String(change.players)]: change.to,
      }
    }
    setSaving(true)
    try {
      await invoke('mods_set_ptb_testers', { path: gameRoot, testers })
      const values = await invoke<TesterMap>('mods_ptb_testers', { path: gameRoot })
      setLoaded(values)
      setDraft(testersDraftFrom(values))
      setError('')
      onNotice('Testers saved.')
    } catch (caught) {
      onNotice(errorMessage(caught))
    } finally {
      setSaving(false)
    }
  }

  const status = !gameRoot
    ? 'No game'
    : loaded === null
      ? error
        ? 'Unavailable'
        : 'Reading…'
      : changes.length
        ? `${changes.length} unsaved`
        : 'Saved'

  return (
    <div className="ptb-action-mod-row ptb-action-mod-time">
      <div className="ptb-action-mod-time-head">
        <span className="ptb-action-mod-label">Testers</span>
        <select
          className="ptb-action-players-select"
          value={players}
          onChange={(event) => setPlayers(Number(event.target.value))}
          disabled={busy || saving}
          aria-label="Testers player count"
        >
          {PLAYER_COUNTS.map((count) => (
            <option key={count} value={count}>
              {count} players
            </option>
          ))}
        </select>
        <span
          className="ptb-action-mod-status"
          data-tone={changes.length ? 'changed' : undefined}
        >
          {status}
        </span>
        {changes.length > 0 && (
          <button
            type="button"
            className="button ptb-action-mod-save"
            onClick={() => void save()}
            disabled={busy || saving || issues.length > 0}
          >
            Save
          </button>
        )}
      </div>
      <div className="ptb-action-time" role="group" aria-label="Testers by pod">
        {TEST_PODS.map((pod) => {
          const key = String(players)
          const raw = draft[pod.id]?.[key] ?? ''
          const value = Number(raw)
          const invalid =
            raw.trim() !== '' &&
            (!Number.isInteger(value) || value < TESTERS_MIN || value > TESTERS_MAX)
          const changed =
            raw.trim() !== '' && !invalid && value !== loaded?.[pod.id]?.[key]
          return (
            <label
              className="ptb-action-time-chip"
              data-changed={changed}
              data-invalid={invalid}
              key={pod.id}
            >
              <span className="ptb-action-time-players">{pod.label}</span>
              <input
                className="ptb-action-time-input"
                type="number"
                min={TESTERS_MIN}
                max={TESTERS_MAX}
                step={1}
                inputMode="numeric"
                value={raw}
                placeholder={
                  loaded?.[pod.id]?.[key] === undefined
                    ? '–'
                    : String(loaded[pod.id][key])
                }
                onChange={(event) =>
                  setDraft((current) => ({
                    ...current,
                    [pod.id]: { ...(current[pod.id] ?? {}), [key]: event.target.value },
                  }))
                }
                disabled={busy || saving || loaded === null}
                aria-label={`Testers in ${pod.label} for ${players} players`}
                aria-invalid={invalid}
              />
            </label>
          )
        })}
      </div>
      {(issues.length > 0 || error) && (
        <div className="ptb-mod-error">{issues[0] ?? error}</div>
      )}
    </div>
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

      <PlayerMapRow
        gameRoot={gameRoot}
        busy={busy}
        label="Aliens"
        getCommand="mods_ptb_aliens"
        setCommand="mods_set_ptb_aliens"
        payloadKey="aliens"
        min={ALIENS_MIN}
        max={ALIENS_MAX}
        unit="aliens"
        onNotice={onNotice}
      />

      <PlayerMapRow
        gameRoot={gameRoot}
        busy={busy}
        label="Traps per alien"
        getCommand="mods_ptb_traps"
        setCommand="mods_set_ptb_traps"
        payloadKey="traps"
        min={TRAPS_MIN}
        max={TRAPS_MAX}
        unit="traps per alien"
        onNotice={onNotice}
      />

      <TestersRow gameRoot={gameRoot} busy={busy} onNotice={onNotice} />

      <PlayerMapRow
        gameRoot={gameRoot}
        busy={busy}
        label="Scanner cooldown"
        getCommand="mods_ptb_cooldown"
        setCommand="mods_set_ptb_cooldown"
        payloadKey="cooldown"
        min={COOLDOWN_MIN}
        max={COOLDOWN_MAX}
        unit="cooldown"
        onNotice={onNotice}
      />

      {introError && <div className="ptb-mod-error">{introError}</div>}
    </div>
  )
}

