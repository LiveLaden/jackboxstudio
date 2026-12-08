import { useEffect, useMemo, useRef, useState } from 'react'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { open, save } from '@tauri-apps/plugin-dialog'
import PtbInstallPanel, { type PtbProgress } from './PtbInstallPanel'
import PtbMark from './PtbMark'
import PtbPromptEditor from './PtbPromptEditor'
import { PtbActionMods } from './PtbMods'
import GameActionCard from '../GameActionCard'
import type { ActionStatus } from '../GameActionCard'
import { PtbGameMark } from '../icons/GameMarks'
import {
  MAX_PACK_PROMPTS,
  POOL_META,
  PTB_KINDS,
  blankPrompt,
  isPtbPack,
  normalizePack,
  promptIssues,
  promptSummary,
  readSavedPack,
  savePack,
  testPack,
  toWirePack,
  validatePack,
} from './types'
import type { PtbInstallStatus, PtbKind, PtbPack } from './types'
import { readChosenSid } from '../voiceSettings'
import { getRecentPacks, rememberPack, seedRecentPack } from '../recentPacks'
import type { RecentPack } from '../recentPacks'
import './ptb.css'

// Mirrors PTB_INSTALL_READY in src-tauri/src/lib.rs. Flip both together.
const PTB_INSTALL_READY = true

// Pool collapse state lives apart from the draft so loading a pack keeps it.
const COLLAPSE_STORAGE_KEY = 'jackbox-studio-ptb-collapsed-v1'
// Pools longer than this start collapsed; short pools stay open.
const COLLAPSE_AFTER = 12

function readCollapsedPools(): Partial<Record<PtbKind, boolean>> {
  try {
    const saved = localStorage.getItem(COLLAPSE_STORAGE_KEY)
    if (!saved) return {}
    const parsed: unknown = JSON.parse(saved)
    if (!parsed || typeof parsed !== 'object') return {}
    const result: Partial<Record<PtbKind, boolean>> = {}
    for (const kind of PTB_KINDS) {
      const value = (parsed as Record<string, unknown>)[kind]
      if (typeof value === 'boolean') result[kind] = value
    }
    return result
  } catch {
    return {}
  }
}

