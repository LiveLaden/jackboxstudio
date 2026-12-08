/**
 * Recently saved and loaded question packs, one list per game, kept in
 * localStorage so the list survives restarts on Windows and Linux. The action
 * card lists them by name and reloads one from its remembered path.
 */
export type RecentPackGame = 'tmp2' | 'ptb'

export type RecentPack = {
  name: string
  packId: string
  path: string
  savedAt: number
  /** Prompts in the pack. Absent on entries stored before this was recorded. */
  count?: number
}

/** Keeps the picker short; the newest entry always sits at the top. */
const MAX_RECENT_PACKS = 8

function storageKey(game: RecentPackGame): string {
  return `jackbox-studio-recent-packs-${game}-v1`
}

function isRecentPack(value: unknown): value is RecentPack {
  if (!value || typeof value !== 'object') return false
  const entry = value as Partial<RecentPack>
  return (
    typeof entry.name === 'string' &&
    typeof entry.packId === 'string' &&
    typeof entry.path === 'string' &&
    typeof entry.savedAt === 'number' &&
    (entry.count === undefined || typeof entry.count === 'number')
  )
}

/** Reads the recents for a game, newest first, dropping anything malformed. */
export function getRecentPacks(game: RecentPackGame): RecentPack[] {
  try {
    const raw = window.localStorage.getItem(storageKey(game))
    if (!raw) return []
    const parsed: unknown = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    return parsed.filter(isRecentPack).slice(0, MAX_RECENT_PACKS)
  } catch {
    return []
  }
}

function writeRecentPacks(game: RecentPackGame, entries: RecentPack[]): RecentPack[] {
  try {
    window.localStorage.setItem(storageKey(game), JSON.stringify(entries))
  } catch {
    // A blocked storage area just means the list lasts for this session.
  }
  return entries
}

/**
 * Records a successful save or load, deduping by pack ID (or path when a pack
 * has none), moving the entry to the top and capping the list. Returns the
 * updated list so the caller can keep its picker in step.
 */
export function rememberPack(
  game: RecentPackGame,
  entry: Omit<RecentPack, 'savedAt'> & { savedAt?: number },
): RecentPack[] {
  const key = entry.packId || entry.path
  const rest = getRecentPacks(game).filter((item) => (item.packId || item.path) !== key)
  const next: RecentPack = {
    name: entry.name,
    packId: entry.packId,
    path: entry.path,
    savedAt: entry.savedAt ?? Date.now(),
    count: entry.count,
  }
  return writeRecentPacks(game, [next, ...rest].slice(0, MAX_RECENT_PACKS))
}

/**
 * Adds the draft restored from device storage when its package ID is not yet
 * in the list, so the picker can show it as the current selection. It carries
 * no path (it is not a file on disk yet) and existing entries keep their order.
 */
export function seedRecentPack(
  game: RecentPackGame,
  entry: { name: string; packId: string; count: number },
): RecentPack[] {
  const list = getRecentPacks(game)
  if (!entry.packId) return list
  const existing = list.find((item) => item.packId === entry.packId)
  if (existing) {
    // Fill in a count missing from older stored entries without reordering.
    if (typeof existing.count === 'number') return list
    return writeRecentPacks(
      game,
      list.map((item) =>
        item.packId === entry.packId ? { ...item, count: entry.count } : item,
      ),
    )
  }
  return writeRecentPacks(
    game,
    [
      {
        name: entry.name,
        packId: entry.packId,
        path: '',
        savedAt: Date.now(),
        count: entry.count,
      },
      ...list,
    ].slice(0, MAX_RECENT_PACKS),
  )
}

/** Empties one game's recents. Present for symmetry; the picker hides itself. */
export function clearRecentPacks(game: RecentPackGame): RecentPack[] {
  return writeRecentPacks(game, [])
}
