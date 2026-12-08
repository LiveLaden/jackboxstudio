import { useEffect, useId, useMemo, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { open, save } from '@tauri-apps/plugin-dialog'
import PtbApp from './ptb/PtbApp'
import PtbMods from './ptb/PtbMods'
import GameActionCard from './GameActionCard'
import type { InstallMode } from './GameActionCard'
import { PtbGameMark, Tmp2GameMark } from './icons/GameMarks'
import TrashIcon from './icons/Trash'
import TitleBar from './TitleBar'
import VoicePreviewButton from './VoicePreviewButton'
import { readChosenSid } from './voiceSettings'
import { getRecentPacks, rememberPack, seedRecentPack } from './recentPacks'
import type { RecentPack } from './recentPacks'
import './App.css'

type Choice = { text: string; correct: boolean }
type Prompt = { id: string; text: string; questionAudio?: string; choices: Choice[] }
type InstallStatus = {
  gameRoot: string
  questionCount: number
  installed: boolean
  packName: string | null
  needsAttention: boolean
  testMode: boolean
  backupAvailable: boolean
  managedQuestionCount: number
  gameBuildId: string | null
  warnings: string[]
}
type QuestionPack = {
  format: 'tmp2-question-pack'
  version: 1
  game: 'trivia-murder-party-2'
  packId: string
  name: string
  author: string
  questions: Prompt[]
}
/** Payload of the `tmp2-install-progress` Tauri event. */
type InstallProgressEvent = { stage: string; current: number; total: number }

const STORAGE_KEY = 'tmp2-mod-launcher-pack-v1'
const INSTALLER_READY = false
// The reversible test-mode path is verified separately; normal pack Apply stays locked.
const TEST_INSTALL_READY = true
const MAX_PACK_QUESTIONS = 300
const blankPrompt = (): Prompt => ({
  id: crypto.randomUUID(),
  text: '',
  questionAudio: '',
  choices: [
    { text: '', correct: true },
    { text: '', correct: false },
    { text: '', correct: false },
    { text: '', correct: false },
  ],
})

const starterPack: QuestionPack = {
  format: 'tmp2-question-pack',
  version: 1,
  game: 'trivia-murder-party-2',
  packId: crypto.randomUUID(),
  name: 'Untitled question pack',
  author: '',
  questions: [],
}

/** A fresh empty draft for "Default pack"; no sample questions ship. */
function defaultPack(): QuestionPack {
  return {
    format: 'tmp2-question-pack',
    version: 1,
    game: 'trivia-murder-party-2',
    packId: crypto.randomUUID(),
    name: 'Untitled question pack',
    author: '',
    questions: [],
  }
}

function isPack(value: unknown): value is QuestionPack {
  if (!value || typeof value !== 'object') return false
  const pack = value as Partial<QuestionPack>
  return (
    pack.format === 'tmp2-question-pack' &&
    pack.version === 1 &&
    pack.game === 'trivia-murder-party-2' &&
    (pack.packId === undefined || typeof pack.packId === 'string') &&
    typeof pack.name === 'string' &&
    typeof pack.author === 'string' &&
    Array.isArray(pack.questions) &&
    pack.questions.every(
      (question) =>
        typeof question?.id === 'string' &&
        typeof question?.text === 'string' &&
        (question?.questionAudio === undefined || typeof question.questionAudio === 'string') &&
        Array.isArray(question?.choices) &&
        question.choices.length === 4 &&
        question.choices.every(
          (choice) =>
            typeof choice?.text === 'string' &&
            typeof choice?.correct === 'boolean',
        ),
    )
  )
}

function validatePack(pack: QuestionPack) {
  const problems: string[] = []
  if (!pack.name.trim()) problems.push('Give this pack a name.')
  if (!pack.questions.length) problems.push('Add at least one question.')
  if (pack.questions.length > MAX_PACK_QUESTIONS) {
    problems.push(`A pack can contain at most ${MAX_PACK_QUESTIONS} questions.`)
  }

  pack.questions.forEach((question, index) => {
    const number = index + 1
    if (!question.text.trim()) problems.push(`Question ${number} is empty.`)
    if (question.text.length > 300) problems.push(`Question ${number} is too long to display.`)
    if ((question.questionAudio ?? '').length > 500) {
      problems.push(`Question ${number} spoken version is too long.`)
    }
    if (question.choices.some((choice) => !choice.text.trim())) {
      problems.push(`Question ${number} needs four answer choices.`)
    }
    if (question.choices.some((choice) => choice.text.length > 150)) {
      problems.push(`Question ${number} has an answer choice that is too long.`)
    }
    if (question.choices.filter((choice) => choice.correct).length !== 1) {
      problems.push(`Question ${number} needs exactly one correct answer.`)
    }
  })

  return problems
}

function readSavedPack(): QuestionPack {
  try {
    const saved = localStorage.getItem(STORAGE_KEY)
    if (!saved) return starterPack
    const parsed: unknown = JSON.parse(saved)
    return isPack(parsed) ? normalizePack(parsed) : starterPack
  } catch {
    return starterPack
  }
}

function normalizePack(pack: QuestionPack): QuestionPack {
  return {
    ...pack,
    packId: pack.packId || crypto.randomUUID(),
    questions: pack.questions.map((question) => ({
      ...question,
      questionAudio: question.questionAudio ?? question.text,
    })),
  }
}

function Tmp2Mark() {
  const gradientId = `tmp2-mark-${useId().replace(/[^a-zA-Z0-9_-]/g, '')}`

  return (
    <svg className="tmp2-mark" viewBox="2 2 60 60" aria-hidden="true" focusable="false">
      <defs>
        <linearGradient id={gradientId} x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" className="tmp2-mark-shade-top" />
          <stop offset="1" className="tmp2-mark-shade-bottom" />
        </linearGradient>
      </defs>
      <g transform="rotate(-7 32 32)">
        <rect
          className="tmp2-mark-face"
          x="12"
          y="7"
          width="40"
          height="50"
          rx="10"
          fill={`url(#${gradientId})`}
        />
        <path
          className="tmp2-mark-glyph"
          d="M24.5 26.5C24.5 21.5 27.5 18 32 18c4.5 0 7.5 3.2 7.5 7.2 0 3.1-1.8 5-4.3 6.6-2 1.2-3.2 2.4-3.2 4.7"
        />
        <circle className="tmp2-mark-dot" cx="32" cy="43" r="3.7" />
      </g>
    </svg>
  )
}

function TestModeBanner({
  busy,
  onEndTest,
}: {
  busy: boolean
  onEndTest: () => void
}) {
  return (
    <div className="test-banner" role="status" aria-live="polite">
      <span className="test-banner-icon" aria-hidden="true">
        <Tmp2Mark />
      </span>
      <div className="test-banner-copy">
        <span className="test-banner-kicker">Test question is live</span>
        <strong>Only normal trivia is replaced — 24 copies of your test question.</strong>
        <span className="test-banner-detail">
          The final round and special minigames are untouched. Close TMP2 first, then open
          Trivia Murder Party 2 to see it. End the test to put the original questions back.
        </span>
      </div>
      <button className="button test-banner-button" onClick={onEndTest} disabled={busy}>
        {busy ? 'Working…' : 'End test / Restore original questions'}
      </button>
    </div>
  )
}

function installProgressLabel({ stage, current, total }: InstallProgressEvent): string {
  const count = total > 1 ? ` (${Math.min(current, total)}/${total})` : ''
  switch (stage) {
    case 'load-voice':
      return 'Loading the voice…'
    case 'synthesize':
      return `Generating voice lines${count}…`
    case 'backup':
      return 'Backing up…'
    case 'artifacts':
      return `Writing question bank${count}…`
    case 'indexes':
      return `Updating question bank${count}…`
    case 'finalize':
      return 'Finishing up…'
    default:
      return 'Working…'
  }
}

/** Slim install progress bar; stages without a count stay indeterminate. */
function InstallProgressBar({ progress }: { progress: InstallProgressEvent | null }) {
  if (!progress) return null
  const label = installProgressLabel(progress)
  const determinate =
    progress.stage !== 'load-voice' && progress.stage !== 'finalize' && progress.total > 0
  const current = Math.min(progress.current, progress.total)
  const percent = determinate ? Math.round((current / progress.total) * 100) : 0
  return (
    <div className="install-progress" aria-busy="true">
      <span className="install-progress-label">{label}</span>
      <div
        className="install-progress-track"
        role="progressbar"
        aria-label={label}
        aria-valuemin={determinate ? 0 : undefined}
        aria-valuemax={determinate ? progress.total : undefined}
        aria-valuenow={determinate ? current : undefined}
      >
        <span
          className={determinate ? 'install-progress-fill determinate' : 'install-progress-fill'}
          style={determinate ? { width: `${percent}%` } : undefined}
        />
      </div>
    </div>
  )
}

/**
 * In-place self-update control for the sidebar footer. Idle it stays quiet like
 * the old "Local-first" line; once an update exists it becomes the primary
 * action. This is the friend's whole update path, so every step guards against
 * double-clicks and reports failures inline instead of with an alert.
 */
type UpdatePhase =
  | { kind: 'idle' }
  | { kind: 'checking' }
  | { kind: 'up-to-date' }
  | { kind: 'failed' }
  | { kind: 'available'; version: string }
  | { kind: 'downloading'; version: string; percent: number | null }

function UpdateControl() {
  const [phase, setPhase] = useState<UpdatePhase>({ kind: 'idle' })
  const revertTimer = useRef<number | null>(null)
  const busy = phase.kind === 'checking' || phase.kind === 'downloading'

  useEffect(
    () => () => {
      if (revertTimer.current !== null) window.clearTimeout(revertTimer.current)
    },
    [],
  )

  /** Show a transient state, then fall back to `revertTo` after a beat. */
  const flash = (next: UpdatePhase, revertTo: UpdatePhase) => {
    setPhase(next)
    if (revertTimer.current !== null) window.clearTimeout(revertTimer.current)
    revertTimer.current = window.setTimeout(() => setPhase(revertTo), 3200)
  }

  async function checkNow() {
    if (busy) return
    if (!isTauri()) {
      flash({ kind: 'failed' }, { kind: 'idle' })
      return
    }
    setPhase({ kind: 'checking' })
    try {
      const { check } = await import('@tauri-apps/plugin-updater')
      const update = await check()
      if (!update) {
        flash({ kind: 'up-to-date' }, { kind: 'idle' })
        return
      }
      setPhase({ kind: 'available', version: update.version })
    } catch {
      flash({ kind: 'failed' }, { kind: 'idle' })
    }
  }

  async function install(version: string) {
    if (busy) return
    setPhase({ kind: 'downloading', version, percent: null })
    try {
      const [{ check }, { relaunch }] = await Promise.all([
        import('@tauri-apps/plugin-updater'),
        import('@tauri-apps/plugin-process'),
      ])
      const update = await check()
      if (!update) {
        flash({ kind: 'up-to-date' }, { kind: 'idle' })
        return
      }
      let total = 0
      let downloaded = 0
      await update.downloadAndInstall((event) => {
        if (event.event === 'Started') {
          total = event.data.contentLength ?? 0
          setPhase({ kind: 'downloading', version, percent: total > 0 ? 0 : null })
        } else if (event.event === 'Progress') {
          downloaded += event.data.chunkLength
          const percent = total > 0 ? Math.min(100, Math.round((downloaded / total) * 100)) : null
          setPhase({ kind: 'downloading', version, percent })
        } else if (event.event === 'Finished') {
          setPhase({ kind: 'downloading', version, percent: 100 })
        }
      })
      await relaunch()
    } catch {
      flash({ kind: 'failed' }, { kind: 'available', version })
    }
  }

  if (phase.kind === 'available') {
    return (
      <button
        className="update-control update-control-primary"
        onClick={() => void install(phase.version)}
        disabled={busy}
      >
        <span className="update-glyph" aria-hidden="true">↓</span>
        <span>Update to v{phase.version}</span>
      </button>
    )
  }

  if (phase.kind === 'downloading') {
    return (
      <div className="update-control update-control-busy" role="status" aria-live="polite">
        <span className="update-busy-row">
          <span className="update-dot" data-state="checking" aria-hidden="true" />
          <span>{phase.percent == null ? 'Downloading…' : `Downloading… ${phase.percent}%`}</span>
        </span>
        <span className="update-progress" aria-hidden="true">
          <span
            className={phase.percent == null ? 'update-progress-fill indeterminate' : 'update-progress-fill'}
            style={phase.percent == null ? undefined : { width: `${phase.percent}%` }}
          />
        </span>
      </div>
    )
  }

  const label =
    phase.kind === 'checking'
      ? 'Checking…'
      : phase.kind === 'up-to-date'
        ? 'App up to date'
        : phase.kind === 'failed'
          ? 'Update check failed · Retry'
          : 'Check for updates'

  return (
    <button
      className={`update-control${phase.kind === 'failed' ? ' update-control-error' : ''}`}
      onClick={() => void checkNow()}
      disabled={busy}
    >
      <span className="update-dot" data-state={phase.kind} aria-hidden="true" />
      <span>{label}</span>
    </button>
  )
}

function App() {
  const [pack, setPack] = useState<QuestionPack>(readSavedPack)
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [notice, setNotice] = useState('')
  const [tmp2Page, setTmp2Page] = useState<'editor' | 'install'>('install')
  const [ptbPage, setPtbPage] = useState<'pack' | 'mods' | 'action'>('action')
  /** The game whose card is expanded in the sidebar and whose workspace is shown. */
  const [activeGame, setActiveGame] = useState<'tmp2' | 'ptb'>('tmp2')
  const [game, setGame] = useState<InstallStatus | null>(null)
  const [gameError, setGameError] = useState('')
  const [gameChecking, setGameChecking] = useState(() => isTauri())
  const [busy, setBusy] = useState(false)
  /** Install mode for the normal pack apply; replace matches Push the Button. */
  const [tmp2InstallMode, setTmp2InstallMode] = useState<InstallMode>('replace')
  /** Latest `tmp2-install-progress` event, cleared when the work ends. */
  const [installProgress, setInstallProgress] = useState<InstallProgressEvent | null>(null)
  const importInput = useRef<HTMLInputElement>(null)
  /**
   * Saved/loaded packs shown in the action card picker, newest first. The
   * restored draft is seeded in too, so the picker highlights it on startup
   * even when it was never saved or loaded from a file on this device.
   */
  const [recentPacks, setRecentPacks] = useState<RecentPack[]>(() =>
    pack.questions.length
      ? seedRecentPack('tmp2', {
          name: pack.name,
          packId: pack.packId,
          count: pack.questions.length,
        })
      : getRecentPacks('tmp2'),
  )
  const selectedQuestion = pack.questions.find((item) => item.id === selectedId)
  const issues = useMemo(() => validatePack(pack), [pack])
  const readyCount = pack.questions.filter(
    (question) =>
      question.text.trim() &&
      question.choices.every((choice) => choice.text.trim()) &&
      question.choices.filter((choice) => choice.correct).length === 1,
  ).length
  const selectedQuestionReady =
    !!selectedQuestion &&
    selectedQuestion.text.trim().length > 0 &&
    selectedQuestion.choices.every((choice) => choice.text.trim()) &&
    selectedQuestion.choices.filter((choice) => choice.correct).length === 1
  const testEnabled =
    TEST_INSTALL_READY &&
    !!game &&
    !game.testMode &&
    !game.installed &&
    !game.needsAttention &&
    selectedQuestionReady &&
    !busy
  const testNote = !TEST_INSTALL_READY
    ? 'Test install is locked while speech audio and rollback are verified.'
    : !game
      ? 'Choose your Jackbox Party Pack 6 folder first.'
      : game.testMode
        ? 'A test is already running. End it before starting another.'
        : game.needsAttention
          ? 'The game install needs attention before a test can start.'
          : game.installed
            ? 'A custom pack is applied. Restore the original questions before testing.'
            : !selectedQuestionReady
              ? 'Finish this question first — four choices and exactly one correct answer.'
              : null
  const tmp2CardStatus = gameChecking
    ? 'Checking for the game…'
    : game
      ? game.testMode
        ? 'Test question live'
        : game.needsAttention
          ? 'Needs attention'
          : game.installed
            ? game.managedQuestionCount > 0
              ? `${game.managedQuestionCount} custom question${game.managedQuestionCount === 1 ? '' : 's'}`
              : 'Custom pack applied'
            : `Game found · ${game.questionCount.toLocaleString()} questions`
      : 'Game not found'

  useEffect(() => {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(pack))
  }, [pack])

  useEffect(() => {
    if (!isTauri()) return
    void invoke<InstallStatus | null>('detect_tmp2_install')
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
    const timer = window.setTimeout(() => setNotice(''), 3500)
    return () => window.clearTimeout(timer)
  }, [notice])

  // Subscribe while apply/test work runs; the backend only emits during installs.
  useEffect(() => {
    if (!busy || !isTauri()) return
    let disposed = false
    let unlisten: (() => void) | undefined
    void listen<InstallProgressEvent>('tmp2-install-progress', (event) => {
      if (!disposed) setInstallProgress(event.payload)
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
      setInstallProgress(null)
    }
  }, [busy])

  function updatePack(patch: Partial<QuestionPack>) {
    setPack((current) => ({ ...current, ...patch }))
  }

  function addQuestion() {
    if (pack.questions.length >= MAX_PACK_QUESTIONS) {
      setNotice(`A pack can contain at most ${MAX_PACK_QUESTIONS} questions.`)
      return
    }
    const question = blankPrompt()
    setPack((current) => ({ ...current, questions: [...current.questions, question] }))
    setSelectedId(question.id)
    setTmp2Page('editor')
  }

  function updateQuestion(next: Prompt) {
    setPack((current) => ({
      ...current,
      questions: current.questions.map((question) =>
        question.id === next.id ? next : question,
      ),
    }))
  }

  function deleteQuestion(id: string) {
    setPack((current) => ({
      ...current,
      questions: current.questions.filter((question) => question.id !== id),
    }))
    if (selectedId === id) setSelectedId(null)
  }

  async function exportPack() {
    const problems = validatePack(pack)
    if (problems.length) {
      setNotice(problems[0])
      return
    }
    const filename = `${pack.name.trim().replace(/[^a-z0-9-_]+/gi, '-').replace(/^-|-$/g, '') || 'tmp2-pack'}.tmp2pack`
    try {
      if (isTauri()) {
        const path = await save({
          title: 'Export TMP2 question pack',
          defaultPath: filename,
          filters: [{ name: 'TMP2 question pack', extensions: ['tmp2pack', 'json'] }],
        })
        if (!path) return
        await invoke('save_question_pack', { path, pack })
        setRecentPacks(
          rememberPack('tmp2', {
            name: pack.name,
            packId: pack.packId,
            path,
            count: pack.questions.length,
          }),
        )
      } else {
        const blob = new Blob([JSON.stringify(pack, null, 2)], { type: 'application/json' })
        const url = URL.createObjectURL(blob)
        const link = document.createElement('a')
        link.href = url
        link.download = filename
        link.click()
        URL.revokeObjectURL(url)
      }
      setNotice('Question pack exported.')
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error))
    }
  }

  function acceptImported(value: unknown, path?: string) {
    if (!isPack(value)) {
      setNotice('That file is not a supported TMP2 question pack.')
      return
    }
    if (pack.questions.length && !window.confirm('Load this pack and replace the current one? Export your current pack first if you want to keep a copy.')) {
      return
    }
    const imported = normalizePack(value)
    setPack(imported)
    setSelectedId(imported.questions[0]?.id ?? null)
    if (path) {
      setRecentPacks(
        rememberPack('tmp2', {
          name: imported.name,
          packId: imported.packId,
          path,
          count: imported.questions.length,
        }),
      )
    }
    setNotice(`Loaded ${imported.questions.length} question${imported.questions.length === 1 ? '' : 's'}.`)
  }

  function loadDefaultPack() {
    if (
      pack.questions.length &&
      !window.confirm(
        'Replace the current draft with the default pack? Your current questions will be overwritten.',
      )
    ) {
      return
    }
    const next = defaultPack()
    setPack(next)
    setSelectedId(next.questions[0]?.id ?? null)
    setRecentPacks(
      rememberPack('tmp2', {
        name: next.name,
        packId: next.packId,
        path: '',
        count: next.questions.length,
      }),
    )
    setNotice('Started an empty question pack.')
  }

  /** Reads a pack file from disk and loads it; shared by the dialog and recents. */
  async function loadPackAtPath(path: string) {
    try {
      setBusy(true)
      const imported = await invoke<QuestionPack>('load_question_pack', { path })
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
        title: 'Load TMP2 question pack',
        multiple: false,
        filters: [{ name: 'TMP2 question pack', extensions: ['tmp2pack', 'json'] }],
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
      const status = await invoke<InstallStatus>('inspect_tmp2_install', { path: selected })
      setGame(status)
      setGameError('')
      setNotice('TMP2 game folder connected.')
    } catch (error) {
      setGameError(String(error))
      setNotice(error instanceof Error ? error.message : String(error))
    } finally {
      setBusy(false)
    }
  }

  async function applyPack() {
    if (!INSTALLER_READY) {
      setNotice('Installing is paused until TMP2 speech audio and sidecar files are verified.')
      return
    }
    const problems = validatePack(pack)
    if (problems.length) {
      setNotice(problems[0])
      return
    }
    if (!game) {
      setNotice('Choose your Jackbox Party Pack 6 folder first.')
      setTmp2Page('install')
      return
    }
    const replacing = tmp2InstallMode === 'replace'
    const count = pack.questions.length
    const confirmed = window.confirm(
      replacing
        ? `Replace the built-in TMP2 trivia pool with ${count} custom question${count === 1 ? '' : 's'} from ${pack.name}? The launcher backs up the original question file first, and restoring it brings the built-in questions back. Close TMP2 before continuing.`
        : `Append ${count} custom question${count === 1 ? '' : 's'} from ${pack.name} to the built-in TMP2 trivia pool? The launcher backs up the original question file first. Close TMP2 before continuing.`,
    )
    if (!confirmed) return
    try {
      setBusy(true)
      const status = await invoke<InstallStatus>('apply_question_pack', {
        path: game.gameRoot,
        pack,
        mode: tmp2InstallMode,
        sid: readChosenSid(),
      })
      setGame(status)
      setNotice(
        status.warnings.length
          ? `Applied the pack. ${status.warnings[0]}`
          : `Applied ${pack.questions.length} question${pack.questions.length === 1 ? '' : 's'}. Original file backed up.`,
      )
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error))
    } finally {
      setBusy(false)
    }
  }

  async function testSelectedQuestion() {
    if (!TEST_INSTALL_READY) {
      setNotice('Test install is paused until TMP2 speech audio and rollback are verified.')
      return
    }
    if (!selectedQuestion) return
    if (!game) {
      setNotice('Choose your Jackbox Party Pack 6 folder first.')
      setTmp2Page('install')
      return
    }
    const promptText = selectedQuestion.text.trim()
    const confirmed = window.confirm(
      `Test this question in TMP2?\n\nThis temporarily replaces only the normal trivia pool with 24 copies of "${promptText}". The final round and special minigames stay as they are.\n\nClose TMP2 before continuing. The launcher backs up your original question bank, and "End test" puts it back.`,
    )
    if (!confirmed) return
    try {
      setBusy(true)
      const status = await invoke<InstallStatus>('apply_test_question', {
        path: game.gameRoot,
        sourcePackId: pack.packId,
        sourcePackName: pack.name,
        prompt: selectedQuestion,
        sid: readChosenSid(),
      })
      setGame(status)
      setNotice(
        status.warnings.length
          ? `Test question is live. ${status.warnings[0]}`
          : 'Test question is live. Close TMP2 before opening it again.',
      )
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error))
    } finally {
      setBusy(false)
    }
  }

  async function restoreGame() {
    if (!game) return
    if (!window.confirm('Restore the original TMP2 question file? The current file is checked before it is replaced.')) return
    try {
      setBusy(true)
      const status = await invoke<InstallStatus>('restore_tmp2_questions', { path: game.gameRoot })
      setGame(status)
      setNotice(
        status.needsAttention && status.warnings.length
          ? `Question bank restored; cleanup needs attention. ${status.warnings[0]}`
          : 'Original TMP2 questions restored.',
      )
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error))
    } finally {
      setBusy(false)
    }
  }

  async function playTmp2() {
    try {
      setBusy(true)
      await invoke('launch_tmp2')
      setNotice('Opening Trivia Murder Party 2…')
    } catch (error) {
      setNotice(error instanceof Error ? error.message : String(error))
    } finally {
      setBusy(false)
    }
  }

  async function playPtb() {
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

  /**
   * One game card is expanded at a time, and the expanded card is always the
   * active game. Clicking a game name lands on its action view; the Question
   * pack row opens the pack editor from there.
   */
  function openGame(next: 'tmp2' | 'ptb') {
    setActiveGame(next)
    if (next === 'tmp2') {
      setTmp2Page('install')
    } else {
      setPtbPage('action')
    }
  }

  return (
    <div className="app-shell">
      <TitleBar />
      <aside className="sidebar">
        <nav className="main-nav game-nav" aria-label="Games">
          <div className="game-nav-group" data-active={activeGame === 'tmp2'}>
            <button
              className="game-nav-card"
              aria-expanded={activeGame === 'tmp2'}
              aria-controls="game-nav-tmp2"
              aria-label="Trivia Murder Party 2"
              onClick={() => openGame('tmp2')}
            >
              <span className="game-nav-mark" aria-hidden="true">
                <Tmp2GameMark />
              </span>
              <span className="game-nav-copy">
                <span className="game-nav-name">Trivia Murder Party 2</span>
                <span className="game-nav-status">
                  <span
                    className={
                      gameChecking ? 'status-dot checking' : game ? 'status-dot' : 'status-dot missing'
                    }
                  />
                  <span className="game-nav-status-text">{tmp2CardStatus}</span>
                </span>
              </span>
              <span className="game-nav-chevron" aria-hidden="true">▾</span>
            </button>
            <div className="game-nav-body" id="game-nav-tmp2" inert={activeGame !== 'tmp2'}>
              <div className="game-nav-body-inner">
                <button
                  className={tmp2Page === 'editor' ? 'nav-item active' : 'nav-item'}
                  aria-current={tmp2Page === 'editor' ? 'page' : undefined}
                  onClick={() => setTmp2Page('editor')}
                >
                  <span className="nav-icon">✳</span>
                  <span className="nav-label">Question pack</span>
                  <span className="nav-count">{pack.questions.length}</span>
                </button>
                <button
                  className="button game-nav-play"
                  onClick={() => void playTmp2()}
                  disabled={busy}
                >
                  <span className="button-glyph">▶</span>
                  <span className="game-nav-play-label">Play Trivia Murder Party 2</span>
                </button>
              </div>
            </div>
          </div>

          <div className="game-nav-group" data-active={activeGame === 'ptb'}>
            <button
              className="game-nav-card"
              aria-expanded={activeGame === 'ptb'}
              aria-controls="game-nav-ptb"
              aria-label="Push the Button"
              onClick={() => openGame('ptb')}
            >
              <span className="game-nav-mark" aria-hidden="true">
                <PtbGameMark />
              </span>
              <span className="game-nav-copy">
                <span className="game-nav-name">Push the Button</span>
                <span className="game-nav-status">
                  <span className="status-dot neutral" />
                  <span className="game-nav-status-text">Prompt pack · 4 pools</span>
                </span>
              </span>
              <span className="game-nav-chevron" aria-hidden="true">▾</span>
            </button>
            <div className="game-nav-body" id="game-nav-ptb" inert={activeGame !== 'ptb'}>
              <div className="game-nav-body-inner">
                <button
                  className={ptbPage === 'pack' ? 'nav-item active' : 'nav-item'}
                  aria-current={ptbPage === 'pack' ? 'page' : undefined}
                  onClick={() => setPtbPage('pack')}
                >
                  <span className="nav-icon">✳</span>
                  <span className="nav-label">Question pack</span>
                </button>
                <button
                  className={ptbPage === 'mods' ? 'nav-item active' : 'nav-item'}
                  aria-current={ptbPage === 'mods' ? 'page' : undefined}
                  onClick={() => setPtbPage('mods')}
                >
                  <span className="nav-icon">⚙</span>
                  <span className="nav-label">Mods</span>
                </button>
                <button
                  className="button game-nav-play"
                  onClick={() => void playPtb()}
                  disabled={busy}
                >
                  <span className="button-glyph">▶</span>
                  <span className="game-nav-play-label">Play Push the Button</span>
                </button>
              </div>
            </div>
          </div>
        </nav>

        <div className="sidebar-bottom">
          <UpdateControl />
        </div>
      </aside>

      <main className="main">
        {activeGame === 'ptb' ? (
          ptbPage === 'mods' ? (
            <PtbMods />
          ) : (
            <PtbApp view={ptbPage === 'action' ? 'action' : 'pack'} />
          )
        ) : (
          <>
        <header className="topbar">
          <div className="breadcrumbs">
            <span>TRIVIA MURDER PARTY 2</span>
            <span className="crumb-slash">/</span>
            <strong>{tmp2Page === 'editor' ? 'QUESTION PACK' : 'GAME ACTION'}</strong>
          </div>
          <div className="topbar-actions">
            <button className="button button-quiet" onClick={() => void choosePack()} disabled={busy}>
              <span className="button-glyph">↥</span>
              Load pack
            </button>
            <button className="button button-primary" onClick={exportPack}>
              <span className="button-glyph">↧</span>
              Export pack
            </button>
            <input
              ref={importInput}
              className="visually-hidden"
              type="file"
              accept=".tmp2pack,.json,application/json"
              onChange={(event) => void importPack(event.target.files?.[0])}
            />
          </div>
        </header>

        {game?.testMode && <TestModeBanner busy={busy} onEndTest={() => void restoreGame()} />}

        {tmp2Page === 'editor' ? (
          <div className="workspace">
            <section className="content-column">
              <div className="pack-toolbar">
                <div className="pack-info">
                  <span className="pack-indicator" />
                  <input
                    className="pack-name"
                    aria-label="Question pack name"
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
                  <span className="autosave"><span className="save-check">✓</span> Saved on this device</span>
                  <span className="pack-stat pack-stat-inline">
                    <span className="stat-number">{String(pack.questions.length).padStart(2, '0')}</span>
                    <span className="stat-label">QUESTIONS</span>
                  </span>
                </div>
              </div>

              <div className="question-area">
                <div className="section-heading">
                  <h2>Questions</h2>
                  <button className="button button-add" onClick={addQuestion} disabled={pack.questions.length >= MAX_PACK_QUESTIONS}>
                    <span>＋</span> Add question
                  </button>
                </div>

                {pack.questions.length === 0 ? (
                  <div className="empty-state">
                    <div className="empty-illustration" aria-hidden="true">
                      <div className="empty-card empty-card-back" />
                      <div className="empty-card empty-card-front"><span>?</span></div>
                      <span className="empty-spark spark-one">✦</span>
                      <span className="empty-spark spark-two">✳</span>
                    </div>
                    <h3>No questions yet</h3>
                    <div className="empty-actions">
                      <button className="button button-primary" onClick={addQuestion}>＋ Create a question</button>
                      <button className="button button-quiet" onClick={() => void choosePack()}>Load a pack</button>
                    </div>
                  </div>
                ) : (
                  <div className="question-grid">
                    <div className="question-list">
                      {pack.questions.map((question, index) => {
                        const ready =
                          question.text.trim() &&
                          question.choices.every((choice) => choice.text.trim()) &&
                          question.choices.filter((choice) => choice.correct).length === 1
                        return (
                          <button
                            key={question.id}
                            className={`question-row ${selectedId === question.id ? 'selected' : ''}`}
                            onClick={() => setSelectedId(question.id)}
                          >
                            <span className="question-number">{String(index + 1).padStart(2, '0')}</span>
                            <span className="question-row-copy">
                              <span className="question-row-title">{question.text.trim() || 'New question'}</span>
                              <span className="question-row-meta">{question.choices.filter((choice) => choice.text.trim()).length}/4 answers</span>
                            </span>
                            <span className={ready ? 'question-status ready' : 'question-status'}>{ready ? '✓' : '·'}</span>
                          </button>
                        )
                      })}
                    </div>

                    <div className="editor-card">
                      {selectedQuestion ? (
                        <PromptEditor
                          question={selectedQuestion}
                          index={pack.questions.findIndex((item) => item.id === selectedQuestion.id)}
                          onChange={updateQuestion}
                          onDelete={() => deleteQuestion(selectedQuestion.id)}
                          onTest={() => void testSelectedQuestion()}
                          onNotice={setNotice}
                          testBusy={busy}
                          testEnabled={testEnabled}
                          testNote={testNote}
                        />
                      ) : (
                        <div className="editor-placeholder">
                          <span className="placeholder-icon">✳</span>
                          <strong>Select a question to edit</strong>
                        </div>
                      )}
                    </div>
                  </div>
                )}
              </div>

              <footer className="editor-footer">
                <span>{readyCount} of {pack.questions.length} ready to export</span>
                {issues.length > 0 && pack.questions.length > 0 && (
                  <button className="text-button" onClick={() => setNotice(issues[0])}>
                    Review first issue <span>↗</span>
                  </button>
                )}
              </footer>
            </section>

            <aside className="right-rail">
              <div className="rail-section install-panel">
                <div className="rail-kicker">READY TO PLAY?</div>
                <h3>Install into your game</h3>
                <p>Load a pack on this computer, then add its questions to your local TMP2 game.</p>
                <div className="install-detection">
                  <span className="detection-icon">
                    <Tmp2Mark />
                  </span>
                  <span>
                    <strong>{gameChecking ? 'Checking for the game…' : game ? (game.testMode ? 'Test question live' : game.needsAttention ? 'Needs attention' : game.installed ? 'Custom pack applied' : 'Game found') : 'Game folder not selected'}</strong>
                    <small>{game ? `${game.questionCount.toLocaleString()} questions in the game` : gameError || 'Choose the Jackbox Party Pack 6 folder'}</small>
                  </span>
                  {game && <span className="detection-check">✓</span>}
                </div>
                <button className="button button-install" disabled={!INSTALLER_READY || issues.length > 0 || !game || game.needsAttention || game.testMode || busy} onClick={() => void applyPack()}>
                  {busy ? 'Working…' : game?.installed ? 'Re-apply pack' : 'Apply pack'} <span>→</span>
                </button>
                <InstallProgressBar progress={installProgress} />
                {!INSTALLER_READY && <div className="install-lock-note">Install is locked while the speech audio pipeline is being verified.</div>}
                <button
                  className="button button-quiet"
                  style={{ width: '100%', marginTop: 9 }}
                  onClick={() => void playTmp2()}
                  disabled={busy}
                >
                  <span className="button-glyph">▶</span> Play TMP2
                </button>
                {!game && <button className="text-button rail-link" onClick={() => void chooseGameFolder()}>Choose game folder</button>}
                {(game?.testMode || game?.installed || game?.needsAttention) && (
                  <button className="text-button rail-link" onClick={() => void restoreGame()}>
                    {game?.testMode ? 'End test / restore original' : 'Review backup / restore'}
                  </button>
                )}
                <button className="text-button rail-link" onClick={() => setTmp2Page('install')}>
                  Open game action
                </button>
              </div>

              <div className="rail-divider" />

              <div className="rail-section share-panel">
                <div className="rail-icon">⇧</div>
                <h3>Share with your crew</h3>
                <button className="button button-share" onClick={exportPack}>Export question pack <span>↗</span></button>
              </div>
            </aside>
          </div>
        ) : (
          <InstallPage
            packId={pack.packId}
            game={game}
            busy={busy}
            mode={tmp2InstallMode}
            onModeChange={setTmp2InstallMode}
            onChooseGame={() => void chooseGameFolder()}
            onPlay={() => void playTmp2()}
            onLoadPack={() => void choosePack()}
            onDefaultPack={loadDefaultPack}
            recentPacks={recentPacks}
            onLoadRecentPack={(path) => void loadPackAtPath(path)}
            mods={<Tmp2ExtendedTimers busy={busy} onNotice={setNotice} />}
          />
        )}
          </>
        )}

        {notice && <div className="toast" role="status">{notice}</div>}
      </main>
    </div>
  )
}

