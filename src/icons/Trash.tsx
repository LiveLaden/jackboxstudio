/** Line-art trash can used by the delete controls in both prompt editors. */
export default function TrashIcon({ size = 14 }: { size?: number }) {
  return (
    <svg
      className="trash-icon"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.7}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M4 7h16" />
      <path d="M9.5 7V5.5A1.5 1.5 0 0 1 11 4h2a1.5 1.5 0 0 1 1.5 1.5V7" />
      <path d="M6.5 7l.86 11.6A1.6 1.6 0 0 0 8.96 20h6.08a1.6 1.6 0 0 0 1.6-1.4L17.5 7" />
      <path d="M10.5 11v5.5" />
      <path d="M13.5 11v5.5" />
    </svg>
  )
}
