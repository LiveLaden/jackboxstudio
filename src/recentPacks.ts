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
    typeof entry.savedAt === 'number'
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
  }
  return writeRecentPacks(game, [next, ...rest].slice(0, MAX_RECENT_PACKS))
}

/** Empties one game's recents. Present for symmetry; the picker hides itself. */
export function clearRecentPacks(game: RecentPackGame): RecentPack[] {
  return writeRecentPacks(game, [])
}