function PtbApp({ view = 'pack' }: { view?: 'pack' | 'action' }) {
  const [pack, setPack] = useState<PtbPack>(readSavedPack)
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [notice, setNotice] = useState('')
  const [game, setGame] = useState<PtbInstallStatus | null>(null)
  const [gameError, setGameError] = useState('')
  const [gameChecking, setGameChecking] = useState(() => isTauri())
  const [busy, setBusy] = useState(false)
  /** True only while an install writes files, so the progress bar is not shown for other busy work. */
  const [installing, setInstalling] = useState(false)
  /** Latest `ptb-install-progress` event, cleared when the install ends. */
  const [progress, setProgress] = useState<PtbProgress | null>(null)
  /** Append keeps the vanilla prompts; replace makes the pack the whole pool. Replace is the recommended default. */
  const [installMode, setInstallMode] = useState<'append' | 'replace'>('replace')
  const [collapsedPools, setCollapsedPools] = useState(readCollapsedPools)
  /**
   * Saved/loaded packs shown in the action card picker, newest first. The
   * restored draft is seeded in too, so the picker highlights it on startup
   * even when it was never saved or loaded from a file on this device.
   */
  const [recentPacks, setRecentPacks] = useState<RecentPack[]>(() =>
    pack.prompts.length
      ? seedRecentPack('ptb', { name: pack.name, packId: pack.packId })
      : getRecentPacks('ptb'),
  )
  const importInput = useRef<HTMLInputElement>(null)

  const issues = useMemo(() => validatePack(pack), [pack])
  /** Every pool the pack touches has an Easy, Medium and Hard prompt, so replace can swap it in. */
  const replaceCoverage = useMemo(() => {
    const phases = new Map<PtbKind, Set<number>>()
    for (const prompt of pack.prompts) {
      const seen = phases.get(prompt.kind) ?? new Set<number>()
      if (prompt.difficulty !== null) seen.add(prompt.difficulty)
      phases.set(prompt.kind, seen)
    }
    return (
      phases.size > 0 &&
      [...phases.values()].every((seen) => [0, 1, 2].every((phase) => seen.has(phase)))
    )
  }, [pack.prompts])
  const selectedPrompt = pack.prompts.find((prompt) => prompt.id === selectedId)
  const groups = useMemo(
    () =>
      PTB_KINDS.map((kind) => ({
        kind,
        meta: POOL_META[kind],
        items: pack.prompts.filter((prompt) => prompt.kind === kind),
      })),
    [pack.prompts],
  )
  const readyCount = useMemo(
    () => pack.prompts.filter((prompt) => promptIssues(prompt).length === 0).length,
    [pack.prompts],
  )
  const selectedPoolIndex = selectedPrompt
    ? pack.prompts
        .filter((prompt) => prompt.kind === selectedPrompt.kind)
        .findIndex((prompt) => prompt.id === selectedPrompt.id)
    : 0

  const actionStatus: ActionStatus[] = []
  if (game) {
    const totalInGame = PTB_KINDS.reduce((total, kind) => total + game.perTypeCounts[kind], 0)
    actionStatus.push({
      done: true,
      title: 'Game files found',
      detail: `${totalInGame.toLocaleString()} prompts in the bank · ${game.customCount} custom`,
    })
    if (game.needsAttention) {
      actionStatus.push({
        done: false,
        title: 'Needs attention',
        detail: game.warnings[0] ?? 'Review the backup under Question pack',
      })
    } else if (game.installed) {
      actionStatus.push({
        done: true,
        title: `${game.packName ?? 'Custom pack'} is applied`,
        detail: `${game.customCount} custom prompt${game.customCount === 1 ? '' : 's'}`,
      })
    } else {
      actionStatus.push({
        done: false,
        title: 'No pack applied',
        detail: 'Your game is currently unchanged',
      })
    }
  } else {
    actionStatus.push({
      done: false,
      title: 'Game folder needed',
      detail: gameError || 'Choose the game folder to continue',
    })
  }

  const actionBadge = game?.needsAttention
    ? { label: 'ATTENTION', on: false }
    : game?.installed
      ? { label: 'MOD ACTIVE', on: true }
      : game
        ? { label: 'READY', on: true }
        : { label: 'NOT FOUND', on: false }

  const installModeControl = (
    <div className="rail-section ptb-install-mode">
      <div className="rail-kicker">INSTALL MODE</div>
      <div className="ptb-segmented" role="group" aria-label="Install mode">
        <button
          type="button"
          className="ptb-segment"
          aria-pressed={installMode === 'replace'}
          onClick={() => setInstallMode('replace')}
          disabled={busy}
        >
          Replace pool
        </button>
        <button
          type="button"
          className="ptb-segment"
          aria-pressed={installMode === 'append'}
          onClick={() => setInstallMode('append')}
          disabled={busy}
        >
          Append prompts
        </button>
      </div>
      {installMode === 'replace' ? (
        <div className="ptb-warning">Vanilla prompts come back when you Restore.</div>
      ) : (
        <div className="ptb-warning">Your prompts join the built-in pools.</div>
      )}
    </div>
  )

  const installPanel = (
    <PtbInstallPanel
      mode={installMode}
      fullCoverage={replaceCoverage}
      game={game}
      gameError={gameError}
      checking={gameChecking}
      busy={busy}
      installing={installing}
      progress={progress}
      issueCount={issues.length}
      installReady={PTB_INSTALL_READY}
      onChooseGame={() => void chooseGameFolder()}
      onInstall={() => void installPack()}
      onRestore={() => void restorePack()}
      onPlay={() => void playGame()}
    />
  )

  useEffect(() => {
    savePack(pack)
  }, [pack])

  useEffect(() => {
    try {
      localStorage.setItem(COLLAPSE_STORAGE_KEY, JSON.stringify(collapsedPools))
    } catch {
      // A full or unavailable storage should not break editing.
    }
  }, [collapsedPools])

  useEffect(() => {
    if (!isTauri()) return
    void invoke<PtbInstallStatus | null>('detect_ptb_install')
      .then((status) => {
        setGame(status)
        setGameError('')
      })
      .catch((error) => {
        setGame(null)
        setGameError(String(error))
      })
      .finally(() => setGameChecking(false))
  }, [])

  useEffect(() => {
    if (!notice) return
    const timer = window.setTimeout(() => setNotice(''), 4000)
    return () => window.clearTimeout(timer)
  }, [notice])

  // Subscribe to install progress only while an install runs.
  useEffect(() => {
    if (!installing || !isTauri()) return
    let disposed = false
    let unlisten: (() => void) | undefined
    void listen<PtbProgress>('ptb-install-progress', (event) => {
      if (!disposed) setProgress(event.payload)
    })
      .then((stop) => {
        if (disposed) stop()
        else unlisten = stop
      })
      .catch(() => {
        // Progress events are best-effort; install errors still surface from invoke.
      })
    return () => {
      disposed = true
      unlisten?.()
      setProgress(null)
    }
  }, [installing])

  function updatePack(patch: Partial<PtbPack>) {
    setPack((current) => ({ ...current, ...patch }))
  }

  /** The stored choice wins; until then a pool collapses only when it gets long. */
  function poolCollapsed(kind: PtbKind, count: number): boolean {
    return collapsedPools[kind] ?? count > COLLAPSE_AFTER
  }

  function togglePool(kind: PtbKind, count: number) {
    setCollapsedPools((current) => ({
      ...current,
      [kind]: !(current[kind] ?? count > COLLAPSE_AFTER),
    }))
  }

  function addPrompt(kind: PtbKind) {
    if (pack.prompts.length >= MAX_PACK_PROMPTS) {
      setNotice(`A pack can contain at most ${MAX_PACK_PROMPTS} prompts.`)
      return
    }
    const prompt = blankPrompt(kind)
    setPack((current) => ({ ...current, prompts: [...current.prompts, prompt] }))
    setCollapsedPools((current) => ({ ...current, [kind]: false }))
    setSelectedId(prompt.id)
  }

  function updatePrompt(next: PtbPack['prompts'][number]) {
    setPack((current) => ({
      ...current,
      prompts: current.prompts.map((prompt) => (prompt.id === next.id ? next : prompt)),
    }))
  }

  function deletePrompt(id: string) {
    setPack((current) => ({
      ...current,
      prompts: current.prompts.filter((prompt) => prompt.id !== id),
    }))
    if (selectedId === id) setSelectedId(null)
  }

  function acceptImported(value: unknown, path?: string) {
    if (!isPtbPack(value)) {
      setNotice('That file is not a supported Push the Button prompt pack.')
      return
    }
    if (
      pack.prompts.length &&
      !window.confirm(
        'Load this pack and replace the current one? Export your current pack first if you want to keep a copy.',
      )
    ) {
      return
    }
    const imported = normalizePack(value)
    setPack(imported)
    setSelectedId(imported.prompts[0]?.id ?? null)
    if (path) {
      setRecentPacks(
        rememberPack('ptb', { name: imported.name, packId: imported.packId, path }),
      )
    }
    setNotice(
      `Loaded ${imported.prompts.length} prompt${imported.prompts.length === 1 ? '' : 's'}.`,
    )
  }

  function loadTestPack() {
    if (
      !window.confirm(
        'Replace the current draft with the test pack? Your current prompts will be overwritten.',
      )
    ) {
      return
    }
    const next = testPack()
    setPack(next)
    setSelectedId(next.prompts[0]?.id ?? null)
    setNotice('Loaded the test pack. Every pool and difficulty is covered, ready to install.')
  }

  /** Pack section default: the same built-in test pack, confirmed only over a non-empty draft. */
  function loadDefaultPack() {
    if (
      pack.prompts.length &&
      !window.confirm(
        'Replace the current draft with the default test pack? Your current prompts will be overwritten.',
      )
    ) {
      return
    }
    const next = testPack()
    setPack(next)
    setSelectedId(next.prompts[0]?.id ?? null)
    setRecentPacks(
      rememberPack('ptb', { name: next.name, packId: next.packId, path: '' }),
    )
    setNotice('Loaded the default test pack. Every pool and difficulty is covered, ready to install.')
  }

  /** Reads a pack file from disk and loads it; shared by the dialog and recents. */
  async function loadPackAtPath(path: string) {
    try {
      setBusy(true)
      const imported = await invoke<PtbPack>('load_ptb_pack', { path })
      acceptImported(imported, path)
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error))
    } finally {
      setBusy(false)
    }
  }

  async function choosePack() {
    if (!isTauri()) {
      importInput.current?.click()
      return
    }
    try {
      const path = await open({
        title: 'Load Push the Button prompt pack',
        multiple: false,
        filters: [{ name: 'Push the Button prompt pack', extensions: ['ptbpack', 'json'] }],
      })
      if (!path || Array.isArray(path)) return
      await loadPackAtPath(path)
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error))
    }
  }

  async function importPack(file?: File) {
    if (!file) return
    try {
      acceptImported(JSON.parse(await file.text()))
    } catch {
      setNotice('Could not read that package. Check that it is valid JSON.')
    } finally {
      if (importInput.current) importInput.current.value = ''
    }
  }

  async function exportPack() {
    const problems = validatePack(pack)
    if (problems.length) {
      setNotice(problems[0])
      return
    }
    const wirePack = toWirePack(pack)
    const filename = `${
      pack.name
        .trim()
        .replace(/[^a-z0-9-_]+/gi, '-')
        .replace(/^-|-$/g, '') || 'ptb-pack'
    }.ptbpack`
    try {
      if (isTauri()) {
        const path = await save({
          title: 'Export Push the Button prompt pack',
          defaultPath: filename,
          filters: [{ name: 'Push the Button prompt pack', extensions: ['ptbpack', 'json'] }],
        })
        if (!path) return
        await invoke('save_ptb_pack', { path, pack: wirePack })
        setRecentPacks(
          rememberPack('ptb', { name: pack.name, packId: pack.packId, path }),
        )
      } else {
        const blob = new Blob([JSON.stringify(wirePack, null, 2)], {
          type: 'application/json',
        })
        const url = URL.createObjectURL(blob)
        const link = document.createElement('a')
        link.href = url
        link.download = filename
        link.click()
        URL.revokeObjectURL(url)
      }
      setNotice('Prompt pack exported.')
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error))
    }
  }

  async function chooseGameFolder() {
    if (!isTauri()) {
      setNotice('Folder selection is available in the desktop launcher.')
      return
    }
    try {
      const selected = await open({
        title: 'Choose The Jackbox Party Pack 6 folder',
        directory: true,
        multiple: false,
      })
      if (!selected || Array.isArray(selected)) return
      setBusy(true)
      const status = await invoke<PtbInstallStatus>('inspect_ptb_install', { path: selected })
      setGame(status)
      setGameError('')
      setNotice('Push the Button game folder connected.')
    } catch (error) {
      setGameError(String(error))
      setNotice(error instanceof Error ? error.message : String(error))
    } finally {
      setBusy(false)
    }
  }

  async function installPack() {
    if (!PTB_INSTALL_READY) {
      setNotice('Installing is paused until the Push the Button prompt pipeline is verified in-game.')
      return
    }
    const problems = validatePack(pack)
    if (problems.length) {
      setNotice(problems[0])
      return
    }
    if (!game) {
      setNotice('Choose your Jackbox Party Pack 6 folder first.')
      return
    }
    const count = pack.prompts.length
    const plural = count === 1 ? '' : 's'
    const replacing = installMode === 'replace'
    const confirmed = window.confirm(
      replacing
        ? `Replace the built-in Push the Button pools with ${count} custom prompt${plural}?\n\nRemoves all vanilla prompts from the covered pools until you Restore. Your pack must cover Easy/Medium/Hard for every pool it replaces. Close Push the Button first.`
        : `Append ${count} custom prompt${plural} to the built-in Push the Button pools?\n\nVanilla prompts stay in the game. The launcher backs up the four pool index files first. Your prompts may not appear in every game.\n\nClose Push the Button before continuing.`,
    )
    if (!confirmed) return
    try {
      setBusy(true)
      setInstalling(true)
      const status = await invoke<PtbInstallStatus>(
        replacing ? 'apply_ptb_pack_replace' : 'apply_ptb_pack',
        {
          path: game.gameRoot,
          pack: toWirePack(pack),
          sid: readChosenSid(),
        },
      )
      setGame(status)
      setNotice(
        status.warnings.length
          ? `Installed the prompts. ${status.warnings[0]}`
          : replacing
            ? `Replaced the covered pools with ${count} prompt${plural}. Restore brings the vanilla prompts back.`
            : `Installed ${count} prompt${plural}. The four pool files were backed up.`,
      )
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error))
    } finally {
      setInstalling(false)
      setBusy(false)
    }
  }

  async function playGame() {
    try {
      setBusy(true)
      await invoke('launch_ptb')
      setNotice('Opening Push the Button…')
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error))
    } finally {
      setBusy(false)
    }
  }

  async function restorePack() {
    if (!game) return
    if (
      !window.confirm(
        'Restore the original Push the Button pool files? The four index files are checked against the backup before they are replaced.',
      )
    ) {
      return
    }
    try {
      setBusy(true)
      const status = await invoke<PtbInstallStatus>('restore_ptb_pack', { path: game.gameRoot })
      setGame(status)
      setNotice(
        status.needsAttention && status.warnings.length
          ? `Pool files restored; cleanup needs attention. ${status.warnings[0]}`
          : 'Original Push the Button prompts restored.',
      )
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error))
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
          <strong>{view === 'action' ? 'GAME ACTION' : 'PROMPT PACK'}</strong>
        </div>
        {view === 'pack' && (
          <div className="topbar-actions">
            <button
              className="button button-quiet"
              onClick={loadTestPack}
              disabled={busy}
              title="Replace the current draft with a ready-made test pack"
            >
              <span className="button-glyph">✦</span>
              Load test pack
            </button>
            <button className="button button-quiet" onClick={() => void choosePack()} disabled={busy}>
              <span className="button-glyph">↥</span>
              Load pack
            </button>
            <button className="button button-primary" onClick={() => void exportPack()}>
              <span className="button-glyph">↧</span>
              Export pack
            </button>
            <input
              ref={importInput}
              className="visually-hidden"
              type="file"
              accept=".ptbpack,.json,application/json"
              onChange={(event) => void importPack(event.target.files?.[0])}
            />
          </div>
        )}
      </header>

      {view === 'action' ? (
        <div className="install-page ptb-action-page">
          <GameActionCard
            kicker="THE JACKBOX PARTY PACK 6"
            gameName="Push the Button"
            mark={<PtbGameMark />}
            badge={actionBadge}
            packName={pack.name}
            packId={pack.packId}
            packDetail={`${pack.prompts.length} prompt${pack.prompts.length === 1 ? '' : 's'} loaded from this device`}
            busy={busy}
            onLoadPack={() => void choosePack()}
            onDefaultPack={loadDefaultPack}
            recentPacks={recentPacks}
            onLoadRecentPack={(path) => void loadPackAtPath(path)}
            status={actionStatus}
            onChooseGame={game ? undefined : () => void chooseGameFolder()}
            mode={installMode}
            onModeChange={setInstallMode}
            replaceLabel="Replace pool"
            appendLabel="Append prompts"
            modeHint={
              installMode === 'replace'
                ? 'Your prompts replace the covered pools. Restoring the original files brings the vanilla prompts back.'
                : 'Your prompts join the built-in pools and the vanilla prompts stay.'
            }
            mods={
              <PtbActionMods
                gameRoot={game?.gameRoot ?? null}
                checking={gameChecking}
                onNotice={setNotice}
              />
            }
            playLabel="Play Push the Button"
            onPlay={() => void playGame()}
          />
        </div>
      ) : (
      <div className="workspace ptb-workspace">
        <section className="content-column">
          <div className="pack-toolbar">
            <div className="pack-info">
              <span className="pack-indicator" />
              <input
                className="pack-name"
                aria-label="Prompt pack name"
                value={pack.name}
                onChange={(event) => updatePack({ name: event.target.value })}
                placeholder="Name this pack"
              />
              <span className="pack-divider" />
              <input
                className="pack-author"
                aria-label="Pack author"
                value={pack.author}
                onChange={(event) => updatePack({ author: event.target.value })}
                placeholder="Your name"
              />
            </div>
            <div className="pack-toolbar-side">
              <span className="autosave">
                <span className="save-check">✓</span> Saved on this device
              </span>
              <span className="pack-stat pack-stat-inline">
                <span className="stat-number">{String(pack.prompts.length).padStart(2, '0')}</span>
                <span className="stat-label">PROMPTS</span>
              </span>
            </div>
          </div>

          <div className="question-area ptb-prompt-area">
            <div className="section-heading">
              <h2>Prompts</h2>
              <button
                className="button button-add"
                onClick={() => addPrompt('writing')}
                disabled={pack.prompts.length >= MAX_PACK_PROMPTS}
              >
                <span>＋</span> Add prompt
              </button>
            </div>

            <div className="ptb-builder">
              <div className="ptb-prompt-list">
                {groups.map((group) => {
                  const collapsed = poolCollapsed(group.kind, group.items.length)
                  const itemsId = `ptb-pool-items-${group.kind}`
                  return (
                    <section
                      className="ptb-pool"
                      data-kind={group.kind}
                      data-collapsed={collapsed}
                      key={group.kind}
                      aria-label={`${group.meta.label} prompts`}
                    >
                      <div className="ptb-pool-head">
                        <button
                          type="button"
                          className="ptb-pool-toggle"
                          aria-expanded={!collapsed}
                          aria-controls={itemsId}
                          onClick={() => togglePool(group.kind, group.items.length)}
                          title={collapsed ? `Expand ${group.meta.label}` : `Collapse ${group.meta.label}`}
                        >
                          <span
                            className="ptb-pool-dot"
                            data-kind={group.kind}
                            aria-hidden="true"
                          />
                          <span className="ptb-pool-name">{group.meta.label}</span>
                          <span className="ptb-pool-count">{group.items.length}</span>
                        </button>
                        <button
                          className="ptb-pool-add"
                          onClick={() => addPrompt(group.kind)}
                          disabled={pack.prompts.length >= MAX_PACK_PROMPTS}
                          aria-label={`Add a ${group.meta.label} prompt`}
                          title={`Add a ${group.meta.label} prompt`}
                        >
                          +
                        </button>
                      </div>
                      <div className="ptb-pool-body" id={itemsId} inert={collapsed}>
                        <div className="ptb-pool-body-inner">
                          {group.items.length === 0 ? (
                            <div className="ptb-pool-empty">
                              No {group.meta.label.toLowerCase()} prompts yet
                            </div>
                          ) : (
                            <div className="ptb-pool-items">
                              {group.items.map((prompt, index) => {
                                const problemCount = promptIssues(prompt).length
                                return (
                                  <button
                                    key={prompt.id}
                                    className={`ptb-prompt-row${
                                      selectedId === prompt.id ? ' selected' : ''
                                    }`}
                                    onClick={() => setSelectedId(prompt.id)}
                                  >
                                    <span className="ptb-prompt-index">
                                      {String(index + 1).padStart(2, '0')}
                                    </span>
                                    <span className="ptb-prompt-copy">
                                      <span className="ptb-prompt-title">
                                        {prompt.text.trim() || 'New prompt'}
                                      </span>
                                      <span className="ptb-prompt-meta">
                                        {promptSummary(prompt)}
                                      </span>
                                    </span>
                                    <span
                                      className={`ptb-prompt-state${
                                        problemCount ? '' : ' ready'
                                      }`}
                                      aria-hidden="true"
                                    >
                                      {problemCount ? '!' : '✓'}
                                    </span>
                                  </button>
                                )
                              })}
                            </div>
                          )}
                        </div>
                      </div>
                    </section>
                  )
                })}
              </div>

              <div className="editor-card ptb-editor-card" data-kind={selectedPrompt?.kind}>
                {selectedPrompt ? (
                  <PtbPromptEditor
                    prompt={selectedPrompt}
                    poolIndex={selectedPoolIndex}
                    onChange={updatePrompt}
                    onDelete={() => deletePrompt(selectedPrompt.id)}
                    onNotice={setNotice}
                  />
                ) : (
                  <div className="editor-placeholder">
                    <span className="placeholder-icon ptb-placeholder-mark">
                      <PtbMark />
                    </span>
                    <strong>Select a prompt to edit</strong>
                  </div>
                )}
              </div>
            </div>
          </div>

          <footer className="editor-footer">
            <span>
              {readyCount} of {pack.prompts.length} prompts ready to export
            </span>
            {issues.length > 0 && pack.prompts.length > 0 && (
              <button className="text-button" onClick={() => setNotice(issues[0])}>
                Review first issue <span>↗</span>
              </button>
            )}
          </footer>
        </section>

        <aside className="right-rail">
          {installModeControl}

          {installPanel}

          <div className="rail-divider" />

          <div className="rail-section share-panel">
            <div className="rail-icon">⇧</div>
            <h3>Share with your crew</h3>
            <button className="button button-share" onClick={() => void exportPack()}>
              Export prompt pack <span>↗</span>
            </button>
          </div>
        </aside>
      </div>
      )}

      {notice && (
        <div className="toast" role="status">
          {notice}
        </div>
      )}
    </>
  )
}

export default PtbApp
