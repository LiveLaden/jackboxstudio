/**
 * The voice chosen in the Preview voice picker. Kept in its own module so the
 * install commands can synthesize with the same speaker the user auditioned.
 *
 * Stored zero-based so it maps straight onto the backend's `sid`; the UI
 * labels the eight bundled speakers "Voice 1" to "Voice 8".
 */
export const VOICE_STORAGE_KEY = 'tmp2.voiceSid'
export const VOICE_COUNT = 8
/** Fired on `window` with the new sid whenever the chosen voice changes. */
export const VOICE_CHANGE_EVENT = 'tmp2-voice-change'

/** Reads the chosen voice (0-7), falling back to the first speaker. */
export function readChosenSid(): number {
  try {
    const raw = window.localStorage.getItem(VOICE_STORAGE_KEY)
    if (raw === null) return 0
    const sid = Number.parseInt(raw, 10)
    return Number.isInteger(sid) && sid >= 0 && sid < VOICE_COUNT ? sid : 0
  } catch {
    return 0
  }
}

/** Remembers the chosen voice and keeps every picker on screen in step. */
export function writeChosenSid(sid: number) {
  try {
    window.localStorage.setItem(VOICE_STORAGE_KEY, String(sid))
  } catch {
    // A blocked storage area just means the choice lasts for this session.
  }
  window.dispatchEvent(new CustomEvent<number>(VOICE_CHANGE_EVENT, { detail: sid }))
}
