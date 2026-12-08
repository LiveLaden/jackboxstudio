import { useId } from 'react'
import VoicePreviewButton from '../VoicePreviewButton'
import {
  DIFFICULTY_LABELS,
  MAX_DECOY_CHARS,
  MAX_SPOKEN_CHARS,
  POOL_META,
  PTB_KINDS,
  charCount,
  promptIssues,
} from './types'
import type { PtbKind, PtbPrompt } from './types'

type Props = {
  prompt: PtbPrompt
  /** Position within this prompt's pool, 0-based. */
  poolIndex: number
  onChange: (prompt: PtbPrompt) => void
  onDelete: () => void
  /** Shows voice preview errors in the app's notice area. */
  onNotice: (message: string) => void
}

export default function PtbPromptEditor({
  prompt,
  poolIndex,
  onChange,
  onDelete,
  onNotice,
}: Props) {
  const ids = useId()
  const meta = POOL_META[prompt.kind]
  const issues = promptIssues(prompt)
  const textIssue = issues.find((issue) => issue.field === 'text')
  const difficultyIssue = issues.find((issue) => issue.field === 'difficulty')
  const spokenIssue = issues.find((issue) => issue.field === 'spoken')
  const textOver = charCount(prompt.text) > meta.cap
  const spokenCount = charCount(prompt.spoken ?? '')
  // A prompt's pool is fixed as soon as it has any content.
  const pristine =
    !prompt.text.trim() &&
    !(prompt.spoken ?? '').trim() &&
    prompt.decoys.every((decoy) => !decoy.trim())

  function setDecoy(index: number, value: string) {
    onChange({
      ...prompt,
      decoys: prompt.decoys.map((decoy, decoyIndex) => (decoyIndex === index ? value : decoy)),
    })
  }

  return (
    <div className="prompt-editor ptb-prompt-editor">
      <div className="editor-card-top">
        <div>
          <div className="editor-kicker">
            {meta.label.toUpperCase()} · PROMPT {String(poolIndex + 1).padStart(2, '0')}
          </div>
          <h3>Make it land.</h3>
        </div>
        <button
          className="icon-button delete-button"
          onClick={onDelete}
          aria-label="Delete prompt"
          title="Delete prompt"
        >
          ⌫
        </button>
      </div>

      <div className="ptb-fields-row">
        <div className="ptb-field">
          <label className="field-label" htmlFor={`${ids}-pool`}>
            POOL
          </label>
          <select
            id={`${ids}-pool`}
            className="ptb-select"
            value={prompt.kind}
            disabled={!pristine}
            onChange={(event) => onChange({ ...prompt, kind: event.target.value as PtbKind })}
          >
            {PTB_KINDS.map((kind) => (
              <option key={kind} value={kind}>
                {POOL_META[kind].label} · {POOL_META[kind].cap} chars
              </option>
            ))}
          </select>
          <span className="ptb-hint">
            {pristine ? 'Pick a pool before you start writing.' : 'Pool is fixed once you start writing.'}
          </span>
        </div>

        <div className="ptb-field">
          <span className="field-label" id={`${ids}-difficulty`}>
            DIFFICULTY
          </span>
          <div className="ptb-segmented" role="group" aria-labelledby={`${ids}-difficulty`}>
            {DIFFICULTY_LABELS.map((label, value) => (
              <button
                key={label}
                type="button"
                className="ptb-segment"
                aria-pressed={prompt.difficulty === value}
                onClick={() => onChange({ ...prompt, difficulty: value })}
              >
                {label}
              </button>
            ))}
          </div>
          {difficultyIssue && (
            <span className="ptb-field-error" role="status">
              {difficultyIssue.message}
            </span>
          )}
        </div>
      </div>

      <label className="field-label" htmlFor={`${ids}-text`}>
        {meta.promptLabel.toUpperCase()}
      </label>
      <textarea
        id={`${ids}-text`}
        className="prompt-input"
        rows={3}
        value={prompt.text}
        onChange={(event) => onChange({ ...prompt, text: event.target.value })}
        placeholder={meta.placeholder}
        aria-invalid={textIssue ? true : undefined}
        aria-describedby={textIssue ? `${ids}-text-error` : `${ids}-text-foot`}
      />
      <div className="input-foot" id={`${ids}-text-foot`}>
        <span>{meta.cap}-character cap for {meta.label.toLowerCase()}</span>
        <span className={textOver ? 'ptb-counter over' : 'ptb-counter'}>
          {charCount(prompt.text)}/{meta.cap}
        </span>
      </div>
      {textIssue && (
        <div className="ptb-field-error" id={`${ids}-text-error`}>
          {textIssue.message}
        </div>
      )}
      <div style={{ marginTop: 8 }}>
        <VoicePreviewButton
          text={(prompt.spoken ?? '').trim() || prompt.text}
          onError={onNotice}
        />
      </div>

      <details className="spoken-field ptb-spoken-field">
        <summary>
          Spoken as <span>Optional · the offline voice reads this instead</span>
        </summary>
        <textarea
          className="prompt-input spoken-input"
          aria-label="Spoken as"
          rows={2}
          maxLength={MAX_SPOKEN_CHARS}
          value={prompt.spoken ?? ''}
          onChange={(event) => onChange({ ...prompt, spoken: event.target.value || undefined })}
          placeholder="Uses the prompt text unless you change it"
          aria-invalid={spokenIssue ? true : undefined}
        />
        <div className="ptb-hint">
          The offline voice speaks only this line, never the prompt text. English only.
          <span className="ptb-spoken-count">{spokenCount}/{MAX_SPOKEN_CHARS}</span>
        </div>
        {spokenIssue && <div className="ptb-field-error">{spokenIssue.message}</div>}
      </details>

      <div className="answer-heading">
        <div>
          <span className="field-label">{meta.decoyHeading}</span>
          <span className="answer-instruction">{meta.decoyHint}</span>
        </div>
        <span className="answer-key">{MAX_DECOY_CHARS} MAX</span>
      </div>
      <div className="answer-list">
        {prompt.decoys.map((decoy, index) => {
          const decoyIssue = issues.find(
            (issue) => issue.field === 'decoy' && issue.decoyIndex === index,
          )
          const count = charCount(decoy)
          return (
            <div className="ptb-decoy" key={index}>
              <div className="answer-row ptb-decoy-row">
                <span className="answer-letter">{index + 1}</span>
                <input
                  aria-label={`${meta.decoyLabel} ${index + 1}`}
                  value={decoy}
                  onChange={(event) => setDecoy(index, event.target.value)}
                  placeholder={`${meta.decoyLabel} ${index + 1}`}
                  aria-invalid={decoyIssue ? true : undefined}
                />
                <span
                  className={count > MAX_DECOY_CHARS ? 'ptb-decoy-count over' : 'ptb-decoy-count'}
                >
                  {count}/{MAX_DECOY_CHARS}
                </span>
              </div>
              {decoyIssue && <div className="ptb-field-error ptb-decoy-error">{decoyIssue.message}</div>}
            </div>
          )
        })}
      </div>

      <div className="editor-tip">
        <span>✦</span>
        {prompt.kind === 'morality'
          ? 'The three choices are the whole argument. Make each one defensible.'
          : prompt.kind === 'drawing'
            ? 'Short and visual reads best. Leave room for the drawing.'
            : prompt.kind === 'rating'
              ? 'Make it a statement the room can argue both ways on.'
              : 'Short prompts land harder. Write one the room can finish in a line.'}
      </div>
    </div>
  )
}
