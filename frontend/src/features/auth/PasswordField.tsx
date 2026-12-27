import { Field } from '../../shared/ui.tsx'

const MIN_CHARS = 15
const MAX_CHARS = 128

/** A field for a new password. The server has the last word on the rules. */
export function NewPasswordField({
  label = 'New password',
  value,
  onChange,
}: {
  label?: string
  value: string
  onChange: (value: string) => void
}) {
  // Code points, as the server counts them: an emoji is one character.
  const length = [...value].length
  const counter = length === 0 ? '' : ` Now ${length}.`

  return (
    <Field
      label={label}
      type="password"
      autoComplete="new-password"
      hint={`${MIN_CHARS} to ${MAX_CHARS} characters. A few random words make a good one.${counter}`}
      value={value}
      onChange={onChange}
    />
  )
}
