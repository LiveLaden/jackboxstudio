// Shared types, caps and validation for the Push the Button workspace.
// The caps here mirror src-tauri/src/ptb.rs so the UI blocks a pack the
// backend would reject.

export type PtbKind = 'writing' | 'drawing' | 'rating' | 'morality'

export const PTB_KINDS: readonly PtbKind[] = ['writing', 'drawing', 'rating', 'morality']

export const STORAGE_KEY = 'jackbox-studio-ptb-pack-v1'
export const PACK_FORMAT = 'ptb-prompt-pack'
export const PACK_VERSION = 1
export const GAME_ID = 'push-the-button'

export const MAX_PACK_PROMPTS = 300
export const MAX_DECOY_CHARS = 35
export const MAX_SPOKEN_CHARS = 500
export const MAX_ID_CHARS = 128

export const DIFFICULTY_LABELS = ['Easy', 'Medium', 'Hard'] as const

export type PoolMeta = {
  kind: PtbKind
  label: string
  /** Maximum characters for this pool's prompt text. */
  cap: number
  promptLabel: string
  placeholder: string
  decoyLabel: string
  decoyPlural: string
  decoyHeading: string
  decoyHint: string
}

export const POOL_META: Record<PtbKind, PoolMeta> = {
  writing: {
    kind: 'writing',
    label: 'Writing',
    cap: 70,
    promptLabel: 'Writing prompt',
    placeholder: 'Write a prompt the room has to finish…',
    decoyLabel: 'Decoy',
    decoyPlural: 'decoys',
    decoyHeading: 'DECOYS',
    decoyHint: 'Aliens see these three decoys next to your prompt.',
  },
  drawing: {
    kind: 'drawing',
    label: 'Drawing',
    cap: 55,
    promptLabel: 'Drawing prompt',
    placeholder: 'Describe what the room should draw…',
    decoyLabel: 'Decoy',
    decoyPlural: 'decoys',
    decoyHeading: 'DECOYS',
    decoyHint: 'Aliens see these three decoys next to your prompt.',
  },
  rating: {
    kind: 'rating',
    label: 'Opinion Hold',
    cap: 105,
    promptLabel: 'Opinion Hold statement',
    placeholder: 'Write a statement the room will agree or disagree with…',
    decoyLabel: 'Statement',
    decoyPlural: 'statements',
    decoyHeading: 'STATEMENTS',
    decoyHint: 'Aliens see these three statements next to yours.',
  },
  morality: {
    kind: 'morality',
    label: 'Morality',
    cap: 127,
    promptLabel: 'Morality scenario',
    placeholder: 'Set up a dilemma the aliens have to argue about…',
    decoyLabel: 'Choice',
    decoyPlural: 'choices',
    decoyHeading: 'ANSWER CHOICES',
    decoyHint: 'Aliens see only these three choices and must defend one.',
  },
}

export function isPtbKind(value: unknown): value is PtbKind {
  return typeof value === 'string' && (PTB_KINDS as readonly string[]).includes(value)
}

export type PtbPrompt = {
  id: string
  kind: PtbKind
  /** 0 easy, 1 medium, 2 hard. null until the author picks one. */
  difficulty: number | null
  text: string
  spoken?: string
  decoys: string[]
} & Record<string, unknown>

export type PtbPack = {
  format: string
  version: number
  game: string
  packId: string
  name: string
  author: string
  prompts: PtbPrompt[]
} & Record<string, unknown>

export type PtbTypeCounts = {
  writing: number
  drawing: number
  rating: number
  morality: number
}

export type PtbInstallStatus = {
  gameRoot: string
  perTypeCounts: PtbTypeCounts
  customCount: number
  installed: boolean
  packName: string | null
  needsAttention: boolean
  backupAvailable: boolean
  gameBuildId: string | null
  warnings: string[]
}

export type PromptIssue = {
  field: 'id' | 'difficulty' | 'text' | 'spoken' | 'decoy'
  decoyIndex?: number
  message: string
}

/** Counts Unicode code points, matching Rust's `chars().count()`. */
export function charCount(value: string): number {
  return Array.from(value).length
}

/** Mirrors Rust's `char::is_control` (Unicode category Cc). */
export function hasControlChars(value: string): boolean {
  return Array.from(value).some((character) => {
    const code = character.codePointAt(0) ?? 0
    return code <= 0x1f || (code >= 0x7f && code <= 0x9f)
  })
}

export function isSafeId(value: string): boolean {
  if (
    !value ||
    value.length > MAX_ID_CHARS ||
    value.trim() !== value ||
    value === '.' ||
    value === '..'
  ) {
    return false
  }
  return Array.from(value).every((character) => /[A-Za-z0-9._-]/.test(character))
}

export function blankPrompt(kind: PtbKind): PtbPrompt {
  return {
    id: crypto.randomUUID(),
    kind,
    difficulty: null,
    text: '',
    decoys: ['', '', ''],
  }
}