function PromptEditor({
  question,
  index,
  onChange,
  onDelete,
  onTest,
  onNotice,
  testBusy,
  testEnabled,
  testNote,
}: {
  question: Prompt
  index: number
  onChange: (question: Prompt) => void
  onDelete: () => void
  onTest: () => void
  onNotice: (message: string) => void
  testBusy: boolean
  testEnabled: boolean
  testNote: string | null
}) {
  function setText(text: string) {
    const spoken = question.questionAudio ?? question.text
    onChange({
      ...question,
      text,
      questionAudio: spoken === question.text || !spoken ? text : spoken,
    })
  }

  function setChoice(index: number, patch: Partial<Choice>) {
    onChange({
      ...question,
      choices: question.choices.map((choice, choiceIndex) =>
        choiceIndex === index ? { ...choice, ...patch } : choice,
      ),
    })
  }

  function setCorrect(index: number) {
    onChange({
      ...question,
      choices: question.choices.map((choice, choiceIndex) => ({
        ...choice,
        correct: choiceIndex === index,
      })),
    })
  }

  return (
    <div className="prompt-editor">
      <div className="editor-card-top">
        <div className="editor-kicker">QUESTION {String(index + 1).padStart(2, '0')}</div>
        <button className="icon-button delete-button" onClick={onDelete} aria-label="Delete question" title="Delete question">
          <TrashIcon />
        </button>
      </div>
      <label className="field-label" htmlFor="prompt-text">QUESTION PROMPT</label>
      <textarea
        id="prompt-text"
        className="prompt-input"
        maxLength={240}
        value={question.text}
        onChange={(event) => setText(event.target.value)}
        placeholder="Type your question…"
        rows={3}
      />
      <div className="input-foot input-foot-count"><span>{question.text.length}/240</span></div>
      <details className="spoken-field">
        <summary>Spoken version</summary>
        <textarea
          className="prompt-input spoken-input"
          aria-label="Spoken version"
          value={question.questionAudio ?? question.text}
          onChange={(event) => onChange({ ...question, questionAudio: event.target.value })}
          placeholder="Uses the question prompt unless you change it"
          maxLength={500}
          rows={2}
        />
      </details>
      <div style={{ marginTop: 8 }}>
        <VoicePreviewButton
          text={(question.questionAudio ?? '').trim() || question.text}
          onError={onNotice}
        />
      </div>

      <div className="answer-heading">
        <span className="field-label">ANSWER CHOICES</span>
        <span className="answer-key">KEY</span>
      </div>
      <div className="answer-list">
        {question.choices.map((choice, choiceIndex) => (
          <div className={`answer-row ${choice.correct ? 'correct' : ''}`} key={choiceIndex}>
            <span className="answer-letter">{String.fromCharCode(65 + choiceIndex)}</span>
            <input
              aria-label={`Answer ${String.fromCharCode(65 + choiceIndex)}`}
              value={choice.text}
              onChange={(event) => setChoice(choiceIndex, { text: event.target.value })}
              placeholder={`Answer ${String.fromCharCode(65 + choiceIndex)}`}
              maxLength={120}
            />
            <button
              className="correct-toggle"
              type="button"
              aria-label={choice.correct ? 'Correct answer' : 'Mark as correct'}
              aria-pressed={choice.correct}
              onClick={() => setCorrect(choiceIndex)}
            >
              {choice.correct ? '✓' : ''}
            </button>
          </div>
        ))}
      </div>
      <div className="test-bench">
        <button
          className="button button-test"
          onClick={onTest}
          disabled={!testEnabled || testBusy}
          aria-describedby={testNote ? 'test-bench-note' : undefined}
        >
          {testBusy ? 'Working…' : 'Test this question'} <span>→</span>
        </button>
        {testNote ? (
          <div className="test-bench-note" id="test-bench-note">{testNote}</div>
        ) : (
          <div className="test-bench-note quiet">Close TMP2 before you start the test.</div>
        )}
      </div>
    </div>
  )
}

