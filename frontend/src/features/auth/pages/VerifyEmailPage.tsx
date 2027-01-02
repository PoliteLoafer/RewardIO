import { useEffect, useRef, useState } from 'react'
import { Link } from 'react-router'
import { ApiError } from '../../../shared/api.ts'
import { Button } from '../../../shared/Button.tsx'
import { Card, Notice } from '../../../shared/ui.tsx'
import { useSubmit } from '../../../shared/useSubmit.ts'
import { authApi } from '../api.ts'
import { useAuth } from '../context.ts'
import { useLinkToken } from '../useLinkToken.ts'

/** Where a verification link leads. */
export function VerifyEmailPage() {
  const token = useLinkToken()

  return (
    <Card title="Confirm your email">
      {token === null ? (
        <Notice kind="error">This link is not complete. Open it from the email again.</Notice>
      ) : (
        <Verification key={token} token={token} />
      )}
      <p>
        <Link to="/">Go to the start page</Link>
      </p>
    </Card>
  )
}

function Verification({ token }: { token: string }) {
  const { session, refresh } = useAuth()
  const [result, setResult] = useState<'pending' | 'verified' | 'refused'>('pending')
  const state = useSubmit(async () => {
    try {
      await authApi.verifyEmail(token)
      setResult('verified')
    } catch (error) {
      if (!(error instanceof ApiError && error.status === 400)) throw error
      setResult('refused')
    }
    await refresh()
  })

  // Once, and not again when React runs effects twice in development: the link works only once.
  const started = useRef(false)
  useEffect(() => {
    if (started.current) return
    started.current = true
    state.submit()
  })

  // A used link is refused, but if it is the user's own, their email is confirmed all the same.
  const alreadyVerified = session.status === 'user' && session.user.email_verified
  if (result === 'verified' || alreadyVerified) {
    return <Notice kind="success">Your email is confirmed.</Notice>
  }
  if (result === 'refused') {
    return (
      <Notice kind="error">
        This link has expired or was already used. You can ask for a new one on your{' '}
        <Link to="/account">account page</Link>.
      </Notice>
    )
  }
  if (state.error === undefined) return <p className="loading">Confirming…</p>
  return (
    <>
      <Notice kind="error">{state.error}</Notice>
      <Button onClick={state.submit} disabled={state.disabled}>
        Try again
      </Button>
    </>
  )
}