export function starterPack(): PtbPack {
  return {
    format: PACK_FORMAT,
    version: PACK_VERSION,
    game: GAME_ID,
    packId: crypto.randomUUID(),
    name: 'Untitled prompt pack',
    author: '',
    prompts: [],
  }
}

/** Copies of each test prompt per pool and difficulty in the test pack. */
export const TEST_PACK_REPEATS = 20

/** Suffixes for the easy/medium/hard variants of each test prompt. */
const DIFFICULTY_SLUGS = ['easy', 'medium', 'hard'] as const

/**
 * A ready-made pack with valid prompts in every pool and every difficulty, so
 * the editor, the append install and the replace-pool install can be tested
 * immediately. Each prompt is repeated TEST_PACK_REPEATS times per difficulty
 * (with unique IDs) so the test prompts dominate the in-game random draw
 * against the 150+ vanilla prompts per pool; Restore removes all copies at
 * once. Replace mode needs all three difficulties in every covered pool, and
 * this pack covers all four pools, so it is always safe to replace with.
 * Stable IDs keep it recognizable across reloads.
 */
export function testPack(): PtbPack {
  const basePrompts: Pick<PtbPrompt, 'kind' | 'text' | 'decoys'>[] = [
    {
      kind: 'writing',
      text: 'TEST QUESTION 123: Finish this thought:',
      decoys: ['TEST decoy one', 'TEST decoy two', 'TEST decoy three'],
    },
    {
      kind: 'drawing',
      text: 'TEST PROMPT: draw anything at all:',
      decoys: ['TEST drawing one', 'TEST drawing two', 'TEST drawing three'],
    },
    {
      kind: 'rating',
      text: 'TEST QUESTION: this is a test rating prompt (1 2 3):',
      decoys: ['TEST answer one', 'TEST answer two', 'TEST answer three'],
    },
    {
      kind: 'morality',
      text: 'This is a TEST morality question (1 2 3). You pick:',
      decoys: ['TEST choice one', 'TEST choice two', 'TEST choice three'],
    },
  ]
  return {
    format: PACK_FORMAT,
    version: PACK_VERSION,
    game: GAME_ID,
    packId: 'ptb-studio-test-pack',
    name: 'PTB TEST PACK — obvious test prompts',
    author: 'Jackbox Studio',
    prompts: basePrompts.flatMap((base) =>
      DIFFICULTY_SLUGS.flatMap((level, difficulty) =>
        Array.from({ length: TEST_PACK_REPEATS }, (_, index) => ({
          id: `ptb-test-${base.kind}-${level}-${String(index + 1).padStart(2, '0')}`,
          kind: base.kind,
          difficulty,
          text: base.text,
          decoys: [...base.decoys],
        })),
      ),
    ),
  }
}

export function promptIssues(prompt: PtbPrompt): PromptIssue[] {
  const issues: PromptIssue[] = []
  const meta = POOL_META[prompt.kind]

  if (!isSafeId(prompt.id)) {
    issues.push({
      field: 'id',
      message: 'Package ID is missing or invalid. Delete this prompt and add it again.',
    })
  }

  if (
    prompt.difficulty === null ||
    !Number.isInteger(prompt.difficulty) ||
    prompt.difficulty < 0 ||
    prompt.difficulty > 2
  ) {
    issues.push({ field: 'difficulty', message: 'Choose a difficulty.' })
  }

  if (!prompt.text.trim()) {
    issues.push({ field: 'text', message: `Write the ${meta.promptLabel.toLowerCase()} text.` })
  } else if (hasControlChars(prompt.text)) {
    issues.push({ field: 'text', message: 'Remove unsupported control characters.' })
  } else if (charCount(prompt.text) > meta.cap) {
    issues.push({
      field: 'text',
      message: `${meta.label} prompts are capped at ${meta.cap} characters.`,
    })
  }

  if (prompt.spoken !== undefined && prompt.spoken !== '') {
    if (hasControlChars(prompt.spoken)) {
      issues.push({ field: 'spoken', message: 'Remove unsupported control characters.' })
    } else if (charCount(prompt.spoken) > MAX_SPOKEN_CHARS) {
      issues.push({
        field: 'spoken',
        message: `Spoken text is capped at ${MAX_SPOKEN_CHARS} characters.`,
      })
    }
  }

  if (prompt.decoys.length !== 3) {
    issues.push({ field: 'decoy', message: `Needs exactly three ${meta.decoyPlural}.` })
  }

  const seen = new Set<string>()
  prompt.decoys.forEach((decoy, index) => {
    const position = `${meta.decoyLabel} ${index + 1}`
    if (!decoy.trim()) {
      issues.push({ field: 'decoy', decoyIndex: index, message: `${position} is empty.` })
      return
    }
    if (hasControlChars(decoy)) {
      issues.push({
        field: 'decoy',
        decoyIndex: index,
        message: `${position} has unsupported control characters.`,
      })
    } else if (charCount(decoy) > MAX_DECOY_CHARS) {
      issues.push({
        field: 'decoy',
        decoyIndex: index,
        message: `${position} is over ${MAX_DECOY_CHARS} characters.`,
      })
    }
    const trimmed = decoy.trim()
    if (seen.has(trimmed)) {
      issues.push({
        field: 'decoy',
        decoyIndex: index,
        message: `${position} duplicates another ${meta.decoyLabel.toLowerCase()}.`,
      })
    }
    seen.add(trimmed)
  })

  return issues
}

