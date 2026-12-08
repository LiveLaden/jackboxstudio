/**
 * A generic "button" glyph for Push the Button: a stage cue ring around a
 * pressed dome. Deliberately abstract, not game art.
 */
export default function PtbMark({ className }: { className?: string }) {
  return (
    <svg
      className={className ? `ptb-mark ${className}` : 'ptb-mark'}
      viewBox="0 0 32 32"
      aria-hidden="true"
      focusable="false"
    >
      <circle className="ptb-mark-ring" cx="16" cy="16" r="12.25" />
      <circle className="ptb-mark-glow" cx="16" cy="16" r="9.4" />
      <circle className="ptb-mark-dome" cx="16" cy="16" r="6.4" />
      <circle className="ptb-mark-shine" cx="13.6" cy="13.4" r="1.7" />
    </svg>
  )
}
