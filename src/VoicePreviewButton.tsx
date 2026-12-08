import { useEffect, useRef, useState } from 'react'
import { convertFileSrc, invoke, isTauri } from '@tauri-apps/api/core'
import './VoicePreview.css'

/** One player for the whole app, so a new preview replaces the old one. */
let player: HTMLAudioElement | null = null

function sharedPlayer(): HTMLAudioElement {
  if (!player) player = new Audio()
  return player
}

/** Stops whatever the shared player is doing and releases the file it read. */
function stopPlayback() {
  const element = sharedPlayer()
  element.pause()
  element.removeAttribute('src')
  element.load()
}

/** `play()` can stay pending forever if the media pipeline stalls. */
class PlayTimeoutError extends Error {}

function playWithTimeout(element: HTMLAudioElement): Promise<void> {
  return new Promise((resolve, reject) => {
    const timer = window.setTimeout(
      () => reject(new PlayTimeoutError('Voice preview timed out while starting playback.')),
      15_000,
    )
    element.play().then(
      () => {
        window.clearTimeout(timer)
        console.log('[voice-preview] play resolved')
        resolve()
      },
      (error: unknown) => {
        window.clearTimeout(timer)
        reject(error)
      },
    )
  })
}

/** The bundled Kitten voice ships eight speakers, labelled 1-8 in the UI. */
const VOICE_COUNT = 8
/** Stored zero-based, so it maps straight onto the backend's `sid`. */
const VOICE_STORAGE_KEY = 'tmp2.voiceSid'
const VOICE_CHANGE_EVENT = 'tmp2-voice-change'

function normalizeSid(value: number): number {
  return Number.isInteger(value) && value >= 0 && value < VOICE_COUNT ? value : 0
}

function readChosenSid(): number {
  try {
    const raw = window.localStorage.getItem(VOICE_STORAGE_KEY)
    return raw === null ? 0 : normalizeSid(Number.parseInt(raw, 10))
  } catch {
    return 0
  }
}

function writeChosenSid(sid: number) {
  try {
    window.localStorage.setItem(VOICE_STORAGE_KEY, String(sid))
  } catch {
    // A blocked storage area just means the choice lasts for this session.
  }
  // Every picker on screen shows the chosen voice, so keep them in step.
  window.dispatchEvent(new CustomEvent<number>(VOICE_CHANGE_EVENT, { detail: sid }))
}

type Props = {
  /** The line the offline voice should read. */
  text: string
  /** Shows synthesis and playback errors in the app's notice area. */
  onError: (message: string) => void
}

/**
 * Plays the offline English voice reading `text`. The first preview loads the
 * voice (about two seconds); later ones reuse it. A small chooser beside the
 * button auditions any of the eight bundled speakers and remembers the pick.
 */
