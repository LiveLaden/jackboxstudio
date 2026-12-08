import { useId } from 'react'

function markClass(className?: string) {
  return className ? `game-mark ${className}` : 'game-mark'
}

/**
 * Original mark for Trivia Murder Party 2: a patched, stitched doll head with
 * X-stitch eyes. Drawn for this launcher as an abstract vector in the app
 * palette - not a reproduction of the game's art.
 */
export function Tmp2GameMark({ className }: { className?: string }) {
  const gradientId = `tmp2-game-${useId().replace(/[^a-zA-Z0-9_-]/g, '')}`
  return (
    <svg
      className={markClass(className)}
      viewBox="0 0 48 48"
      aria-hidden="true"
      focusable="false"
    >
      <defs>
        <linearGradient id={gradientId} x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" className="game-mark-shade-top" />
          <stop offset="1" className="game-mark-shade-bottom" />
        </linearGradient>
      </defs>
      <g transform="rotate(-6 24 24)">
        <path
          className="tmp2-game-head"
          fill={`url(#${gradientId})`}
          d="M24 4.4C33.8 4.4 40 10.6 40 19.3c0 5-2.1 9.3-5.7 12.1l-.3 5.8c-.1 2.4-2 4.3-4.4 4.3H18.4c-2.4 0-4.3-1.9-4.4-4.3l-.3-5.8C10.1 28.6 8 24.3 8 19.3 8 10.6 14.2 4.4 24 4.4Z"
        />
        <path className="game-mark-patch" d="M29.8 9.6l7.4 2.4-2.4 7.2-7.4-2.4z" />
        <path className="game-mark-stitch patch-stitch" d="M31.2 12.6l4.6 1.5" />
        <path className="game-mark-stitch" d="M15.2 18l4.8 4.8M20 18l-4.8 4.8" />
        <path className="game-mark-stitch eye-lime" d="M28 18l4.8 4.8M32.8 18l-4.8 4.8" />
        <path
          className="game-mark-stitch mouth"
          d="M17.5 30.4c2.2 1.8 4.3 2.7 6.5 2.7s4.3-.9 6.5-2.7"
        />
      </g>
    </svg>
  )
}

/**
 * Original mark for Push the Button: an alien face inside a hexagon badge.
 * A simple silhouette in the app palette, not a copy of the game's avatar art.
 */
export function PtbGameMark({ className }: { className?: string }) {
  return (
    <svg
      className={markClass(className)}
      viewBox="0 0 48 48"
      aria-hidden="true"
      focusable="false"
    >
      <path
        className="ptb-game-hex"
        d="M24 3.4 41.8 13.7v20.6L24 44.6 6.2 34.3V13.7Z"
      />
      <path
        className="ptb-game-head"
        d="M24 10.8c-7.2 0-12.3 4.8-12.3 11.4 0 4.4 2.4 8 5.7 9.9l-.5 3.4c-.2 1.5 1 2.8 2.5 2.8h9.2c1.5 0 2.7-1.3 2.5-2.8l-.5-3.4c3.3-1.9 5.7-5.5 5.7-9.9 0-6.6-5.1-11.4-12.3-11.4Z"
      />
      <ellipse
        className="ptb-game-eye"
        cx="19.6"
        cy="21.7"
        rx="3.2"
        ry="4.4"
        transform="rotate(16 19.6 21.7)"
      />
      <ellipse
        className="ptb-game-eye"
        cx="28.4"
        cy="21.7"
        rx="3.2"
        ry="4.4"
        transform="rotate(-16 28.4 21.7)"
      />
      <circle className="ptb-game-glint" cx="18.6" cy="20" r="0.9" />
      <circle className="ptb-game-glint" cx="27.4" cy="20" r="0.9" />
    </svg>
  )
}