export function promptSummary(prompt: PtbPrompt): string {
  const meta = POOL_META[prompt.kind]
  const filledDecoys = prompt.decoys.filter((decoy) => decoy.trim()).length
  const difficulty =
    prompt.difficulty !== null && DIFFICULTY_LABELS[prompt.difficulty]
      ? DIFFICULTY_LABELS[prompt.difficulty]
      : 'No difficulty'
  return `${difficulty} · ${filledDecoys}/3 ${meta.decoyPlural}`
}

export function validatePack(pack: PtbPack): string[] {
  const problems: string[] = []

  if (pack.format !== PACK_FORMAT || pack.version !== PACK_VERSION || pack.game !== GAME_ID) {
    problems.push('This is not a Push the Button prompt pack.')
  }
  if (!isSafeId(pack.packId)) {
    problems.push('The pack needs a valid package ID.')
  }
  if (!pack.name.trim()) {
    problems.push('Give this pack a name.')
  } else if (hasControlChars(pack.name)) {
    problems.push('The pack name contains unsupported control characters.')
  }
  if (hasControlChars(pack.author)) {
    problems.push('The author contains unsupported control characters.')
  }
  if (!pack.prompts.length) {
    problems.push('Add at least one prompt.')
  }
  if (pack.prompts.length > MAX_PACK_PROMPTS) {
    problems.push(`A pack can contain at most ${MAX_PACK_PROMPTS} prompts.`)
  }

  const seen = new Set<string>()
  pack.prompts.forEach((prompt, index) => {
    const meta = POOL_META[prompt.kind] ?? POOL_META.writing
    const label = `${meta.label} prompt ${index + 1}`
    for (const issue of promptIssues(prompt)) {
      problems.push(`${label}: ${issue.message}`)
    }
    if (seen.has(prompt.id)) {
      problems.push(`${label}: duplicate package ID.`)
    }
    seen.add(prompt.id)
  })

  return problems
}

export function isPtbPack(value: unknown): value is PtbPack {
  if (!value || typeof value !== 'object') return false
  const pack = value as Partial<PtbPack>
  return (
    pack.format === PACK_FORMAT &&
    pack.version === PACK_VERSION &&
    pack.game === GAME_ID &&
    (pack.packId === undefined || typeof pack.packId === 'string') &&
    typeof pack.name === 'string' &&
    typeof pack.author === 'string' &&
    Array.isArray(pack.prompts) &&
    pack.prompts.every((prompt) => {
      if (!prompt || typeof prompt !== 'object') return false
      const item = prompt as Partial<PtbPrompt>
      return (
        typeof item.id === 'string' &&
        isPtbKind(item.kind) &&
        (item.difficulty === undefined ||
          item.difficulty === null ||
          typeof item.difficulty === 'number') &&
        typeof item.text === 'string' &&
        (item.spoken === undefined || typeof item.spoken === 'string') &&
        Array.isArray(item.decoys) &&
        item.decoys.every((decoy) => typeof decoy === 'string')
      )
    })
  )
}

export function normalizePack(pack: PtbPack): PtbPack {
  return {
    ...pack,
    packId: pack.packId || crypto.randomUUID(),
    name: pack.name || 'Untitled prompt pack',
    author: pack.author ?? '',
    prompts: pack.prompts.map((prompt) => ({
      ...prompt,
      difficulty: typeof prompt.difficulty === 'number' ? prompt.difficulty : null,
      decoys: [0, 1, 2].map((index) => prompt.decoys[index] ?? ''),
    })),
  }
}

/** Strips draft-only nulls and empty spoken overrides before saving/installing. */
export function toWirePack(pack: PtbPack): PtbPack {
  return {
    ...pack,
    prompts: pack.prompts.map((prompt) => {
      const { spoken, ...rest } = prompt
      return {
        ...rest,
        difficulty: prompt.difficulty ?? 0,
        ...(spoken && spoken.trim() ? { spoken } : {}),
      }
    }),
  }
}

export function readSavedPack(): PtbPack {
  try {
    const saved = localStorage.getItem(STORAGE_KEY)
    // A saved draft always wins; the test pack is only the first-run default.
    if (!saved) return testPack()
    const parsed: unknown = JSON.parse(saved)
    return isPtbPack(parsed) ? normalizePack(parsed) : testPack()
  } catch {
    return testPack()
  }
}

export function savePack(pack: PtbPack): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(pack))
  } catch {
    // A full or unavailable storage should not break editing.
  }
}
