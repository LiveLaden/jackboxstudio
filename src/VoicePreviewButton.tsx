import { useEffect, useRef, useState } from 'react'
import { convertFileSrc, invoke, isTauri } from '@tauri-apps/api/core'

/** One player for the whole app, so a new preview replaces the old one. */
let player: HTMLAudioElement | null = null

function sharedPlayer(): HTMLAudioElement {
  if (!player) player = new Audio()
  return player
}

type Props = {
  /** The line the offline voice should read. */
  text: string
  /** Shows synthesis and playback errors in the app's notice area. */
  onError: (message: string) => void
}

/**
 * Plays the offline English voice reading `text`. The first preview loads the
 * voice (about two seconds); later ones reuse it.
 */
export default function VoicePreviewButton({ text, onError }: Props) {
  const [busy, setBusy] = useState(false)
  const [playing, setPlaying] = useState(false)
  const mounted = useRef(true)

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

  const ready = text.trim().length > 0
  const desktop = isTauri()

  async function toggle() {
    const element = sharedPlayer()
    if (playing) {
      element.pause()
      element.currentTime = 0
      setPlaying(false)
      return
    }

    setBusy(true)
    try {
      const path = await invoke<string>('preview_voice', { text })
      if (!mounted.current) return
      // Drop the old source first: reusing the same asset URL can replay stale audio.
      element.pause()
      element.removeAttribute('src')
      element.load()
      element.src = convertFileSrc(path)
      element.load()
      await element.play()
      if (mounted.current) setPlaying(true)
    } catch (error) {
      onError(error instanceof Error ? error.message : String(error))
    } finally {
      if (mounted.current) setBusy(false)
    }
  }

  return (
    <button
      type="button"
      className="button button-quiet voice-preview"
      onClick={() => void toggle()}
      disabled={busy || !ready || !desktop}
      aria-pressed={playing}
      title={
        desktop
          ? 'Plays the offline English voice reading this prompt'
          : 'Voice preview is available in the desktop launcher'
      }
    >
      <span className="button-glyph">{playing ? '■' : '▶'}</span>
      {busy ? 'Preparing voice…' : playing ? 'Stop preview' : 'Preview voice'}
    </button>
  )
}