/**
 * TMP2's own save-data mod: switch the game to its predefined longer timers.
 * The save file is backed up before the first write, so restore stays available.
 */
function Tmp2ExtendedTimers({
  busy,
  onNotice,
}: {
  busy: boolean
  onNotice: (message: string) => void
}) {
  const desktop = isTauri()
  const [enabled, setEnabled] = useState<boolean | null>(null)
  const [backup, setBackup] = useState(false)
  const [working, setWorking] = useState(false)
  const [error, setError] = useState('')

  useEffect(() => {
    if (!desktop) return
    let disposed = false
    void invoke<boolean>('mods_tmp2_extended_timers')
      .then((value) => {
        if (disposed) return
        setEnabled(value)
        setError('')
      })
      .catch((caught) => {
        if (disposed) return
        setEnabled(null)
        setError(caught instanceof Error ? caught.message : String(caught))
      })
    void invoke<boolean>('mods_tmp2_timer_backup_available')
      .then((available) => {
        if (!disposed) setBackup(available)
      })
      .catch(() => {
        if (!disposed) setBackup(false)
      })
    return () => {
      disposed = true
    }
  }, [desktop])

  async function toggle() {
    if (enabled === null) return
    const next = !enabled
    setWorking(true)
    try {
      await invoke('mods_set_tmp2_extended_timers', { enabled: next })
      const [value, available] = await Promise.all([
        invoke<boolean>('mods_tmp2_extended_timers'),
        invoke<boolean>('mods_tmp2_timer_backup_available'),
      ])
      setEnabled(value)
      setBackup(available)
      setError('')
      onNotice(value ? 'Extended timers on.' : 'Extended timers off.')
    } catch (caught) {
      onNotice(caught instanceof Error ? caught.message : String(caught))
    } finally {
      setWorking(false)
    }
  }

  async function restore() {
    const confirmed = window.confirm(
      'Restore the original TMP2 save file?\n\nThe launcher checks its backup before writing it back.',
    )
    if (!confirmed) return
    setWorking(true)
    try {
      await invoke('mods_restore_tmp2_extended_timers')
      const [value, available] = await Promise.all([
        invoke<boolean>('mods_tmp2_extended_timers'),
        invoke<boolean>('mods_tmp2_timer_backup_available'),
      ])
      setEnabled(value)
      setBackup(available)
      setError('')
      onNotice('Original TMP2 save data restored.')
    } catch (caught) {
      onNotice(caught instanceof Error ? caught.message : String(caught))
    } finally {
      setWorking(false)
    }
  }

  return (
    <div className="action-mods-row">
      <button
        type="button"
        role="switch"
        className="action-switch"
        aria-checked={enabled === true}
        onClick={() => void toggle()}
        disabled={!desktop || enabled === null || working || busy}
      >
        <span className="action-switch-track" aria-hidden="true">
          <span className="action-switch-thumb" />
        </span>
        <span className="action-switch-label">Extended timers</span>
        <span className="action-switch-state">
          {!desktop ? 'Desktop only' : enabled === null ? '–' : enabled ? 'ON' : 'OFF'}
        </span>
      </button>
      {backup && (
        <button className="text-button" onClick={() => void restore()} disabled={working || busy}>
          Restore original
        </button>
      )}
      {error && <div className="ptb-mod-error">{error}</div>}
    </div>
  )
}

