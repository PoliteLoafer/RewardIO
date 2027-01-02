import { type InputHTMLAttributes, type ReactNode, useId } from 'react'
import { Button } from './Button.tsx'
import type { Submit } from './useSubmit.ts'

export function Card({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="card">
      <h1>{title}</h1>
      {children}
    </section>
  )
}

/** A message about how an action went. Screen readers read it out when it appears. */
export function Notice({ kind, children }: { kind: 'error' | 'success'; children: ReactNode }) {
  return (
    <p className={`notice ${kind}`} role={kind === 'error' ? 'alert' : 'status'}>
      {children}
    </p>
  )
}

interface FieldProps extends Omit<InputHTMLAttributes<HTMLInputElement>, 'onChange'> {
  label: string
  hint?: string
  value: string
  onChange: (value: string) => void
}

export function Field({ label, hint, onChange, ...input }: FieldProps) {
  const id = useId()
  const hintId = `${id}-hint`

  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <input
        id={id}
        required
        aria-describedby={hint === undefined ? undefined : hintId}
        onChange={(event) => onChange(event.target.value)}
        {...input}
      />
      {hint !== undefined && (
        <small id={hintId} className="hint">
          {hint}
        </small>
      )}
    </div>
  )
}

/** A form with one button. Its fields are the children. */
export function Form({
  button,
  state,
  children,
}: {
  button: string
  state: Submit
  children: ReactNode
}) {
  return (
    <form onSubmit={state.submit}>
      {children}
      {state.error !== undefined && <Notice kind="error">{state.error}</Notice>}
      <Button type="submit" disabled={state.disabled}>
        {button}
      </Button>
    </form>
  )
}
