import { type FormEvent, useEffect, useState } from 'react'
import { ApiError } from './api.ts'
import { formatWait } from './formatWait.ts'

export interface Submit {
  /** For the form's `onSubmit`, or the `onClick` of a button outside a form. */
  submit: (event?: FormEvent | { preventDefault: () => void }) => void
  /** Whether to disable the button: a request is under way, or the server asked to wait. */
  disabled: boolean
  error: string | undefined
}

/**
 * Runs `action` when the user submits, one at a time, and keeps its error for the page to show. While
 * the server asks to wait (`Retry-After`), the error counts down and submitting is disabled.
 */
export function useSubmit(action: () => Promise<void>): Submit {
  const [pending, setPending] = useState(false)
  const [failure, setFailure] = useState<{ message: string; retryAt: number }>()
  const [now, setNow] = useState(0)

  const waitSecs = failure === undefined ? 0 : Math.ceil((failure.retryAt - now) / 1000)
  const waiting = waitSecs > 0

  useEffect(() => {
    if (!waiting) return
    const timer = setInterval(() => setNow(Date.now()), 1000)
    return () => clearInterval(timer)
  }, [waiting])

  async function run() {
    setPending(true)
    setFailure(undefined)
    try {
      await action()
    } catch (error) {
      if (!(error instanceof ApiError)) throw error
      const at = Date.now()
      setNow(at)
      setFailure({ message: error.message, retryAt: at + (error.retryAfterSecs ?? 0) * 1000 })
    } finally {
      setPending(false)
    }
  }

  const wait = waiting ? ` (in ${formatWait(waitSecs)})` : ''
  return {
    submit: (event) => {
      event?.preventDefault()
      if (!pending && !waiting) void run()
    },
    disabled: pending || waiting,
    error: failure && `${failure.message}${wait}`,
  }
}