function InstallPage({
  packId,
  game,
  busy,
  mode,
  onModeChange,
  onChooseGame,
  onPlay,
  onLoadPack,
  onDefaultPack,
  recentPacks,
  onLoadRecentPack,
  mods,
}: {
  packId: string
  game: InstallStatus | null
  busy: boolean
  mode: InstallMode
  onModeChange: (mode: InstallMode) => void
  onChooseGame: () => void
  onPlay: () => void
  onLoadPack: () => void
  onDefaultPack: () => void
  recentPacks: RecentPack[]
  onLoadRecentPack: (path: string) => void
  mods?: ReactNode
}) {
  const badge = game?.testMode
    ? { label: 'TEST ACTIVE', on: true }
    : game?.installed
      ? { label: 'MOD ACTIVE', on: true }
      : game
        ? { label: 'READY', on: true }
        : { label: 'NOT FOUND', on: false }

  return (
    <div className="install-page">
      <GameActionCard
        kicker="THE JACKBOX PARTY PACK 6"
        gameName="Trivia Murder Party 2"
        mark={<Tmp2GameMark />}
        badge={badge}
        packId={packId}
        busy={busy}
        onLoadPack={onLoadPack}
        onDefaultPack={onDefaultPack}
        recentPacks={recentPacks}
        onLoadRecentPack={onLoadRecentPack}
        onChooseGame={game ? undefined : onChooseGame}
        mode={mode}
        onModeChange={onModeChange}
        replaceLabel="Replace pool"
        appendLabel="Append pool"
        modeHint={
          mode === 'replace'
            ? 'Your questions replace the built-in trivia pool. Restoring the original file brings the built-in questions back.'
            : 'Your questions join the built-in trivia pool and the original questions stay.'
        }
        mods={mods}
        playLabel="Play Trivia Murder Party 2"
        onPlay={onPlay}
      />
    </div>
  )
}

export default App
