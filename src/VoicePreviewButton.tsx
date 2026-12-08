import { useEffect, useRef, useState } from 'react'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { readChosenSid, VOICE_CHANGE_EVENT, VOICE_COUNT, writeChosenSid } from './voiceSettings'
import './VoicePreview.css'

/** Emitted by the Rust player when the line has finished. */
const ENDED_EVENT = 'voice-preview-ended'

type Props = {
  /** The line the offline voice should read. */
  text: string
  /** Shows synthesis and playback errors in the app's notice area. */
  onError: (message: string) => void
}

/**
 * Plays the offline English voice reading `text`. The Rust process synthesizes
 * and plays it, because WebKit's sandboxed audio pipeline cannot find GStreamer
 * and wedges the window. A small chooser beside the button auditions any of the
 * eight bundled speakers and remembers the pick.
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
    let unlisten: (() => void) | undefined
    let disposed = false
    if (isTauri()) {
      void listen(ENDED_EVENT, () => {
        if (mounted.current) setPlaying(false)
      })
        .then((stopListening) => {
          // The listener can resolve after unmount; drop it right away then.
          if (disposed) stopListening()
          else unlisten = stopListening
        })
        .catch((error: unknown) => {
          console.error('[voice-preview] listener failed', error)
        })
    }
    return () => {
      mounted.current = false
      disposed = true
      unlisten?.()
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
    setBusy(true)
    try {
      console.log('[voice-preview] play', { length: text.length, sid })
      // Resolves as soon as the audio output has the line, so `busy` covers
      // cueing and synthesis while the label switches to "Stop preview" after.
      await invoke('play_voice_preview', { text, sid })
      if (mounted.current) setPlaying(true)
    } catch (error) {
      onError(error instanceof Error ? error.message : String(error))
    } finally {
      if (mounted.current) setBusy(false)
    }
  }

  async function stopPreview() {
    console.log('[voice-preview] stop')
    setPlaying(false)
    try {
      await invoke('stop_voice_preview')
    } catch (error) {
      onError(error instanceof Error ? error.message : String(error))
    }
  }

  function toggle() {
    if (playing) {
      void stopPreview()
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
