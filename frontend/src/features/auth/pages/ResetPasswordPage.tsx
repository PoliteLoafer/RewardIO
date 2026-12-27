import { useState } from 'react'
import { Link } from 'react-router'
import { Card, Form, Notice } from '../../../shared/ui.tsx'
import { useSubmit } from '../../../shared/useSubmit.ts'
import { authApi } from '../api.ts'
import { useAuth } from '../context.ts'
import { NewPasswordField } from '../PasswordField.tsx'
import { useLinkToken } from '../useLinkToken.ts'

/**
 * Where a reset link leads. Nothing is sent until the user submits: mail services open links to scan
 * them, and the link works only once.
 */
export function ResetPasswordPage() {
  const token = useLinkToken()

  return (
    <Card title="Set a new password">
      {token === null ? (
        <Notice kind="error">This link is not complete. Open it from the email again.</Notice>
      ) : (
        <ResetForm key={token} token={token} />
      )}
      <p>
        <Link to="/forgot-password">Send me a new link</Link>
      </p>
    </Card>
  )
}

function ResetForm({ token }: { token: string }) {
  const { refresh } = useAuth()
  const [password, setPassword] = useState('')
  const [done, setDone] = useState(false)
  const state = useSubmit(async () => {
    await authApi.resetPassword(token, password)
    setDone(true)
    // Every session of the account has ended, perhaps this browser's too.
    await refresh()
  })

  if (done) {
    return (
      <Notice kind="success">
        Your password is changed, and every device is signed out.{' '}
        <Link to="/sign-in">Sign in with the new password</Link>
      </Notice>
    )
  }
  return (
    <Form button="Set the password" state={state}>
      <NewPasswordField value={password} onChange={setPassword} />
    </Form>
  )
}