export default function VoicePreviewButton({ text, onError }: Props) {
  const [busy, setBusy] = useState(false)
  const [playing, setPlaying] = useState(false)
  const [chosenSid, setChosenSid] = useState(readChosenSid)
  const [menuOpen, setMenuOpen] = useState(false)
  const mounted = useRef(true)
  const root = useRef<HTMLDivElement | null>(null)

  useEffect(() => {
    mounted.current = true
    const element = sharedPlayer()
    const settle = () => setPlaying(false)
    element.addEventListener('ended', settle)
    element.addEventListener('pause', settle)
    return () => {
      mounted.current = false
      element.removeEventListener('ended', settle)
      element.removeEventListener('pause', settle)
    }
  }, [])

  useEffect(() => {
    const sync = () => setChosenSid(readChosenSid())
    window.addEventListener(VOICE_CHANGE_EVENT, sync)
    window.addEventListener('storage', sync)
    return () => {
      window.removeEventListener(VOICE_CHANGE_EVENT, sync)
      window.removeEventListener('storage', sync)
    }
  }, [])

  useEffect(() => {
    if (!menuOpen) return
    const onPointerDown = (event: PointerEvent) => {
      if (root.current && !root.current.contains(event.target as Node)) setMenuOpen(false)
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setMenuOpen(false)
    }
    window.addEventListener('pointerdown', onPointerDown)
    window.addEventListener('keydown', onKeyDown)
    return () => {
      window.removeEventListener('pointerdown', onPointerDown)
      window.removeEventListener('keydown', onKeyDown)
    }
  }, [menuOpen])

  const ready = text.trim().length > 0
  const desktop = isTauri()

  async function runPreview(sid: number) {
    // Stop the previous line before synthesis replaces its file on disk, so the
    // player never reads a file that is being rewritten underneath it.
    stopPlayback()
    setPlaying(false)
    setBusy(true)
    try {
      console.log('[voice-preview] invoke sent', { length: text.length, sid })
      const path = await invoke<string>('preview_voice', { text, sid })
      console.log('[voice-preview] invoke resolved', path)
      if (!mounted.current) return
      const element = sharedPlayer()
      // A fresh query string keeps the webview from replaying cached audio.
      element.src = `${convertFileSrc(path)}?t=${Date.now()}`
      element.load()
      await playWithTimeout(element)
      if (mounted.current) setPlaying(true)
    } catch (error) {
      if (error instanceof PlayTimeoutError) {
        onError('Voice preview timed out while starting playback.')
      } else {
        onError(error instanceof Error ? error.message : String(error))
      }
    } finally {
      if (mounted.current) setBusy(false)
    }
  }

  function toggle() {
    if (playing) {
      stopPlayback()
      setPlaying(false)
      return
    }
    if (busy || !ready || !desktop) return
    void runPreview(readChosenSid())
  }

  function chooseVoice(sid: number) {
    writeChosenSid(sid)
    setMenuOpen(false)
    // Audition right away so the whole list can be judged by ear.
    if (ready && desktop && !busy) void runPreview(sid)
  }

  return (
    <div className="voice-preview" ref={root}>
      <button
        type="button"
        className="button button-quiet voice-preview-play"
        onClick={toggle}
        disabled={busy || !ready || !desktop}
        aria-pressed={playing}
        title={
          desktop
            ? `Plays Voice ${chosenSid + 1} reading this prompt`
            : 'Voice preview is available in the desktop launcher'
        }
      >
        <span className="button-glyph">{playing ? '■' : '▶'}</span>
        {busy ? 'Preparing voice…' : playing ? 'Stop preview' : 'Preview voice'}
      </button>

      <button
        type="button"
        className="button button-quiet voice-preview-picker"
        onClick={() => setMenuOpen((open) => !open)}
        disabled={!desktop}
        aria-haspopup="listbox"
        aria-expanded={menuOpen}
        aria-label={`Choose a voice, currently Voice ${chosenSid + 1}`}
        title="Choose and audition one of the eight offline voices"
      >
        Voice {chosenSid + 1}
        <span className="voice-preview-caret" aria-hidden="true">
          ▾
        </span>
      </button>

      {menuOpen && (
        <div className="voice-preview-menu">
          <div className="voice-preview-menu-head" id="voice-preview-menu-label">
            Pick a voice to hear it
          </div>
          <div
            className="voice-preview-list"
            role="listbox"
            aria-labelledby="voice-preview-menu-label"
          >
            {Array.from({ length: VOICE_COUNT }, (_, sid) => {
              const selected = sid === chosenSid
              return (
                <button
                  key={sid}
                  type="button"
                  role="option"
                  aria-selected={selected}
                  className={`voice-preview-option${selected ? ' is-selected' : ''}`}
                  onClick={() => chooseVoice(sid)}
                >
                  <span className="voice-preview-option-name">Voice {sid + 1}</span>
                  {selected && (
                    <span className="voice-preview-check" aria-hidden="true">
                      ✓
                    </span>
                  )}
                </button>
              )
            })}
          </div>
        </div>
      )}
    </div>
  )
}
